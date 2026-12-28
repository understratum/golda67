use std::collections::{HashMap, HashSet};

use crate::ast::{
    CompiledProgram, Type, LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport,
};

/// Whole-Program Optimizer (`src/whole_prog.rs`, Items #3 & #14):
/// 1. **Whole-Program Reachability & Dead Function Elimination**: prunes unreachable functions from `main`.
/// 2. **Identical Code Folding (ICF)**: merges α-equivalent pure functions into a single symbol, saving L1i footprint!
/// 3. **Self Tail-Call Optimization (`TailCallSelf`)**: lowers tail-recursive `return f(...)` (including inside `if`/`else`/`switch`)
///    into zero-stack `SirStmt::TailCallSelf { args }`, turning recursion into a tight register loop!
/// 4. **Call-Graph Cost-Guided Inlining**: inlines small/hot non-recursive functions directly into call sites,
///    exposing cross-function constants, SROA structs, and loop bodies to GVN, E-Graph, and Auto-Vectorization!
pub fn run_whole_program_opt(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    // The candidate structured-run worker is a symbolic, non-ordinary call
    // edge. Until ICF, inlining and dead-function elimination all understand
    // that edge, leave the *entire* whole-program pass untouched whenever a
    // direct reserved scope capability is present. A valid future run site
    // must carry its owner in a direct nominal local. This guard is not a
    // verifier, does not cover other optimization phases, and does not enable
    // scope operations: mandatory SIR preflight still rejects them outright.
    if prog.funcs.iter().any(crate::sir_scope_confinement::has_direct_capability) {
        return;
    }
    // 1. Self Tail-Call Optimization (`TailCallSelf`) on every function before inlining!
    for func in &mut prog.funcs {
        let name = func.name.clone();
        let body = std::mem::take(&mut func.body);
        let (new_body, count) = rewrite_self_tail_calls(body, &name);
        func.body = new_body;
        if count > 0 {
            report.tail_calls_optimized += count;
            report.estimated_cycles_saved += (count as u64) * 32;
            report.notes.push(format!(
                "Tail-Call Optimization: converted {count} tail-recursive call(s) in `{name}` to O(1)-stack loop jumps"
            ));
        }
    }

    // 2. Identical Code Folding (ICF) for non-`main` functions with identical signature & SIR AST
    run_identical_code_folding(prog, report);

    // 3. Cost-Guided Call-Graph Inliner (single-return pure/small callees + `sret` ADT/struct callees)
    run_sret_inliner(prog, report);
    run_callgraph_inliner(prog, report);

    // 4. Dead Function Elimination (prune functions unreachable from `main` in multi-fn programs)
    if prog.funcs.len() >= 3 {
        let reachable = compute_reachable_funcs(&prog.funcs, "main");
        let before = prog.funcs.len();
        prog.funcs
            .retain(|f| f.name == "main" || reachable.contains(&f.name));
        let pruned = before.saturating_sub(prog.funcs.len());
        if pruned > 0 {
            report.dead_funcs_pruned += pruned;
        }
    }
}

fn rewrite_self_tail_calls(stmts: Vec<SirStmt>, fname: &str) -> (Vec<SirStmt>, usize) {
    let mut total = 0;
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Return(Some(SirExpr::Call { func_name, args })) if func_name == fname => {
                total += 1;
                out.push(SirStmt::TailCallSelf { args });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let (tb, c1) = rewrite_self_tail_calls(then_body, fname);
                let (eb, c2) = rewrite_self_tail_calls(else_body, fname);
                total += c1 + c2;
                out.push(SirStmt::If {
                    cond,
                    then_body: tb,
                    else_body: eb,
                });
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let mut new_cases = Vec::with_capacity(cases.len());
                for (vals, cb) in cases {
                    let (ncb, cc) = rewrite_self_tail_calls(cb, fname);
                    total += cc;
                    new_cases.push((vals, ncb));
                }
                let (ndb, dc) = rewrite_self_tail_calls(default_body, fname);
                total += dc;
                out.push(SirStmt::Switch {
                    scrut,
                    cases: new_cases,
                    default_body: ndb,
                });
            }
            other => out.push(other),
        }
    }
    (out, total)
}

fn run_identical_code_folding(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    let mut canonical_by_sig: HashMap<String, String> = HashMap::new();
    let mut redirect: HashMap<String, String> = HashMap::new();

    for f in &prog.funcs {
        if f.name == "main" {
            continue;
        }
        // Only fold functions that don't self-call by name (already TCO'd or non-recursive)
        if stmts_call_func(&f.body, &f.name) {
            continue;
        }
        let param_tys: Vec<_> = f.params.iter().map(|(_, ty, s)| (ty, s)).collect();
        let fingerprint = format!("{:?}->{:?}:{:?}", param_tys, f.ret_ty, f.body);
        if let Some(canon) = canonical_by_sig.get(&fingerprint) {
            redirect.insert(f.name.clone(), canon.clone());
        } else {
            canonical_by_sig.insert(fingerprint, f.name.clone());
        }
    }

    if redirect.is_empty() {
        return;
    }

    for f in &mut prog.funcs {
        rewrite_call_targets(&mut f.body, &redirect);
    }
    report.icf_merged_funcs += redirect.len();
    report.notes.push(format!(
        "Identical Code Folding (ICF): deduplicated {} structurally identical function(s)",
        redirect.len()
    ));
}

fn run_callgraph_inliner(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    // Identify inlineable expression-bodied or short pure single-return functions:
    // Case A: `fn foo(p0, p1, ...) -> T { return <expr>; }` (zero local allocations beyond params!)
    let mut expr_callees: HashMap<String, (Vec<(usize,Type)>, SirExpr)> = HashMap::new();
    // Case B: `fn foo(p0, ...) -> T { let ...; ...; return <expr>; }` (up to 6 simple `Let` bindings + `Return`)
    let mut block_callees: HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)> =
        HashMap::new();
    // SirFunc snapshots per registered callee (S15/C7): the
    // inline_expansion checker re-derives callee form from the
    // snapshot, never from these decomposed registries.
    let mut callee_snaps: HashMap<String, SirFunc> = HashMap::new();

    for f in &prog.funcs {
        if crate::sir_verify::has_shared_addresses(f){continue;}
        // Async functions return `Future[T]`; inlining their value-body would
        // drop the `Future` wrapper and break the call-site type. Phase-1 keeps
        // async calls as real calls (the comptime-async fold handles them).
        if f.is_async {continue;}
        if f.name == "main" || stmts_call_func(&f.body, &f.name) || has_tail_self(&f.body) {
            continue;
        }
        // Skip functions taking array/struct parameters so stack layout aliasing stays simple
        if f.params.iter().any(|(_, ty, _)| ty.qword_size(&[]) > 1) {
            continue;
        }

        let mut cmov_synthesized_in_inliner = 0usize;
        let mut extract_terminal_ret_expr = |st: &SirStmt| -> Option<SirExpr> {
            match st {
                SirStmt::Return(Some(ret_e)) => Some(ret_e.clone()),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } if matches!(
                    f.ret_ty,
                    crate::ast::Type::Int(_)
                        | crate::ast::Type::BitInt { .. }
                        | crate::ast::Type::Bool
                        | crate::ast::Type::Enum(_)
                ) && then_body.len() == 1
                    && else_body.len() == 1 =>
                {
                    if let (SirStmt::Return(Some(t)), SirStmt::Return(Some(e))) =
                        (&then_body[0], &else_body[0])
                    {
                        if is_speculatable_select_arm(t) && is_speculatable_select_arm(e) {
                            cmov_synthesized_in_inliner += 1;
                            return Some(SirExpr::Select {
                                cond: Box::new(cond.clone()),
                                then_val: Box::new(t.clone()),
                                else_val: Box::new(e.clone()),
                            });
                        }
                    }
                    None
                }
                _ => None,
            }
        };

        if f.body.len() == 1 {
            if let Some(ret_e) = extract_terminal_ret_expr(&f.body[0]) {
                if expr_cost_nodes(&ret_e) <= 28 {
                    report.branchless_selects += cmov_synthesized_in_inliner;
                    expr_callees.insert(f.name.clone(), (f.params.iter().map(|(_,ty,s)|(*s,ty.clone())).collect(), ret_e));
                    callee_snaps.insert(f.name.clone(), f.clone());
                    continue;
                }
            }
        }

        if (2..=6).contains(&f.body.len()) {
            let mut lets = Vec::new();
            let mut ok = true;
            for st in &f.body[..f.body.len() - 1] {
                if let SirStmt::Let { slot, init } = st {
                    if f.locals[*slot].qword_count == 1 && expr_cost_nodes(init) <= 18 {
                        lets.push((*slot, init.clone()));
                    } else {
                        ok = false;
                        break;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(ret_e) = f.body.last().and_then(&mut extract_terminal_ret_expr) {
                    if expr_cost_nodes(&ret_e) <= 24 {
                        report.branchless_selects += cmov_synthesized_in_inliner;
                        let local_defs: Vec<(usize, LocalSlot)> = f
                            .locals
                            .iter()
                            .enumerate()
                            .map(|(i, l)| (i, l.clone()))
                            .collect();
                        block_callees.insert(
                            f.name.clone(),
                            (local_defs, lets, ret_e),
                        );
                        callee_snaps.insert(f.name.clone(), f.clone());
                    }
                }
            }
        }
    }

    if expr_callees.is_empty() && block_callees.is_empty() {
        return;
    }

    // Map `func_name -> param_slots` for block callees too
    let func_param_slots: HashMap<String, Vec<usize>> = prog
        .funcs
        .iter()
        .map(|f| {
            (
                f.name.clone(),
                f.params.iter().map(|(_, _, s)| *s).collect(),
            )
        })
        .collect();

    for f in &mut prog.funcs {
        let fname = f.name.clone();
        let func_view = crate::trust::locals_only_view(f);
        let body = std::mem::take(&mut f.body);
        let mut inlined_here = 0usize;
        f.body = inline_in_stmts(
            body,
            &fname,
            &mut f.locals,
            &expr_callees,
            &block_callees,
            &func_param_slots,
            &callee_snaps,
            report,
            &func_view,
            &mut inlined_here,
        );
        if inlined_here > 0 {
            report.whole_prog_inlined += inlined_here;
            report.estimated_cycles_saved += (inlined_here as u64) * 18;
        }
    }
}

/// Which root of the enclosing statement an expansion event
/// belongs to (S15/C7 gating; IndexAssign carries two roots).
#[derive(Clone, Copy, PartialEq, Eq)]
enum WpRoot {
    Main,
    Idx,
    Val,
}

#[derive(Clone, Copy)]
enum WpStep {
    L,
    R,
    Unary,
    CallArg(usize),
    StdCallArg(usize),
}

/// One recorded whole_prog inline expansion. Phase 2
/// (`wp_gate_events`) replays events in recording order and
/// rebuilds the enclosing-statement witness per event; the
/// checker re-derives the occurrence from the window itself.
struct WpEvent {
    root: WpRoot,
    path: Vec<WpStep>,
    callee: SirFunc,
    seg_start: usize,
    seg_end: usize,
    locals_base: usize,
    substituted: SirExpr,
}

enum WpTemplate {
    Let { slot: usize },
    Assign { slot: usize },
    Return,
    Expr,
    IfCond { then_body: Vec<SirStmt>, else_body: Vec<SirStmt> },
    IndexAssign { base_slot: usize },
}

fn wp_rebuild(template: &WpTemplate, roots: &[(WpRoot, SirExpr)]) -> Option<SirStmt> {
    let get = |r: WpRoot| roots.iter().find(|(x, _)| *x == r).map(|(_, e)| e.clone());
    match template {
        WpTemplate::Let { slot } => Some(SirStmt::Let { slot: *slot, init: get(WpRoot::Main)? }),
        WpTemplate::Assign { slot } => {
            Some(SirStmt::Assign { slot: *slot, val: get(WpRoot::Main)? })
        }
        WpTemplate::Return => Some(SirStmt::Return(Some(get(WpRoot::Main)?))),
        WpTemplate::Expr => Some(SirStmt::Expr(get(WpRoot::Main)?)),
        WpTemplate::IfCond { then_body, else_body } => Some(SirStmt::If {
            cond: get(WpRoot::Main)?,
            then_body: then_body.clone(),
            else_body: else_body.clone(),
        }),
        WpTemplate::IndexAssign { base_slot } => Some(SirStmt::IndexAssign {
            base_slot: *base_slot,
            idx: get(WpRoot::Idx)?,
            val: get(WpRoot::Val)?,
        }),
    }
}

fn wp_apply_substitution(root: &SirExpr, path: &[WpStep], sub: &SirExpr) -> Option<SirExpr> {
    if path.is_empty() {
        return Some(sub.clone());
    }
    match (root, path[0]) {
        (SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv }, WpStep::L) => Some(SirExpr::Binary {
            op: *op,
            lhs: Box::new(wp_apply_substitution(lhs, &path[1..], sub)?),
            rhs: rhs.clone(),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv }, WpStep::R) => Some(SirExpr::Binary {
            op: *op,
            lhs: lhs.clone(),
            rhs: Box::new(wp_apply_substitution(rhs, &path[1..], sub)?),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (SirExpr::FloatBin { op, lhs, rhs, fast_math }, WpStep::L) => {
            Some(SirExpr::FloatBin {
                op: *op,
                lhs: Box::new(wp_apply_substitution(lhs, &path[1..], sub)?),
                rhs: rhs.clone(),
                fast_math: *fast_math,
            })
        }
        (SirExpr::FloatBin { op, lhs, rhs, fast_math }, WpStep::R) => {
            Some(SirExpr::FloatBin {
                op: *op,
                lhs: lhs.clone(),
                rhs: Box::new(wp_apply_substitution(rhs, &path[1..], sub)?),
                fast_math: *fast_math,
            })
        }
        (SirExpr::Unary { op, expr }, WpStep::Unary) => Some(SirExpr::Unary {
            op: *op,
            expr: Box::new(wp_apply_substitution(expr, &path[1..], sub)?),
        }),
        (SirExpr::Call { func_name, args }, WpStep::CallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = wp_apply_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::Call { func_name: func_name.clone(), args })
        }
        (SirExpr::StdCall { func, args }, WpStep::StdCallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = wp_apply_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::StdCall { func: *func, args })
        }
        _ => None,
    }
}

/// Phase 2 for whole_prog inlining: replay recorded events in
/// order, gating each through the `inline_expansion` witness
/// (structural hard-deny at any policy). First deny rolls the
/// statement back to the last admitted event.
#[allow(clippy::too_many_arguments)]
fn wp_gate_events(
    template: &WpTemplate,
    mut cur_roots: Vec<(WpRoot, SirExpr)>,
    prelude: &[SirStmt],
    events: &[WpEvent],
    caller_locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut prefix: Vec<SirStmt> = Vec::new();
    for ev in events {
        let Some(cur_root) = cur_roots.iter().find(|(r, _)| *r == ev.root).map(|(_, e)| e.clone())
        else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let Some(after_root) = wp_apply_substitution(&cur_root, &ev.path, &ev.substituted) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let Some(before_stmt) = wp_rebuild(template, &cur_roots) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let mut next_roots = cur_roots.clone();
        next_roots.iter_mut().find(|(r, _)| *r == ev.root).unwrap().1 = after_root;
        let Some(after_stmt) = wp_rebuild(template, &next_roots) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let mut after: Vec<SirStmt> = prelude[ev.seg_start..ev.seg_end].to_vec();
        after.push(after_stmt);
        let witness = crate::trust::StmtWitness {
            rule: "inline_expansion".to_string(),
            before: vec![before_stmt],
            after,
            callee: Some(Box::new(ev.callee.clone())),
        };
        if crate::trust::admit_inline_expansion(&witness, func_ctx, report) {
            *count += 1;
            prefix.extend(prelude[ev.seg_start..ev.seg_end].iter().cloned());
            cur_roots = next_roots;
        } else {
            caller_locals.truncate(ev.locals_base);
            break;
        }
    }
    prefix.push(
        wp_rebuild(template, &cur_roots)
            .expect("wp_gate_events: template roots always present by construction"),
    );
    prefix
}

fn inline_in_stmts(
    stmts: Vec<SirStmt>,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize,Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                let orig = init.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    init,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Let { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Assign { slot, val } => {
                let orig = val.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Assign { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                let orig_idx = idx.clone();
                let orig_val = val.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    idx,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Idx,
                );
                let _ = inline_in_expr(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Val,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::IndexAssign { base_slot },
                    vec![(WpRoot::Idx, orig_idx), (WpRoot::Val, orig_val)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Return(Some(e)) => {
                let orig = e.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Return,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Expr(e) => {
                let orig = e.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Expr,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                // Bodies first: the rebuild template must carry the
                // final bodies when the cond window is checked.
                let then_body = inline_in_stmts(
                    then_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                );
                let else_body = inline_in_stmts(
                    else_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                );
                let orig = cond.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    cond,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::IfCond { then_body, else_body },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: inline_in_stmts(
                        body,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    ),
                    is_parallel,
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: inline_in_stmts(
                        body,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    ),
                });
            }
            SirStmt::CfgGraph { entry, blocks } => {
                // RESIDUAL (S15 documented): CfgGraph terminators are
                // inlined ungated exactly as before this slice (the
                // prelude lands at block end, a different dominance
                // geometry); events are counted and discarded.
                let mut new_blocks = Vec::with_capacity(blocks.len());
                for b in blocks {
                    let mut pre_term = Vec::new();
                    let mut term_events: Vec<WpEvent> = Vec::new();
                    let mut term_path: Vec<WpStep> = Vec::new();
                    let new_term = match b.term {
                        SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => {
                            let nc = inline_in_expr(
                                cond,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                            );
                            SirCfgTerm::Branch {
                                cond: nc,
                                then_bb,
                                else_bb,
                            }
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            let ne = inline_in_expr(
                                e,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                            );
                            SirCfgTerm::Return(Some(ne))
                        }
                        other_t => other_t,
                    };
                    *count += term_events.len();
                    let mut new_stmts = inline_in_stmts(
                        b.stmts,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    );
                    new_stmts.append(&mut pre_term);
                    new_blocks.push(SirCfgBlock {
                        id: b.id,
                        stmts: new_stmts,
                        term: new_term,
                    });
                }
                out.push(SirStmt::CfgGraph {
                    entry,
                    blocks: new_blocks,
                });
            }
            other => out.push(other),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn inline_in_expr(
    expr: SirExpr,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize,Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    prelude: &mut Vec<SirStmt>,
    events: &mut Vec<WpEvent>,
    path: &mut Vec<WpStep>,
    root: WpRoot,
) -> SirExpr {
    match expr {
        SirExpr::Call { func_name, args } if func_name != caller_name => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(WpStep::CallArg(i));
                let na = inline_in_expr(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                );
                path.pop();
                new_args.push(na);
            }
            let args = new_args;

            if let Some((pslots, body_e)) = expr_callees.get(&func_name) {
                if pslots.len() == args.len() {
                    if let Some(snap) = callee_snaps.get(&func_name).cloned() {
                    let locals_base = caller_locals.len();
                    let seg_start = prelude.len();
                    // Bind non-trivial arguments to fresh caller temporaries so each arg evaluates once!
                    let mut subst: HashMap<usize, SirExpr> = HashMap::new();
                    for ((ps, param_ty), arg_e) in pslots.iter().zip(args.into_iter()) {
                        if matches!(arg_e, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_))
                        {
                            subst.insert(*ps, arg_e);
                        } else {
                            let tmp = caller_locals.len();
                            caller_locals.push(LocalSlot {
                                name: format!("__inl_arg_{tmp}"),
                                ty: param_ty.clone(),
                                qword_count: 1,
                            });
                            prelude.push(SirStmt::Let {
                                slot: tmp,
                                init: arg_e,
                            });
                            subst.insert(*ps, SirExpr::Var(tmp));
                        }
                    }
                    let substituted = subst_slots_expr(body_e.clone(), &subst);
                    events.push(WpEvent {
                        root,
                        path: path.clone(),
                        callee: snap,
                        seg_start,
                        seg_end: prelude.len(),
                        locals_base,
                        substituted: substituted.clone(),
                    });
                    return substituted;
                    }
                }
            }

            if let Some((callee_locals, lets, ret_e)) = block_callees.get(&func_name) {
                if let Some(pslots) = func_param_slots.get(&func_name) {
                    if pslots.len() == args.len() {
                        if let Some(snap) = callee_snaps.get(&func_name).cloned() {
                        let locals_base = caller_locals.len();
                        let seg_start = prelude.len();
                        let mut slot_map: HashMap<usize, SirExpr> = HashMap::new();
                        for (&ps, arg_e) in pslots.iter().zip(args.into_iter()) {
                            if matches!(
                                arg_e,
                                SirExpr::Int(_)
                                    | SirExpr::Bool(_)
                                    | SirExpr::FloatBits(_)
                                    | SirExpr::Var(_)
                            ) {
                                slot_map.insert(ps, arg_e);
                            } else {
                                let tmp = caller_locals.len();
                                let ty = callee_locals
                                    .get(ps)
                                    .map(|(_, l)| l.ty.clone())
                                    .unwrap_or_else(crate::ast::Type::int);
                                caller_locals.push(LocalSlot {
                                    name: format!("__inl_p_{tmp}"),
                                    ty,
                                    qword_count: 1,
                                });
                                prelude.push(SirStmt::Let {
                                    slot: tmp,
                                    init: arg_e,
                                });
                                slot_map.insert(ps, SirExpr::Var(tmp));
                            }
                        }
                        for (old_slot, init_e) in lets {
                            let mapped_init = subst_slots_expr(init_e.clone(), &slot_map);
                            let new_slot = caller_locals.len();
                            let ty = callee_locals
                                .get(*old_slot)
                                .map(|(_, l)| l.ty.clone())
                                .unwrap_or_else(crate::ast::Type::int);
                            caller_locals.push(LocalSlot {
                                name: format!("__inl_l_{new_slot}"),
                                ty,
                                qword_count: 1,
                            });
                            prelude.push(SirStmt::Let {
                                slot: new_slot,
                                init: mapped_init,
                            });
                            slot_map.insert(*old_slot, SirExpr::Var(new_slot));
                        }
                        let substituted = subst_slots_expr(ret_e.clone(), &slot_map);
                        events.push(WpEvent {
                            root,
                            path: path.clone(),
                            callee: snap,
                            seg_start,
                            seg_end: prelude.len(),
                            locals_base,
                            substituted: substituted.clone(),
                        });
                        return substituted;
                        }
                    }
                }
            }

            SirExpr::Call { func_name, args }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            if matches!(op, crate::ast::BinOp::And | crate::ast::BinOp::Or) {
                // Preserve short-circuit semantics: don't hoist side-effecting block preludes out of RHS!
                return SirExpr::Binary {
                    op,
                    lhs,
                    rhs,
                    lhs_iv,
                    rhs_iv,
                };
            }
            path.push(WpStep::L);
            let nl = inline_in_expr(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            path.push(WpStep::R);
            let nr = inline_in_expr(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::Binary {
                op,
                lhs: Box::new(nl),
                rhs: Box::new(nr),
                lhs_iv,
                rhs_iv,
            }
        }
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => {
            path.push(WpStep::L);
            let nl = inline_in_expr(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            path.push(WpStep::R);
            let nr = inline_in_expr(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::FloatBin {
                op,
                lhs: Box::new(nl),
                rhs: Box::new(nr),
                fast_math,
            }
        }
        SirExpr::Unary { op, expr: a } => {
            path.push(WpStep::Unary);
            let ne = inline_in_expr(
                *a,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::Unary { op, expr: Box::new(ne) }
        }
        SirExpr::StdCall { func, args } => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(WpStep::StdCallArg(i));
                let na = inline_in_expr(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                );
                path.pop();
                new_args.push(na);
            }
            SirExpr::StdCall { func, args: new_args }
        }
        other => other,
    }
}

fn subst_slots_expr(expr: SirExpr, map: &HashMap<usize, SirExpr>) -> SirExpr {
    match expr {
        SirExpr::Var(s) => map.get(&s).cloned().unwrap_or(SirExpr::Var(s)),
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op,
            expr: Box::new(subst_slots_expr(*a, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op,
            lhs: Box::new(subst_slots_expr(*lhs, map)),
            rhs: Box::new(subst_slots_expr(*rhs, map)),
            lhs_iv,
            rhs_iv,
        },
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => SirExpr::FloatBin {
            op,
            lhs: Box::new(subst_slots_expr(*lhs, map)),
            rhs: Box::new(subst_slots_expr(*rhs, map)),
            fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(subst_slots_expr(*a, map)),
            b: Box::new(subst_slots_expr(*b, map)),
            c: Box::new(subst_slots_expr(*c, map)),
        },
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
            Box::new(subst_slots_expr(*c, map)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(subst_slots_expr(*cond, map)),
            then_val: Box::new(subst_slots_expr(*then_val, map)),
            else_val: Box::new(subst_slots_expr(*else_val, map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.map(|b| Box::new(subst_slots_expr(*b, map))),
            index: Box::new(subst_slots_expr(*index, map)),
            scale,
            disp,
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| subst_slots_expr(a, map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args.into_iter().map(|a| subst_slots_expr(a, map)).collect(),
        },
        other => other,
    }
}

fn is_speculatable_select_arm(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => is_speculatable_select_arm(a),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            if matches!(
                op,
                crate::ast::BinOp::Div | crate::ast::BinOp::Rem | crate::ast::BinOp::SafeDiv
            ) && !matches!(rhs.as_ref(), SirExpr::Int(k) if *k != 0)
            {
                return false;
            }
            is_speculatable_select_arm(lhs) && is_speculatable_select_arm(rhs)
        }
        SirExpr::AndNot(a, b)
        | SirExpr::Min(a, b)
        | SirExpr::Max(a, b)
        | SirExpr::Rotl(a, b)
        | SirExpr::Rotr(a, b) => is_speculatable_select_arm(a) && is_speculatable_select_arm(b),
        SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            is_speculatable_select_arm(a)
                && is_speculatable_select_arm(b)
                && is_speculatable_select_arm(c)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| is_speculatable_select_arm(b))
                && is_speculatable_select_arm(index)
        }
        _ => false,
    }
}

fn expr_cost_nodes(e: &SirExpr) -> usize {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::Var(_) => 1,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => 1 + expr_cost_nodes(a),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => 1 + expr_cost_nodes(lhs) + expr_cost_nodes(rhs),
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => 1 + expr_cost_nodes(a) + expr_cost_nodes(b) + expr_cost_nodes(c),
        SirExpr::Lea { base, index, .. } => {
            1 + base.as_ref().map_or(0, |b| expr_cost_nodes(b)) + expr_cost_nodes(index)
        }
        _ => 100, // Don't inline complex arrays/syscalls/par_for expressions blindly
    }
}

fn has_tail_self(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::TailCallSelf { .. } => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => has_tail_self(then_body) || has_tail_self(else_body),
        _ => false,
    })
}

fn stmts_call_func(stmts: &[SirStmt], target: &str) -> bool {
    let mut set = HashSet::new();
    collect_callees_stmts(stmts, &mut set);
    set.contains(target)
}

pub(crate) fn compute_reachable_funcs(funcs: &[SirFunc], root: &str) -> HashSet<String> {
    let map: HashMap<&str, &SirFunc> = funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut visited = HashSet::new();
    let mut stack = vec![root.to_string()];
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(f) = map.get(cur.as_str()) {
            let mut callees = HashSet::new();
            collect_callees_stmts(&f.body, &mut callees);
            for c in callees {
                if !visited.contains(&c) {
                    stack.push(c);
                }
            }
        }
    }
    visited
}

/// Backend emit set for partial targets: preserve all user-visible function
/// symbols (some are intentionally inspected by codegen tests/tools), plus all
/// generated std bodies they call. Unreachable generated catalog declarations
/// are omitted so their unrelated ABI requirements do not widen target gates.
pub(crate) fn backend_emit_functions(funcs:&[SirFunc])->HashSet<String> {
    let mut emitted=HashSet::new();
    for root in funcs.iter().filter(|func|!func.name.starts_with("__std_")).map(|func|func.name.as_str()) {
        emitted.extend(compute_reachable_funcs(funcs,root));
    }
    emitted
}

fn collect_callees_expr(e: &SirExpr, out: &mut HashSet<String>) {
    match e {
        SirExpr::Call { func_name, args } => {
            out.insert(func_name.clone());
            for a in args {
                collect_callees_expr(a, out);
            }
        }
        SirExpr::StdCall { args, .. } => {
            for a in args {
                collect_callees_expr(a, out);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_callees_expr(a, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_callees_expr(lhs, out);
            collect_callees_expr(rhs, out);
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_callees_expr(a, out);
            collect_callees_expr(b, out);
            collect_callees_expr(c, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_callees_expr(b, out);
            }
            collect_callees_expr(index, out);
        }
        SirExpr::Index { idx, .. } => collect_callees_expr(idx, out),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            collect_callees_expr(idx, out);
            collect_callees_expr(fallback, out);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for el in elems {
                collect_callees_expr(el, out);
            }
        }
        SirExpr::ArrayRepeat { val, .. } => collect_callees_expr(val, out),
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_callees_expr(start, out);
            collect_callees_expr(end, out);
            collect_callees_expr(init, out);
            collect_callees_expr(body_expr, out);
        }
        _ => {}
    }
}

fn collect_callees_stmts(stmts: &[SirStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                collect_callees_expr(init, out);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                collect_callees_expr(idx, out);
                collect_callees_expr(val, out);
            }
            SirStmt::FieldAssign { val, .. } | SirStmt::Return(Some(val)) => {
                collect_callees_expr(val, out);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_callees_expr(cond, out);
                collect_callees_stmts(then_body, out);
                collect_callees_stmts(else_body, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_callees_expr(start, out);
                collect_callees_expr(end, out);
                collect_callees_stmts(body, out);
            }
            SirStmt::While { cond, body } => {
                collect_callees_expr(cond, out);
                collect_callees_stmts(body, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_callees_expr(scrut, out);
                for (_, cb) in cases {
                    collect_callees_stmts(cb, out);
                }
                collect_callees_stmts(default_body, out);
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_callees_expr(a, out);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_callees_stmts(&b.stmts, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => collect_callees_expr(cond, out),
                        SirCfgTerm::Return(Some(e)) => collect_callees_expr(e, out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn rewrite_call_targets(stmts: &mut [SirStmt], redirect: &HashMap<String, String>) {
    fn rw_e(e: &mut SirExpr, redirect: &HashMap<String, String>) {
        match e {
            SirExpr::Call { func_name, args } => {
                if let Some(canon) = redirect.get(func_name) {
                    *func_name = canon.clone();
                }
                for a in args {
                    rw_e(a, redirect);
                }
            }
            SirExpr::StdCall { args, .. } => {
                for a in args {
                    rw_e(a, redirect);
                }
            }
            SirExpr::Binary { lhs, rhs, .. } | SirExpr::FloatBin { lhs, rhs, .. } => {
                rw_e(lhs, redirect);
                rw_e(rhs, redirect);
            }
            SirExpr::Unary { expr: a, .. } => rw_e(a, redirect),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                rw_e(cond, redirect);
                rw_e(then_val, redirect);
                rw_e(else_val, redirect);
            }
            _ => {}
        }
    }
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                rw_e(init, redirect);
            }
            SirStmt::Return(Some(v)) => rw_e(v, redirect),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                rw_e(cond, redirect);
                rewrite_call_targets(then_body, redirect);
                rewrite_call_targets(else_body, redirect);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                rw_e(start, redirect);
                rw_e(end, redirect);
                rewrite_call_targets(body, redirect);
            }
            SirStmt::While { cond, body } => {
                rw_e(cond, redirect);
                rewrite_call_targets(body, redirect);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    rewrite_call_targets(&mut b.stmts, redirect);
                    match &mut b.term {
                        SirCfgTerm::Branch { cond, .. } => rw_e(cond, redirect),
                        SirCfgTerm::Return(Some(e)) => rw_e(e, redirect),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Zero-overhead `sret` ADT/Struct Call Inliner:
/// Inlines non-recursive functions returning nominal aggregates via `out<Schema>`,
/// rewriting checked `SretStore` into typed `FieldAssign` on exact backing storage
/// so `sroa_escape` scalarizes `Option[T]`, `Result[T, E]`, and generic structs to `0` memory operations!
fn run_sret_inliner(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    let mut sret_callees: HashMap<String, (Vec<(usize, crate::ast::Type)>, usize, Vec<LocalSlot>, Vec<SirStmt>)> =
        HashMap::new();

    for f in &prog.funcs {
        if f.name == "main" || f.body.len() > 28 {
            continue;
        }
        let Some((pname, _, sret_slot)) = f.params.last() else {
            continue;
        };
        if pname != "__sret" {
            continue;
        }
        if stmts_call_func(&f.body, &f.name) {
            continue;
        }
        let Some(norm_body) = normalize_sret_body(&f.body) else {
            continue;
        };
        let regular_params: Vec<(usize, crate::ast::Type)> = f.params[..f.params.len() - 1]
            .iter()
            .map(|(_, ty, ps)| (*ps, ty.clone()))
            .collect();
        sret_callees.insert(
            f.name.clone(),
            (regular_params, *sret_slot, f.locals.clone(), norm_body),
        );
    }

    if sret_callees.is_empty() {
        return;
    }

    // Iterate 2 rounds so nested `sret` chains (`a()? -> b()?`) flatten completely!
    for _round in 0..2 {
        let mut any_round = false;
        for idx in 0..prog.funcs.len() {
            let fname = prog.funcs[idx].name.clone();
            let body = std::mem::take(&mut prog.funcs[idx].body);
            let mut inlined_here = 0usize;
            let new_body = inline_sret_in_stmts(
                body,
                &fname,
                &mut prog.funcs[idx].locals,
                &sret_callees,
                &mut inlined_here,
            );
            prog.funcs[idx].body = new_body;
            if inlined_here > 0 {
                any_round = true;
                report.whole_prog_inlined += inlined_here;
                report.estimated_cycles_saved += (inlined_here as u64) * 24;
                // Update `sret_callees` entry if `fname` itself is an `sret` callee!
                if sret_callees.contains_key(&fname) {
                    if let Some(norm) = normalize_sret_body(&prog.funcs[idx].body) {
                        if prog.funcs[idx].body.len() <= 32 {
                            let regular_params: Vec<(usize, crate::ast::Type)> = prog.funcs[idx]
                                .params[..prog.funcs[idx].params.len() - 1]
                                .iter()
                                .map(|(_, ty, ps)| (*ps, ty.clone()))
                                .collect();
                            let sret_slot = prog.funcs[idx].params.last().unwrap().2;
                            sret_callees.insert(
                                fname,
                                (
                                    regular_params,
                                    sret_slot,
                                    prog.funcs[idx].locals.clone(),
                                    norm,
                                ),
                            );
                        }
                    }
                }
            }
        }
        if !any_round {
            break;
        }
    }
}

fn sret_stmts_all_return(stmts: &[SirStmt]) -> bool {
    match stmts.last() {
        Some(SirStmt::Return(_)) => true,
        Some(SirStmt::If {
            then_body,
            else_body,
            ..
        }) => {
            !else_body.is_empty()
                && sret_stmts_all_return(then_body)
                && sret_stmts_all_return(else_body)
        }
        Some(SirStmt::Switch {
            cases,
            default_body,
            ..
        }) => {
            !default_body.is_empty()
                && cases.iter().all(|(_, b)| sret_stmts_all_return(b))
                && sret_stmts_all_return(default_body)
        }
        _ => false,
    }
}

fn sret_has_any_return(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Return(_) => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => sret_has_any_return(then_body) || sret_has_any_return(else_body),
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            cases.iter().any(|(_, b)| sret_has_any_return(b)) || sret_has_any_return(default_body)
        }
        SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => sret_has_any_return(body),
        _ => false,
    })
}

fn normalize_sret_body(stmts: &[SirStmt]) -> Option<Vec<SirStmt>> {
    let mut out = Vec::new();
    for (i, st) in stmts.iter().enumerate() {
        match st {
            SirStmt::While { .. }
            | SirStmt::ForRange { .. }
            | SirStmt::CfgGraph { .. }
            | SirStmt::TailCallSelf { .. } => return None,
            SirStmt::Return(_) => {
                if i + 1 == stmts.len() {
                    return Some(out);
                }
                return None;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                if else_body.is_empty() && sret_stmts_all_return(then_body) {
                    let nt = normalize_sret_body(then_body)?;
                    let ne = normalize_sret_body(&stmts[(i + 1)..])?;
                    out.push(SirStmt::If {
                        cond: cond.clone(),
                        then_body: nt,
                        else_body: ne,
                    });
                    return Some(out);
                } else if i + 1 == stmts.len()
                    && !else_body.is_empty()
                    && sret_stmts_all_return(then_body)
                    && sret_stmts_all_return(else_body)
                {
                    let nt = normalize_sret_body(then_body)?;
                    let ne = normalize_sret_body(else_body)?;
                    out.push(SirStmt::If {
                        cond: cond.clone(),
                        then_body: nt,
                        else_body: ne,
                    });
                    return Some(out);
                } else if !sret_has_any_return(then_body) && !sret_has_any_return(else_body) {
                    out.push(st.clone());
                } else {
                    return None;
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                if i + 1 == stmts.len()
                    && cases.iter().all(|(_, b)| sret_stmts_all_return(b))
                    && (default_body.is_empty() || sret_stmts_all_return(default_body))
                {
                    let mut nc = Vec::with_capacity(cases.len());
                    for (vs, b) in cases {
                        nc.push((vs.clone(), normalize_sret_body(b)?));
                    }
                    let nd = if default_body.is_empty() {
                        Vec::new()
                    } else {
                        normalize_sret_body(default_body)?
                    };
                    out.push(SirStmt::Switch {
                        scrut: scrut.clone(),
                        cases: nc,
                        default_body: nd,
                    });
                    return Some(out);
                } else if cases.iter().all(|(_, b)| !sret_has_any_return(b))
                    && !sret_has_any_return(default_body)
                {
                    out.push(st.clone());
                } else {
                    return None;
                }
            }
            other => {
                if sret_has_any_return(std::slice::from_ref(other)) {
                    return None;
                }
                out.push(other.clone());
            }
        }
    }
    Some(out)
}

fn inline_sret_in_stmts(
    stmts: Vec<SirStmt>,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    sret_callees: &HashMap<
        String,
        (
            Vec<(usize, crate::ast::Type)>,
            usize,
            Vec<LocalSlot>,
            Vec<SirStmt>,
        ),
    >,
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Expr(SirExpr::Call {
                ref func_name,
                ref args,
            }) if func_name != caller_name && sret_callees.contains_key(func_name) => {
                let (reg_params, callee_sret_slot, callee_locals, norm_body) =
                    &sret_callees[func_name];
                if args.len() == reg_params.len() + 1 {
                    if let Some(SirExpr::StdCall {
                        func: crate::stdlib::StdFn::SretBorrow,
                        args: sargs,
                    }) = args.last()
                    {
                        if let Some(SirExpr::Var(caller_arr_slot)) = sargs.first() {
                            let mut slot_map: HashMap<usize, usize> = HashMap::new();
                            for (old_idx, loc) in callee_locals.iter().enumerate() {
                                if old_idx == *callee_sret_slot {
                                    continue;
                                }
                                let new_slot = caller_locals.len();
                                caller_locals.push(LocalSlot {
                                    name: format!("__inl_{}_{}", func_name, loc.name),
                                    ty: loc.ty.clone(),
                                    qword_count: loc.qword_count,
                                });
                                slot_map.insert(old_idx, new_slot);
                            }
                            for ((old_ps, _), arg_expr) in
                                reg_params.iter().zip(args[..reg_params.len()].iter())
                            {
                                let new_ps = slot_map[old_ps];
                                out.push(SirStmt::Let {
                                    slot: new_ps,
                                    init: arg_expr.clone(),
                                });
                            }
                            let rewritten = remap_sret_body(
                                norm_body,
                                &slot_map,
                                *callee_sret_slot,
                                *caller_arr_slot,
                            );
                            out.extend(rewritten);
                            *count += 1;
                            continue;
                        }
                    }
                }
                out.push(st);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: inline_sret_in_stmts(
                    then_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    count,
                ),
                else_body: inline_sret_in_stmts(
                    else_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    count,
                ),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut,
                cases: cases
                    .into_iter()
                    .map(|(vs, b)| {
                        (
                            vs,
                            inline_sret_in_stmts(
                                b,
                                caller_name,
                                caller_locals,
                                sret_callees,
                                count,
                            ),
                        )
                    })
                    .collect(),
                default_body: inline_sret_in_stmts(
                    default_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    count,
                ),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: inline_sret_in_stmts(body, caller_name, caller_locals, sret_callees, count),
            }),
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body: inline_sret_in_stmts(body, caller_name, caller_locals, sret_callees, count),
                is_parallel,
            }),
            other => out.push(other),
        }
    }
    out
}

fn remap_sret_expr(e: &SirExpr, slot_map: &HashMap<usize, usize>) -> SirExpr {
    let map_s = |s: usize| -> usize { slot_map.get(&s).copied().unwrap_or(s) };
    match e {
        SirExpr::Var(s) => SirExpr::Var(map_s(*s)),
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot: map_s(*base_slot),
            idx: Box::new(remap_sret_expr(idx, slot_map)),
            elem_size: *elem_size,
        },
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => SirExpr::SafeGetOr {
            base_slot: map_s(*base_slot),
            len: *len,
            idx: Box::new(remap_sret_expr(idx, slot_map)),
            fallback: Box::new(remap_sret_expr(fallback, slot_map)),
        },
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => SirExpr::FieldLoad {
            base_slot: map_s(*base_slot),
            offset_slots: *offset_slots,
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot: map_s(*slot),
            elems: elems.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot: map_s(*slot),
            val: Box::new(remap_sret_expr(val, slot_map)),
            len: *len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot: map_s(*slot),
            fields: fields.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op: *op,
            expr: Box::new(remap_sret_expr(a, slot_map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(remap_sret_expr(lhs, slot_map)),
            rhs: Box::new(remap_sret_expr(rhs, slot_map)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => SirExpr::FloatBin {
            op: *op,
            lhs: Box::new(remap_sret_expr(lhs, slot_map)),
            rhs: Box::new(remap_sret_expr(rhs, slot_map)),
            fast_math: *fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(remap_sret_expr(a, slot_map)),
            b: Box::new(remap_sret_expr(b, slot_map)),
            c: Box::new(remap_sret_expr(c, slot_map)),
        },
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(remap_sret_expr(cond, slot_map)),
            then_val: Box::new(remap_sret_expr(then_val, slot_map)),
            else_val: Box::new(remap_sret_expr(else_val, slot_map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.as_ref().map(|b| Box::new(remap_sret_expr(b, slot_map))),
            index: Box::new(remap_sret_expr(index, slot_map)),
            scale: *scale,
            disp: *disp,
        },
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
            Box::new(remap_sret_expr(c, slot_map)),
        ),
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func: *func,
            args: args.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        other => other.clone(),
    }
}

fn remap_sret_body(
    stmts: &[SirStmt],
    slot_map: &HashMap<usize, usize>,
    callee_sret_slot: usize,
    caller_arr_slot: usize,
) -> Vec<SirStmt> {
    let map_s = |s: usize| -> usize { slot_map.get(&s).copied().unwrap_or(s) };
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Expr(SirExpr::StdCall {func:crate::stdlib::StdFn::SretStore {field},args}) if args.len()==2&&args[0]==SirExpr::Var(callee_sret_slot)=>{
                out.push(SirStmt::FieldAssign {base_slot:caller_arr_slot,offset_slots:*field,val:remap_sret_expr(&args[1],slot_map)});
            },
            SirStmt::Expr(SirExpr::StdCall {
                func: crate::stdlib::StdFn::SliceSet { .. },
                args,
            }) if args.len() == 3 && args[0] == SirExpr::Var(callee_sret_slot) => {
                out.push(SirStmt::IndexAssign {
                    base_slot: caller_arr_slot,
                    idx: remap_sret_expr(&args[1], slot_map),
                    val: remap_sret_expr(&args[2], slot_map),
                });
            }
            SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                slot: map_s(*slot),
                init: remap_sret_expr(init, slot_map),
            }),
            SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                slot: map_s(*slot),
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => out.push(SirStmt::FieldAssign {
                base_slot: map_s(*base_slot),
                offset_slots: *offset_slots,
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => out.push(SirStmt::IndexAssign {
                base_slot: map_s(*base_slot),
                idx: remap_sret_expr(idx, slot_map),
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(remap_sret_expr(e, slot_map))),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond: remap_sret_expr(cond, slot_map),
                then_body: remap_sret_body(then_body, slot_map, callee_sret_slot, caller_arr_slot),
                else_body: remap_sret_body(else_body, slot_map, callee_sret_slot, caller_arr_slot),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut: remap_sret_expr(scrut, slot_map),
                cases: cases
                    .iter()
                    .map(|(vs, b)| {
                        (
                            vs.clone(),
                            remap_sret_body(b, slot_map, callee_sret_slot, caller_arr_slot),
                        )
                    })
                    .collect(),
                default_body: remap_sret_body(
                    default_body,
                    slot_map,
                    callee_sret_slot,
                    caller_arr_slot,
                ),
            }),
            other => out.push(other.clone()),
        }
    }
    out
}


#[cfg(test)]
mod scoped_worker_guard_tests {
    use super::*;
    use crate::{ast::{OptTier,TargetOs},cpu::CpuFeatures,stdlib::StdFn};

    fn program()->CompiledProgram {
        crate::compile_source_with_options("fn main()->int {return 0}",TargetOs::LinuxX86_64,
            CpuFeatures::baseline(),OptTier::O0,None).unwrap().program
    }
    fn with_unreachable(mut p:CompiledProgram)->CompiledProgram {
        let mut unused=p.funcs[0].clone();unused.name="unreachable_a".into();
        let mut twin=unused.clone();twin.name="unreachable_b".into();
        p.funcs.push(unused);p.funcs.push(twin);p
    }
    #[test]
    fn reserved_scope_metadata_blocks_whole_program_pruning_and_icf() {
        for participant in [false,true] {
            let mut p=with_unreachable(program());
            let symbol=p.strings.len();p.strings.push("unreachable_a".into());
            let slot=p.funcs[0].locals.len();
            p.funcs[0].locals.push(LocalSlot {name:"owner".into(),ty:Type::ScopedFutexWord,qword_count:1});
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {
                func:StdFn::ScopedRun {worker:symbol},args:vec![SirExpr::Var(slot),SirExpr::Int(1)]}));
            if participant {p.funcs[1].params.push(("participant".into(),Type::ScopedFutexParticipant,0));}
            let before=p.funcs.clone();let strings=p.strings.clone();
            let mut report=SuperoptReport::default();run_whole_program_opt(&mut p,&mut report);
            assert_eq!(p.funcs,before);assert_eq!(p.strings,strings);
            assert_eq!(report.dead_funcs_pruned,0);assert_eq!(report.icf_merged_funcs,0);
            // This is not a permission to use the synthetic capability.
            assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
        }
        // The guard applies to the participant even if no owner is present.
        let mut p=with_unreachable(program());
        p.funcs[1].ret_ty=Type::ScopedFutexParticipant;
        let before=p.funcs.clone();run_whole_program_opt(&mut p,&mut SuperoptReport::default());
        assert_eq!(p.funcs,before);
    }
    #[test]
    fn programs_without_reserved_scope_metadata_still_run_whole_program_optimization() {
        let mut p=with_unreachable(program());let mut report=SuperoptReport::default();
        run_whole_program_opt(&mut p,&mut report);
        assert_eq!(p.funcs.len(),1);assert_eq!(report.dead_funcs_pruned,2);
    }
}
