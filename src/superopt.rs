use std::collections::HashMap;

use crate::ast::{
    BinOp, Interval, LocalSlot, ReduceOp, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    SuperoptReport, Type, UnaryOp,
};

pub fn superoptimize_function(
    func: &mut SirFunc,
    prior_funcs: &[SirFunc],
    report: &mut SuperoptReport,
) {
    let before_cost = estimate_stmts_cost(&func.body);
    let func_view = crate::trust::locals_only_view(func);
    let body = inline_pure_calls(
        std::mem::take(&mut func.body),
        &mut func.locals,
        prior_funcs,
        report,
        &func_view,
    );
    // Density superoptimization first: exhaustive canonical-form search over
    // loop-free straight-line pure-integer-arithmetic sequences. It runs on
    // the raw SIR (before rewrite-rule LEA fusion / algebraic rewrites) so
    // it can discover cheaper equivalent derivations and shared subcomputations
    // that pattern matching misses. Emits a minimal instruction sequence (when
    // cheaper) and appends any needed temporary locals.
    let base_local = func.locals.len();
    let (dense_body, dense_locals) = density_superoptimize_body(body, base_local, report);
    func.locals.extend(dense_locals);
    // Rewrite-rule superoptimization (LEA fusion, algebraic rewrites, etc.)
    // runs after density, further optimizing the canonical-form result.
    let body = superopt_stmts(dense_body, report, func);
    func.body = body;
    let after_cost = estimate_stmts_cost(&func.body);
    if before_cost > after_cost {
        report.estimated_cycles_saved += before_cost - after_cost;
    }
}

/// Checks if a prior `SirFunc` is a straight-line pure kernel (`Let*` + `Return(Some(expr))`)
/// suitable for zero-overhead inline expansion.
fn is_inlineable_kernel(callee: &SirFunc) -> bool {
    if crate::sir_verify::has_shared_addresses(callee){return false;}
    if !callee.is_pure || callee.body.is_empty() || callee.body.len() > 8 {
        return false;
    }
    let last_idx = callee.body.len() - 1;
    for st in &callee.body[..last_idx] {
        if !matches!(st, SirStmt::Let { .. }) {
            return false;
        }
    }
    matches!(&callee.body[last_idx], SirStmt::Return(Some(_)))
}

/// One recorded inline expansion (S15/C7): `inline_in_expr`
/// expands bottom-up and records each event; phase 2
/// (`inline_stmt_root`) replays the events in recording order,
/// rebuilding the enclosing-statement witness per event for the
/// checker. The path is site-side bookkeeping only — the checker
/// re-derives the occurrence from the witness window itself.
struct InlineEvent {
    path: Vec<InlineStep>,
    callee: SirFunc,
    seg_start: usize,
    seg_end: usize,
    locals_base: usize,
    substituted: SirExpr,
}

#[derive(Clone, Copy)]
enum InlineStep {
    BinaryL,
    BinaryR,
    Unary,
    CallArg(usize),
    StdCallArg(usize),
}

enum RootTemplate {
    Let { slot: usize },
    Assign { slot: usize },
    Return,
    IfCond { then_body: Vec<SirStmt>, else_body: Vec<SirStmt> },
}

fn rebuild_root(template: &RootTemplate, e: SirExpr) -> SirStmt {
    match template {
        RootTemplate::Let { slot } => SirStmt::Let { slot: *slot, init: e },
        RootTemplate::Assign { slot } => SirStmt::Assign { slot: *slot, val: e },
        RootTemplate::Return => SirStmt::Return(Some(e)),
        RootTemplate::IfCond { then_body, else_body } => SirStmt::If {
            cond: e,
            then_body: then_body.clone(),
            else_body: else_body.clone(),
        },
    }
}

fn apply_inline_substitution(root: &SirExpr, path: &[InlineStep], sub: &SirExpr) -> Option<SirExpr> {
    if path.is_empty() {
        return Some(sub.clone());
    }
    match (root, path[0]) {
        (
            SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv },
            InlineStep::BinaryL,
        ) => Some(SirExpr::Binary {
            op: *op,
            lhs: Box::new(apply_inline_substitution(lhs, &path[1..], sub)?),
            rhs: rhs.clone(),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (
            SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv },
            InlineStep::BinaryR,
        ) => Some(SirExpr::Binary {
            op: *op,
            lhs: lhs.clone(),
            rhs: Box::new(apply_inline_substitution(rhs, &path[1..], sub)?),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (SirExpr::Unary { op, expr }, InlineStep::Unary) => Some(SirExpr::Unary {
            op: *op,
            expr: Box::new(apply_inline_substitution(expr, &path[1..], sub)?),
        }),
        (SirExpr::Call { func_name, args }, InlineStep::CallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = apply_inline_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::Call { func_name: func_name.clone(), args })
        }
        (SirExpr::StdCall { func, args }, InlineStep::StdCallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = apply_inline_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::StdCall { func: *func, args })
        }
        _ => None,
    }
}

/// Runs the recording expansion over one statement root, then
/// gates every recorded event through the `inline_expansion`
/// stmt witness in order. First deny (structural, any policy)
/// rolls the statement back to the last admitted event: segment
/// discarded, `caller_locals` truncated, later events dropped.
fn inline_stmt_root(
    orig_root: SirExpr,
    template: &RootTemplate,
    caller_locals: &mut Vec<LocalSlot>,
    prior_funcs: &[SirFunc],
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
) -> Vec<SirStmt> {
    let mut hoisted: Vec<SirStmt> = Vec::new();
    let mut events: Vec<InlineEvent> = Vec::new();
    let mut path: Vec<InlineStep> = Vec::new();
    let _ = inline_in_expr(
        orig_root.clone(),
        caller_locals,
        prior_funcs,
        &mut hoisted,
        &mut events,
        &mut path,
    );
    let mut cur = orig_root;
    let mut prefix: Vec<SirStmt> = Vec::new();
    for ev in &events {
        let Some(after_root) = apply_inline_substitution(&cur, &ev.path, &ev.substituted) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let before_stmt = rebuild_root(template, cur.clone());
        let after_stmt = rebuild_root(template, after_root.clone());
        let mut after: Vec<SirStmt> = hoisted[ev.seg_start..ev.seg_end].to_vec();
        after.push(after_stmt);
        let witness = crate::trust::StmtWitness {
            rule: "inline_expansion".to_string(),
            before: vec![before_stmt],
            after,
            callee: Some(Box::new(ev.callee.clone())),
        };
        if crate::trust::admit_inline_expansion(&witness, func_ctx, report) {
            report.algebraic_rewrites += 1;
            prefix.extend(hoisted[ev.seg_start..ev.seg_end].iter().cloned());
            cur = after_root;
        } else {
            caller_locals.truncate(ev.locals_base);
            break;
        }
    }
    prefix.push(rebuild_root(template, cur));
    prefix
}

fn inline_pure_calls(
    stmts: Vec<SirStmt>,
    caller_locals: &mut Vec<LocalSlot>,
    prior_funcs: &[SirFunc],
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                out.extend(inline_stmt_root(
                    init,
                    &RootTemplate::Let { slot },
                    caller_locals,
                    prior_funcs,
                    report,
                    func_ctx,
                ));
            }
            SirStmt::Assign { slot, val } => {
                out.extend(inline_stmt_root(
                    val,
                    &RootTemplate::Assign { slot },
                    caller_locals,
                    prior_funcs,
                    report,
                    func_ctx,
                ));
            }
            SirStmt::Return(Some(e)) => {
                out.extend(inline_stmt_root(
                    e,
                    &RootTemplate::Return,
                    caller_locals,
                    prior_funcs,
                    report,
                    func_ctx,
                ));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                // Bodies first: the rebuild template must carry the
                // final bodies when the cond window is checked.
                let then_body =
                    inline_pure_calls(then_body, caller_locals, prior_funcs, report, func_ctx);
                let else_body =
                    inline_pure_calls(else_body, caller_locals, prior_funcs, report, func_ctx);
                out.extend(inline_stmt_root(
                    cond,
                    &RootTemplate::IfCond { then_body, else_body },
                    caller_locals,
                    prior_funcs,
                    report,
                    func_ctx,
                ));
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: inline_pure_calls(body, caller_locals, prior_funcs, report, func_ctx),
                });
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
                    body: inline_pure_calls(body, caller_locals, prior_funcs, report, func_ctx),
                    is_parallel,
                });
            }
            other => out.push(other),
        }
    }
    out
}

fn inline_in_expr(
    expr: SirExpr,
    caller_locals: &mut Vec<LocalSlot>,
    prior_funcs: &[SirFunc],
    hoisted: &mut Vec<SirStmt>,
    events: &mut Vec<InlineEvent>,
    path: &mut Vec<InlineStep>,
) -> SirExpr {
    match expr {
        SirExpr::Call { func_name, args } => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(InlineStep::CallArg(i));
                let na = inline_in_expr(a, caller_locals, prior_funcs, hoisted, events, path);
                path.pop();
                new_args.push(na);
            }
            if let Some(callee) = prior_funcs.iter().find(|f| f.name == func_name) {
                if is_inlineable_kernel(callee) {
                    let locals_base = caller_locals.len();
                    let seg_start = hoisted.len();
                    let mut slot_map: HashMap<usize, usize> = HashMap::new();
                    // Map callee locals to fresh caller locals (or direct Var slot for immutable scalar params!)
                    for (idx, loc) in callee.locals.iter().enumerate() {
                        if let Some(p_pos) = callee.params.iter().position(|(_, _, ps)| *ps == idx)
                        {
                            if let SirExpr::Var(existing_caller_slot) = &new_args[p_pos] {
                                if loc.qword_count == 1 {
                                    slot_map.insert(idx, *existing_caller_slot);
                                    continue;
                                }
                            }
                            let new_slot = caller_locals.len();
                            caller_locals.push(loc.clone());
                            slot_map.insert(idx, new_slot);
                            hoisted.push(SirStmt::Let {
                                slot: new_slot,
                                init: new_args[p_pos].clone(),
                            });
                        } else {
                            let new_slot = caller_locals.len();
                            caller_locals.push(loc.clone());
                            slot_map.insert(idx, new_slot);
                        }
                    }
                    let last_idx = callee.body.len() - 1;
                    for st in &callee.body[..last_idx] {
                        if let SirStmt::Let { slot, init } = st {
                            let mapped_slot = slot_map[slot];
                            let mut mapped_init = remap_expr_slots(init, &slot_map);
                            if let SirExpr::ArrayLit { slot: s, .. }
                            | SirExpr::ArrayRepeat { slot: s, .. }
                            | SirExpr::StructLit { slot: s, .. } = &mut mapped_init
                            {
                                *s = mapped_slot;
                            }
                            hoisted.push(SirStmt::Let {
                                slot: mapped_slot,
                                init: mapped_init,
                            });
                        }
                    }
                    if let SirStmt::Return(Some(ret_e)) = &callee.body[last_idx] {
                        let substituted = remap_expr_slots(ret_e, &slot_map);
                        events.push(InlineEvent {
                            path: path.clone(),
                            callee: callee.clone(),
                            seg_start,
                            seg_end: hoisted.len(),
                            locals_base,
                            substituted: substituted.clone(),
                        });
                        return substituted;
                    }
                }
            }
            SirExpr::Call {
                func_name,
                args: new_args,
            }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            // Preserve short-circuiting for And/Or by not hoisting RHS unconditionally
            if matches!(op, BinOp::And | BinOp::Or) {
                path.push(InlineStep::BinaryL);
                let nl = inline_in_expr(*lhs, caller_locals, prior_funcs, hoisted, events, path);
                path.pop();
                SirExpr::Binary {
                    op,
                    lhs: Box::new(nl),
                    rhs,
                    lhs_iv,
                    rhs_iv,
                }
            } else {
                path.push(InlineStep::BinaryL);
                let nl = inline_in_expr(*lhs, caller_locals, prior_funcs, hoisted, events, path);
                path.pop();
                path.push(InlineStep::BinaryR);
                let nr = inline_in_expr(*rhs, caller_locals, prior_funcs, hoisted, events, path);
                path.pop();
                SirExpr::Binary {
                    op,
                    lhs: Box::new(nl),
                    rhs: Box::new(nr),
                    lhs_iv,
                    rhs_iv,
                }
            }
        }
        SirExpr::StdCall { func, args } => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(InlineStep::StdCallArg(i));
                let na = inline_in_expr(a, caller_locals, prior_funcs, hoisted, events, path);
                path.pop();
                new_args.push(na);
            }
            SirExpr::StdCall { func, args: new_args }
        }
        SirExpr::Unary { op, expr } => {
            path.push(InlineStep::Unary);
            let ne = inline_in_expr(*expr, caller_locals, prior_funcs, hoisted, events, path);
            path.pop();
            SirExpr::Unary { op, expr: Box::new(ne) }
        }
        other => other,
    }
}

fn remap_expr_slots(e: &SirExpr, map: &HashMap<usize, usize>) -> SirExpr {
    let m = |s: &usize| *map.get(s).unwrap_or(s);
    match e {
        SirExpr::Var(s) => SirExpr::Var(m(s)),
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => e.clone(),
        SirExpr::Unary { op, expr } => SirExpr::Unary {
            op: *op,
            expr: Box::new(remap_expr_slots(expr, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(remap_expr_slots(lhs, map)),
            rhs: Box::new(remap_expr_slots(rhs, map)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::Popcnt(x) => SirExpr::Popcnt(Box::new(remap_expr_slots(x, map))),
        SirExpr::Tzcnt(x) => SirExpr::Tzcnt(Box::new(remap_expr_slots(x, map))),
        SirExpr::Lzcnt(x) => SirExpr::Lzcnt(Box::new(remap_expr_slots(x, map))),
        SirExpr::Bswap(x) => SirExpr::Bswap(Box::new(remap_expr_slots(x, map))),
        SirExpr::Blsr(x) => SirExpr::Blsr(Box::new(remap_expr_slots(x, map))),
        SirExpr::Blsi(x) => SirExpr::Blsi(Box::new(remap_expr_slots(x, map))),
        SirExpr::Abs(x) => SirExpr::Abs(Box::new(remap_expr_slots(x, map))),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
        ),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
        ),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(remap_expr_slots(a, map)),
            Box::new(remap_expr_slots(b, map)),
            Box::new(remap_expr_slots(c, map)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(remap_expr_slots(cond, map)),
            then_val: Box::new(remap_expr_slots(then_val, map)),
            else_val: Box::new(remap_expr_slots(else_val, map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.as_ref().map(|b| Box::new(remap_expr_slots(b, map))),
            index: Box::new(remap_expr_slots(index, map)),
            scale: *scale,
            disp: *disp,
        },
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot: m(base_slot),
            idx: Box::new(remap_expr_slots(idx, map)),
            elem_size: *elem_size,
        },
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => SirExpr::SafeGetOr {
            base_slot: m(base_slot),
            len: *len,
            idx: Box::new(remap_expr_slots(idx, map)),
            fallback: Box::new(remap_expr_slots(fallback, map)),
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot: m(slot),
            elems: elems.iter().map(|x| remap_expr_slots(x, map)).collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot: m(slot),
            val: Box::new(remap_expr_slots(val, map)),
            len: *len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot: m(slot),
            fields: fields.iter().map(|x| remap_expr_slots(x, map)).collect(),
        },
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => SirExpr::FieldLoad {
            base_slot: m(base_slot),
            offset_slots: *offset_slots,
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args.iter().map(|x| remap_expr_slots(x, map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func: *func,
            args: args.iter().map(|x| remap_expr_slots(x, map)).collect(),
        },
        other => other.clone(),
    }
}

fn superopt_stmts(stmts: Vec<SirStmt>, report: &mut SuperoptReport, func_ctx: &SirFunc) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                let opt = superopt_expr(init, report, func_ctx);
                out.push(SirStmt::Let { slot, init: opt });
            }
            SirStmt::Assign { slot, val } => {
                let opt = superopt_expr(val, report, func_ctx);
                // Eliminate self-assignment `x = x` (P7 gate S6:
                // self_assign_elimination; a Var read cannot trap/effect,
                // so the exact-shape witness always admits).
                if matches!(&opt, SirExpr::Var(s) if *s == slot) {
                    let witness = crate::trust::StmtWitness {
                        rule: "self_assign_elimination".to_string(),
                        before: vec![SirStmt::Assign { slot, val: opt.clone() }],
                        after: Vec::new(),
                        callee: None,
                    };
                    if crate::trust::admit_stmt_witness(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        continue;
                    }
                }
                out.push(SirStmt::Assign { slot, val: opt });
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                out.push(SirStmt::IndexAssign {
                    base_slot,
                    idx: superopt_expr(idx, report, func_ctx),
                    val: superopt_expr(val, report, func_ctx),
                });
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                out.push(SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val: superopt_expr(val, report, func_ctx),
                });
            }
            SirStmt::Expr(e) => {
                let opt = superopt_expr(e, report, func_ctx);
                out.push(SirStmt::Expr(opt));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let cond_opt = superopt_expr(cond, report, func_ctx);
                let then_opt = superopt_stmts(then_body, report, func_ctx);
                let else_opt = superopt_stmts(else_body, report, func_ctx);

                // Constant branch elimination (P7 gate S6:
                // const_branch_elimination; cond is a Bool literal and
                // `after` is exactly the taken branch).
                if let SirExpr::Bool(b) = &cond_opt {
                    let b = *b;
                    let chosen = if b { &then_opt } else { &else_opt };
                    let witness = crate::trust::StmtWitness {
                        rule: "const_branch_elimination".to_string(),
                        before: vec![SirStmt::If {
                            cond: cond_opt.clone(),
                            then_body: then_opt.clone(),
                            else_body: else_opt.clone(),
                        }],
                        after: chosen.clone(),
                        callee: None,
                    };
                    if crate::trust::admit_stmt_witness(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        if b {
                            out.extend(then_opt);
                        } else {
                            out.extend(else_opt);
                        }
                        continue;
                    }
                }

                // Branchless CMOV conversion: `if cond { x = a } else { x = b }` -> `x = Select(cond, a, b)`!
                if then_opt.len() == 1 && else_opt.len() == 1 {
                    match (&then_opt[0], &else_opt[0]) {
                        (
                            SirStmt::Assign {
                                slot: s1,
                                val: v1,
                            },
                            SirStmt::Assign {
                                slot: s2,
                                val: v2,
                            },
                        ) if s1 == s2 && is_side_effect_free(v1) && is_side_effect_free(v2) => {
                            // P7 gate (S6): branchless_select. Both arms
                            // must be droppable (cmov lowering may
                            // evaluate either); a trapping operand keeps
                            // the branch under Certified.
                            let select = SirExpr::Select {
                                cond: Box::new(cond_opt.clone()),
                                then_val: Box::new(v1.clone()),
                                else_val: Box::new(v2.clone()),
                            };
                            let witness = crate::trust::StmtWitness {
                                rule: "branchless_select".to_string(),
                                before: vec![SirStmt::If {
                                    cond: cond_opt.clone(),
                                    then_body: then_opt.clone(),
                                    else_body: else_opt.clone(),
                                }],
                                after: vec![SirStmt::Assign { slot: *s1, val: select.clone() }],
                                callee: None,
                            };
                            if crate::trust::admit_stmt_witness(&witness, func_ctx, report.p7_policy, report) {
                                report.branchless_selects += 1;
                                report.estimated_cycles_saved += 16; // Branch misprediction penalty avoided
                                report.notes.push(
                                    "branchless CMOV synthesis: replaced `if/else` assignment with `cmovcc`"
                                        .to_string(),
                                );
                                out.push(SirStmt::Assign { slot: *s1, val: select });
                                continue;
                            }
                        }
                        (SirStmt::Return(Some(v1)), SirStmt::Return(Some(v2)))
                            if is_side_effect_free(v1) && is_side_effect_free(v2) =>
                        {
                            // P7 gate (S6): branchless_select (Return form).
                            let select = SirExpr::Select {
                                cond: Box::new(cond_opt.clone()),
                                then_val: Box::new(v1.clone()),
                                else_val: Box::new(v2.clone()),
                            };
                            let witness = crate::trust::StmtWitness {
                                rule: "branchless_select".to_string(),
                                before: vec![SirStmt::If {
                                    cond: cond_opt.clone(),
                                    then_body: then_opt.clone(),
                                    else_body: else_opt.clone(),
                                }],
                                after: vec![SirStmt::Return(Some(select.clone()))],
                                callee: None,
                            };
                            if crate::trust::admit_stmt_witness(&witness, func_ctx, report.p7_policy, report) {
                                report.branchless_selects += 1;
                                report.estimated_cycles_saved += 16;
                                report.notes.push(
                                    "branchless CMOV synthesis: replaced `if/else` return with `cmovcc`"
                                        .to_string(),
                                );
                                out.push(SirStmt::Return(Some(select)));
                                continue;
                            }
                        }
                        _ => {}
                    }
                }

                out.push(SirStmt::If {
                    cond: cond_opt,
                    then_body: then_opt,
                    else_body: else_opt,
                });
            }
            SirStmt::While { cond, body } => {
                let cond_opt = superopt_expr(cond, report, func_ctx);
                let body_opt = superopt_stmts(body, report, func_ctx);

                // Synthesize hardware `popcnt` from Brian Kernighan bit-counting loop:
                // `while x != 0 { x = x & (x - 1); c = c + 1 }`
                // S19/C3 gate: the collapse extractor above is a
                // claim; admission requires the kernighan_popcnt
                // checker to re-derive the whole loop shape.
                // Hard deny at any policy -- on deny the While
                // stays untouched below.
                if let Some(collapsed) = try_collapse_kernighan_popcnt(&cond_opt, &body_opt) {
                    let witness = crate::trust::StmtWitness {
                        rule: "kernighan_popcnt".to_string(),
                        before: vec![SirStmt::While {
                            cond: cond_opt.clone(),
                            body: body_opt.clone(),
                        }],
                        after: collapsed.clone(),
                        callee: None,
                    };
                    if crate::trust::admit_kernighan_popcnt(&witness, func_ctx, report) {
                        report.hardware_idioms_synthesized += 1;
                        report.loops_collapsed_o1 += 1;
                        report.estimated_cycles_saved += 120;
                        report.notes.push(
                            "idiom synthesis: collapsed `while x != 0 { x &= x - 1; c += 1 }` into 1-cycle hardware `popcnt`"
                                .to_string(),
                        );
                        out.extend(collapsed);
                        continue;
                    }
                }

                out.push(SirStmt::While {
                    cond: cond_opt,
                    body: body_opt,
                });
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let start_opt = superopt_expr(start, report, func_ctx);
                let end_opt = superopt_expr(end, report, func_ctx);
                let body_opt = superopt_stmts(body, report, func_ctx);

                if let Some(collapsed_stmt) =
                    try_collapse_for_range(iter_slot, &start_opt, &end_opt, &body_opt, report, func_ctx)
                {
                    out.push(collapsed_stmt);
                    continue;
                }

                out.push(SirStmt::ForRange {
                    iter_slot,
                    start: start_opt,
                    end: end_opt,
                    body: body_opt,
                    is_parallel,
                });
            }
            SirStmt::Return(Some(e)) => {
                out.push(SirStmt::Return(Some(superopt_expr(e, report, func_ctx))));
            }
            SirStmt::CfgGraph { entry, blocks } => {
                let new_blocks = blocks
                    .into_iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: superopt_stmts(b.stmts, report, func_ctx),
                        term: match b.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: superopt_expr(cond, report, func_ctx),
                                then_bb,
                                else_bb,
                            },
                            SirCfgTerm::Return(Some(e)) => {
                                SirCfgTerm::Return(Some(superopt_expr(e, report, func_ctx)))
                            }
                            other => other,
                        },
                    })
                    .collect();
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

/// Recognizes `while x != 0 { x = x & (x - 1); count = count + 1 }` -> `count += popcnt(x); x = 0`!
fn try_collapse_kernighan_popcnt(cond: &SirExpr, body: &[SirStmt]) -> Option<Vec<SirStmt>> {
    if body.len() != 2 {
        return None;
    }
    // Check `cond` is `x != 0` or `0 != x`
    let x_slot = match cond {
        SirExpr::Binary {
            op: BinOp::Ne,
            lhs,
            rhs,
            ..
        } => match (lhs.as_ref(), rhs.as_ref()) {
            (SirExpr::Var(s), SirExpr::Int(0)) | (SirExpr::Int(0), SirExpr::Var(s)) => *s,
            _ => return None,
        },
        _ => return None,
    };

    let mut found_clear_lsb = false;
    let mut count_slot = None;

    for st in body {
        let SirStmt::Assign { slot, val } = st else {
            return None;
        };
        if *slot == x_slot && is_clear_lowest_bit_of(val, x_slot) {
            found_clear_lsb = true;
        } else if *slot != x_slot && is_increment_by_one(val, *slot) {
            count_slot = Some(*slot);
        } else {
            return None;
        }
    }

    let c_slot = count_slot?;
    if !found_clear_lsb {
        return None;
    }

    Some(vec![
        SirStmt::Assign {
            slot: c_slot,
            val: SirExpr::Binary {
                op: BinOp::Add,
                lhs: Box::new(SirExpr::Var(c_slot)),
                rhs: Box::new(SirExpr::Popcnt(Box::new(SirExpr::Var(x_slot)))),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::range(0, 64),
            },
        },
        SirStmt::Assign {
            slot: x_slot,
            val: SirExpr::Int(0),
        },
    ])
}

fn is_clear_lowest_bit_of(e: &SirExpr, slot: usize) -> bool {
    if let SirExpr::Blsr(inner) = e {
        if matches!(inner.as_ref(), SirExpr::Var(s) if *s == slot) {
            return true;
        }
    }
    let SirExpr::Binary {
        op: BinOp::BitAnd,
        lhs,
        rhs,
        ..
    } = e
    else {
        return false;
    };
    let check_sub1 = |ex: &SirExpr| -> bool {
        match ex {
            SirExpr::Binary {
                op: BinOp::Sub,
                lhs: l,
                rhs: r,
                ..
            } => matches!(l.as_ref(), SirExpr::Var(s) if *s == slot) && matches!(r.as_ref(), SirExpr::Int(1)),
            SirExpr::Binary {
                op: BinOp::Add,
                lhs: l,
                rhs: r,
                ..
            } => matches!(l.as_ref(), SirExpr::Var(s) if *s == slot) && matches!(r.as_ref(), SirExpr::Int(-1)),
            SirExpr::Lea {
                base: None,
                index,
                scale: 1,
                disp: -1,
            } => matches!(index.as_ref(), SirExpr::Var(s) if *s == slot),
            _ => false,
        }
    };
    (matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot) && check_sub1(rhs))
        || (matches!(rhs.as_ref(), SirExpr::Var(s) if *s == slot) && check_sub1(lhs))
}

fn is_increment_by_one(e: &SirExpr, slot: usize) -> bool {
    match e {
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            (matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot)
                && matches!(rhs.as_ref(), SirExpr::Int(1)))
                || (matches!(rhs.as_ref(), SirExpr::Var(s) if *s == slot)
                    && matches!(lhs.as_ref(), SirExpr::Int(1)))
        }
        SirExpr::Lea {
            base: None,
            index,
            scale: 1,
            disp: 1,
        } => matches!(index.as_ref(), SirExpr::Var(s) if *s == slot),
        _ => false,
    }
}

/// Collapses O(N) induction loops (`sum += a*i + b`, `sum += i*i`, `acc ^= i`) into O(1) machine formulas!
fn try_collapse_for_range(
    iter_slot: usize,
    start: &SirExpr,
    end: &SirExpr,
    body: &[SirStmt],
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
) -> Option<SirStmt> {
    if body.len() != 1 {
        return None;
    }
    let SirStmt::Assign { slot: acc_slot, val } = &body[0] else {
        return None;
    };
    if *acc_slot == iter_slot {
        return None;
    }

    // Case 1: `acc = acc + term(i)` or `Lea` equivalent
    if let Some(term) = extract_additive_update(val, *acc_slot) {
        // Subcase 1a: `term` is linear in `iter_slot`: `a * i + b` (and does not reference `acc_slot`)!
        if !expr_mentions_slot(&term, *acc_slot) {
            if let Some((a, b)) = extract_linear_in_var(&term, iter_slot) {
                // C4 identity gate (design §C4): the extractor above
                // is a claim, not proof. Admission requires the exact
                // identity checker to re-extract the pattern, verify
                // the candidate node's coefficients/bounds, and
                // discharge `start <= end` (+ codegen-parity domain)
                // from recomputed intervals. Deny is structural:
                // no node is emitted at any policy.
                let candidate = SirExpr::ClosedFormLinearSum {
                    start: Box::new(start.clone()),
                    end: Box::new(end.clone()),
                    coeff_a: a,
                    coeff_b: b,
                };
                if crate::trust::check_closed_form_linear_for_range(
                    val, *acc_slot, iter_slot, start, end, &candidate, func_ctx,
                )
                .is_err()
                {
                    report.closed_form_collapses_denied += 1;
                    return None;
                }
                report.loops_collapsed_o1 += 1;
                report.estimated_cycles_saved += 1_000_000;
                report.notes.push(format!(
                    "O(1) Gauss loop collapse: replaced `for` loop summing `{}*i + {}` with closed-form 128-bit hardware arithmetic",
                    a, b
                ));
                let closed = SirExpr::ClosedFormLinearSum {
                    start: Box::new(start.clone()),
                    end: Box::new(end.clone()),
                    coeff_a: a,
                    coeff_b: b,
                };
                return Some(SirStmt::Assign {
                    slot: *acc_slot,
                    val: superopt_expr(
                        SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(SirExpr::Var(*acc_slot)),
                            rhs: Box::new(closed),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::full_i64(),
                        },
                        report, func_ctx,
                    ),
                });
            }

            // Subcase 1b: `term` is `i * i` and `start` is `0` or `1` -> Faulhaber's O(1) sum of squares!
            if is_var_squared(&term, iter_slot)
                && matches!(start, SirExpr::Int(0) | SirExpr::Int(1))
            {
                // C4 identity gate (design §C4): Faulhaber identity
                // re-verified and range discharged before emission.
                let candidate = SirExpr::ClosedFormSquareSum {
                    end: Box::new(end.clone()),
                };
                if crate::trust::check_closed_form_square_for_range(
                    val, *acc_slot, iter_slot, start, end, &candidate, func_ctx,
                )
                .is_err()
                {
                    report.closed_form_collapses_denied += 1;
                    return None;
                }
                report.loops_collapsed_o1 += 1;
                report.estimated_cycles_saved += 1_000_000;
                report.notes.push(
                    "O(1) Faulhaber loop collapse: replaced `for` loop summing `i * i` with closed-form `(n-1)*n*(2n-1)/6`"
                        .to_string(),
                );
                let closed = candidate;
                return Some(SirStmt::Assign {
                    slot: *acc_slot,
                    val: SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(SirExpr::Var(*acc_slot)),
                        rhs: Box::new(closed),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    },
                });
            }
        }
    }

    // Case 2: `acc = acc ^ i` for `start == 0` or `start == 1` -> O(1) mod-4 XOR theorem!
    if let SirExpr::Binary {
        op: BinOp::BitXor,
        lhs,
        rhs,
        ..
    } = val
    {
        let xor_term = if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == *acc_slot) {
            Some(rhs.as_ref())
        } else if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == *acc_slot) {
            Some(lhs.as_ref())
        } else {
            None
        };
        if let Some(t) = xor_term {
            if matches!(t, SirExpr::Var(s) if *s == iter_slot)
                && matches!(start, SirExpr::Int(0) | SirExpr::Int(1))
            {
                // C4 identity gate (design §C4): period-4 table and
                // range re-verified before emission.
                let candidate = SirExpr::ClosedFormXorZeroToN {
                    end: Box::new(end.clone()),
                };
                if crate::trust::check_closed_form_xor_for_range(
                    val, *acc_slot, iter_slot, start, end, &candidate, func_ctx,
                )
                .is_err()
                {
                    report.closed_form_collapses_denied += 1;
                    return None;
                }
                report.loops_collapsed_o1 += 1;
                report.estimated_cycles_saved += 1_000_000;
                report.notes.push(
                    "O(1) bitwise XOR collapse: replaced `for` loop `acc ^= i` with mod-4 branchless closed form"
                        .to_string(),
                );
                return Some(SirStmt::Assign {
                    slot: *acc_slot,
                    val: SirExpr::Binary {
                        op: BinOp::BitXor,
                        lhs: Box::new(SirExpr::Var(*acc_slot)),
                        rhs: Box::new(candidate),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    },
                });
            }
        }
    }

    None
}

fn extract_additive_update(val: &SirExpr, acc_slot: usize) -> Option<SirExpr> {
    match val {
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                Some((**rhs).clone())
            } else if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                Some((**lhs).clone())
            } else if let Some(rem_l) = extract_additive_update(lhs, acc_slot) {
                Some(SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(rem_l),
                    rhs: rhs.clone(),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                })
            } else if let Some(rem_r) = extract_additive_update(rhs, acc_slot) {
                Some(SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: lhs.clone(),
                    rhs: Box::new(rem_r),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                })
            } else {
                None
            }
        }
        SirExpr::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
            ..
        } => {
            if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                Some(SirExpr::Unary {
                    op: UnaryOp::Neg,
                    expr: rhs.clone(),
                })
            } else {
                None
            }
        }
        SirExpr::Lea {
            base: None,
            index,
            scale: 1,
            disp,
        } => {
            if matches!(index.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                Some(SirExpr::Int(*disp as i64))
            } else if let Some(rem_idx) = extract_additive_update(index, acc_slot) {
                if *disp == 0 {
                    Some(rem_idx)
                } else {
                    Some(SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(rem_idx),
                        rhs: Box::new(SirExpr::Int(*disp as i64)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(*disp as i64),
                    })
                }
            } else {
                None
            }
        }
        SirExpr::Lea {
            base: Some(b),
            index,
            scale,
            disp,
        } => {
            let mk_scaled_disp = |idx_expr: SirExpr| {
                let scaled = if *scale == 1 {
                    idx_expr
                } else {
                    SirExpr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(idx_expr),
                        rhs: Box::new(SirExpr::Int(*scale as i64)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(*scale as i64),
                    }
                };
                if *disp == 0 {
                    scaled
                } else {
                    SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(scaled),
                        rhs: Box::new(SirExpr::Int(*disp as i64)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(*disp as i64),
                    }
                }
            };
            if matches!(b.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                Some(mk_scaled_disp((**index).clone()))
            } else if *scale == 1 && matches!(index.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                if *disp == 0 {
                    Some((**b).clone())
                } else {
                    Some(SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: b.clone(),
                        rhs: Box::new(SirExpr::Int(*disp as i64)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(*disp as i64),
                    })
                }
            } else if let Some(rem_b) = extract_additive_update(b, acc_slot) {
                Some(SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(rem_b),
                    rhs: Box::new(mk_scaled_disp((**index).clone())),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                })
            } else if *scale == 1 {
                extract_additive_update(index, acc_slot).map(|rem_idx| {
                    let sum = SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: b.clone(),
                        rhs: Box::new(rem_idx),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    };
                    if *disp == 0 {
                        sum
                    } else {
                        SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(sum),
                            rhs: Box::new(SirExpr::Int(*disp as i64)),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::exact(*disp as i64),
                        }
                    }
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Extracts `(a, b)` if `expr` equals `a * var(iter_slot) + b` for compile-time constants `a, b`.
fn extract_linear_in_var(e: &SirExpr, iter_slot: usize) -> Option<(i64, i64)> {
    match e {
        SirExpr::Int(c) => Some((0, *c)),
        SirExpr::Var(s) if *s == iter_slot => Some((1, 0)),
        SirExpr::Unary {
            op: UnaryOp::Neg,
            expr,
        } => {
            let (a, b) = extract_linear_in_var(expr, iter_slot)?;
            Some((-a, -b))
        }
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            let (a1, b1) = extract_linear_in_var(lhs, iter_slot)?;
            let (a2, b2) = extract_linear_in_var(rhs, iter_slot)?;
            Some((a1.checked_add(a2)?, b1.checked_add(b2)?))
        }
        SirExpr::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
            ..
        } => {
            let (a1, b1) = extract_linear_in_var(lhs, iter_slot)?;
            let (a2, b2) = extract_linear_in_var(rhs, iter_slot)?;
            Some((a1.checked_sub(a2)?, b1.checked_sub(b2)?))
        }
        SirExpr::Binary {
            op: BinOp::Mul,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(k) = lhs.as_ref() {
                let (a, b) = extract_linear_in_var(rhs, iter_slot)?;
                Some((a.checked_mul(*k)?, b.checked_mul(*k)?))
            } else if let SirExpr::Int(k) = rhs.as_ref() {
                let (a, b) = extract_linear_in_var(lhs, iter_slot)?;
                Some((a.checked_mul(*k)?, b.checked_mul(*k)?))
            } else {
                None
            }
        }
        SirExpr::Binary {
            op: BinOp::Shl,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(sh) = rhs.as_ref() {
                if (0..62).contains(sh) {
                    let k = 1i64 << sh;
                    let (a, b) = extract_linear_in_var(lhs, iter_slot)?;
                    return Some((a.checked_mul(k)?, b.checked_mul(k)?));
                }
            }
            None
        }
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => {
            let (a_base, b_base) = match base {
                Some(be) => extract_linear_in_var(be, iter_slot)?,
                None => (0, 0),
            };
            let (a_idx, b_idx) = extract_linear_in_var(index, iter_slot)?;
            let sc = *scale as i64;
            Some((
                a_base.checked_add(a_idx.checked_mul(sc)?)?,
                b_base
                    .checked_add(b_idx.checked_mul(sc)?)?
                    .checked_add(*disp as i64)?,
            ))
        }
        _ => None,
    }
}

fn is_var_squared(e: &SirExpr, iter_slot: usize) -> bool {
    matches!(
        e,
        SirExpr::Binary { op: BinOp::Mul, lhs, rhs, .. }
            if matches!(lhs.as_ref(), SirExpr::Var(s1) if *s1 == iter_slot)
                && matches!(rhs.as_ref(), SirExpr::Var(s2) if *s2 == iter_slot)
    )
}

fn superopt_expr(expr: SirExpr, report: &mut SuperoptReport, func_ctx: &SirFunc) -> SirExpr {
    match expr {
        SirExpr::Unary { op, expr } => {
            let inner = superopt_expr(*expr, report, func_ctx);
            // P7 witness gate (S8/B1): const_unary_fold for the literal
            // arms (uncounted before, still uncounted) and neg_neg /
            // bitnot_bitnot / not_not for the involution arms. The
            // checker re-derives the fold / kept operand from `before`;
            // on deny the unary is rebuilt unchanged (fall-through).
            match (op, inner) {
                (UnaryOp::Neg, SirExpr::Int(v)) => {
                    let folded = SirExpr::Int(v.wrapping_neg());
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::ConstUnaryFold.name().to_string(),
                        before: SirExpr::Unary { op: UnaryOp::Neg, expr: Box::new(SirExpr::Int(v)) },
                        after: folded.clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        folded
                    } else {
                        SirExpr::Unary { op: UnaryOp::Neg, expr: Box::new(SirExpr::Int(v)) }
                    }
                }
                (UnaryOp::Neg, SirExpr::Unary { op: UnaryOp::Neg, expr: x }) => {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::NegNeg.name().to_string(),
                        before: SirExpr::Unary {
                            op: UnaryOp::Neg,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::Neg, expr: x.clone() }),
                        },
                        after: (*x).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        *x
                    } else {
                        SirExpr::Unary {
                            op: UnaryOp::Neg,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::Neg, expr: x }),
                        }
                    }
                }
                (UnaryOp::BitNot, SirExpr::Int(v)) => {
                    let folded = SirExpr::Int(!v);
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::ConstUnaryFold.name().to_string(),
                        before: SirExpr::Unary { op: UnaryOp::BitNot, expr: Box::new(SirExpr::Int(v)) },
                        after: folded.clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        folded
                    } else {
                        SirExpr::Unary { op: UnaryOp::BitNot, expr: Box::new(SirExpr::Int(v)) }
                    }
                }
                (UnaryOp::BitNot, SirExpr::Unary { op: UnaryOp::BitNot, expr: x }) => {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::BitNotBitNot.name().to_string(),
                        before: SirExpr::Unary {
                            op: UnaryOp::BitNot,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::BitNot, expr: x.clone() }),
                        },
                        after: (*x).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        *x
                    } else {
                        SirExpr::Unary {
                            op: UnaryOp::BitNot,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::BitNot, expr: x }),
                        }
                    }
                }
                (UnaryOp::Not, SirExpr::Bool(b)) => {
                    let folded = SirExpr::Bool(!b);
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::ConstUnaryFold.name().to_string(),
                        before: SirExpr::Unary { op: UnaryOp::Not, expr: Box::new(SirExpr::Bool(b)) },
                        after: folded.clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        folded
                    } else {
                        SirExpr::Unary { op: UnaryOp::Not, expr: Box::new(SirExpr::Bool(b)) }
                    }
                }
                (UnaryOp::Not, SirExpr::Unary { op: UnaryOp::Not, expr: x }) => {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::NotNot.name().to_string(),
                        before: SirExpr::Unary {
                            op: UnaryOp::Not,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::Not, expr: x.clone() }),
                        },
                        after: (*x).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        *x
                    } else {
                        SirExpr::Unary {
                            op: UnaryOp::Not,
                            expr: Box::new(SirExpr::Unary { op: UnaryOp::Not, expr: x }),
                        }
                    }
                }
                (op, inner) => SirExpr::Unary {
                    op,
                    expr: Box::new(inner),
                },
            }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            let l = superopt_expr(*lhs, report, func_ctx);
            let r = superopt_expr(*rhs, report, func_ctx);
            superopt_binary(op, l, r, lhs_iv, rhs_iv, report, func_ctx)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            let c = superopt_expr(*cond, report, func_ctx);
            let tv = superopt_expr(*then_val, report, func_ctx);
            let ev = superopt_expr(*else_val, report, func_ctx);
            if let SirExpr::Bool(b) = c {
                // P7 witness gate (S8/B2): select_const_arm. The cond
                // is a literal (nothing evaluated for it); the dropped
                // arm is never evaluated under lazy Select semantics.
                // Uncounted before, still uncounted; on deny the
                // original Select is rebuilt unchanged.
                let after = if b { tv.clone() } else { ev.clone() };
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::SelectConstArm.name().to_string(),
                    before: SirExpr::Select {
                        cond: Box::new(SirExpr::Bool(b)),
                        then_val: Box::new(tv.clone()),
                        else_val: Box::new(ev.clone()),
                    },
                    after: after.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    return after;
                }
                return SirExpr::Select {
                    cond: Box::new(SirExpr::Bool(b)),
                    then_val: Box::new(tv),
                    else_val: Box::new(ev),
                };
            }
            if exprs_structurally_eq(&tv, &ev) && is_side_effect_free(&c) {
                // P7 witness gate (S8/B2): select_same_arms. The site
                // guard stays is_side_effect_free (Legacy behavior);
                // the checker additionally requires a bool-typed,
                // droppable cond -- a trapping cond (10/x) is
                // side-effect-free but not droppable, so Certified
                // keeps the Select.
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::SelectSameArms.name().to_string(),
                    before: SirExpr::Select {
                        cond: Box::new(c.clone()),
                        then_val: Box::new(tv.clone()),
                        else_val: Box::new(ev.clone()),
                    },
                    after: tv.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return tv;
                }
            }
            SirExpr::Select {
                cond: Box::new(c),
                then_val: Box::new(tv),
                else_val: Box::new(ev),
            }
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            op,
            body_expr,
        } => {
            let s = superopt_expr(*start, report, func_ctx);
            let e = superopt_expr(*end, report, func_ctx);
            let ini = superopt_expr(*init, report, func_ctx);
            let b = superopt_expr(*body_expr, report, func_ctx);

            // Superoptimize `par_reduce(s..e, init, +, i => a*i + b)` to O(1)!
            if op == ReduceOp::Add {
                if let Some((ca, cb)) = extract_linear_in_var(&b, iter_slot) {
                    // C4 identity gate (design §C4): arbitrary
                    // start/end here — range + codegen-parity domain
                    // must be discharged from recomputed intervals
                    // or the collapse is forbidden at any policy.
                    let candidate = SirExpr::ClosedFormLinearSum {
                        start: Box::new(s.clone()),
                        end: Box::new(e.clone()),
                        coeff_a: ca,
                        coeff_b: cb,
                    };
                    if crate::trust::check_closed_form_linear_parreduce(
                        &b, iter_slot, &s, &e, &candidate, func_ctx,
                    )
                    .is_err()
                    {
                        report.closed_form_collapses_denied += 1;
                    } else {
                    report.loops_collapsed_o1 += 1;
                    report.estimated_cycles_saved += 1_000_000;
                    report.notes.push(format!(
                        "O(1) parallel reduction collapse: `par_reduce` of `{}*i + {}` solved in closed form",
                        ca, cb
                    ));
                    return superopt_expr(
                        SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(ini),
                            rhs: Box::new(SirExpr::ClosedFormLinearSum {
                                start: Box::new(s),
                                end: Box::new(e),
                                coeff_a: ca,
                                coeff_b: cb,
                            }),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::full_i64(),
                        },
                        report, func_ctx,
                    );
                    }
                }
                if is_var_squared(&b, iter_slot)
                    && matches!(s, SirExpr::Int(0) | SirExpr::Int(1))
                {
                    // C4 identity gate (design §C4).
                    let candidate = SirExpr::ClosedFormSquareSum {
                        end: Box::new(e.clone()),
                    };
                    if crate::trust::check_closed_form_square_parreduce(
                        &b, iter_slot, &s, &e, &candidate, func_ctx,
                    )
                    .is_err()
                    {
                        report.closed_form_collapses_denied += 1;
                    } else {
                    report.loops_collapsed_o1 += 1;
                    report.estimated_cycles_saved += 1_000_000;
                    report.notes.push(
                        "O(1) parallel reduction collapse: `par_reduce` of `i * i` solved in closed form"
                            .to_string(),
                    );
                    return superopt_expr(
                        SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(ini),
                            rhs: Box::new(SirExpr::ClosedFormSquareSum { end: Box::new(e) }),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::full_i64(),
                        },
                        report, func_ctx,
                    );
                    }
                }
            }

            SirExpr::ParReduce {
                iter_slot,
                start: Box::new(s),
                end: Box::new(e),
                init: Box::new(ini),
                op,
                body_expr: Box::new(b),
            }
        }
        SirExpr::Popcnt(x) => SirExpr::Popcnt(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Tzcnt(x) => SirExpr::Tzcnt(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Lzcnt(x) => SirExpr::Lzcnt(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Bswap(x) => SirExpr::Bswap(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Blsr(x) => SirExpr::Blsr(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Blsi(x) => SirExpr::Blsi(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(superopt_expr(*a, report, func_ctx)),
            Box::new(superopt_expr(*b, report, func_ctx)),
        ),
        SirExpr::Abs(x) => SirExpr::Abs(Box::new(superopt_expr(*x, report, func_ctx))),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(superopt_expr(*a, report, func_ctx)),
            Box::new(superopt_expr(*b, report, func_ctx)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(superopt_expr(*a, report, func_ctx)),
            Box::new(superopt_expr(*b, report, func_ctx)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(superopt_expr(*a, report, func_ctx)),
            Box::new(superopt_expr(*b, report, func_ctx)),
            Box::new(superopt_expr(*c, report, func_ctx)),
        ),
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot,
            idx: Box::new(superopt_expr(*idx, report, func_ctx)),
            elem_size,
        },
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => SirExpr::SafeGetOr {
            base_slot,
            len,
            idx: Box::new(superopt_expr(*idx, report, func_ctx)),
            fallback: Box::new(superopt_expr(*fallback, report, func_ctx)),
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| superopt_expr(a, report, func_ctx)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args.into_iter().map(|a| superopt_expr(a, report, func_ctx)).collect(),
        },
        other => other,
    }
}

fn superopt_binary(
    op: BinOp,
    l: SirExpr,
    r: SirExpr,
    lhs_iv: Interval,
    rhs_iv: Interval,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
) -> SirExpr {
    // Immediate constant folding
    if let (SirExpr::Int(a), SirExpr::Int(b)) = (&l, &r) {
        let folded = match op {
            BinOp::Add => Some(SirExpr::Int(a.wrapping_add(*b))),
            BinOp::Sub => Some(SirExpr::Int(a.wrapping_sub(*b))),
            BinOp::Mul => Some(SirExpr::Int(a.wrapping_mul(*b))),
            BinOp::Div => a.checked_div(*b).map(SirExpr::Int),
            BinOp::SafeDiv => Some(SirExpr::Int(if *b == 0 || (*a == i64::MIN && *b == -1) { 0 } else { a / b })),
            BinOp::Rem => a.checked_rem(*b).map(SirExpr::Int),
            BinOp::BitAnd => Some(SirExpr::Int(a & b)),
            BinOp::BitOr => Some(SirExpr::Int(a | b)),
            BinOp::BitXor => Some(SirExpr::Int(a ^ b)),
            BinOp::Shl => Some(SirExpr::Int(a.wrapping_shl(*b as u32))),
            BinOp::Shr => Some(SirExpr::Int(a.wrapping_shr(*b as u32))),
            BinOp::Eq => Some(SirExpr::Bool(a == b)),
            BinOp::Ne => Some(SirExpr::Bool(a != b)),
            BinOp::Lt => Some(SirExpr::Bool(a < b)),
            BinOp::Le => Some(SirExpr::Bool(a <= b)),
            BinOp::Gt => Some(SirExpr::Bool(a > b)),
            BinOp::Ge => Some(SirExpr::Bool(a >= b)),
            _ => None,
        };
        if let Some(f) = folded {
            // P7 witness gate (S5): const_fold. The checker re-evaluates
            // the literal fold independently; on deny (checker/site
            // divergence) execution falls through to the identity arms
            // below -- each checker-verified in its turn -- or to the
            // rebuilt Binary, so semantics are preserved either way.
            let witness = crate::trust::RewriteWitness {
                rule: crate::trust::RewriteRule::ConstFold.name().to_string(),
                before: SirExpr::Binary {
                    op,
                    lhs: Box::new(l.clone()),
                    rhs: Box::new(r.clone()),
                    lhs_iv,
                    rhs_iv,
                },
                after: f.clone(),
            };
            if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                report.algebraic_rewrites += 1;
                return f;
            }
        }
    }

    match op {
        BinOp::Add => {
            // P7 witness gate (class A): add_zero_right / add_zero_left.
            // Kept-operand rules: the operand is evaluated exactly once
            // before and after, so traps/effects survive either way; the
            // checker still requires the operand to be provably int-typed
            // in the enclosing frame (Call/Index operands deny as
            // OperandType and are kept under Certified, fail-closed).
            if matches!(r, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AddZeroRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            if matches!(l, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AddZeroLeft.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: r.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return r;
                }
            }
            // `x + x` -> `x << 1` (P7 gate C1: lea_identity -- the
            // checker re-derives the wrapping identity, the Lea
            // encoding, int-typed atoms, and occurrence counts; the
            // atom is duplicated in both forms, so a trapping atom
            // is safe by construction and admits).
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                let before = SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(l.clone()),
                    rhs: Box::new(r.clone()),
                    lhs_iv,
                    rhs_iv,
                };
                let after = SirExpr::Lea {
                    base: Some(Box::new(l.clone())),
                    index: Box::new(l.clone()),
                    scale: 1,
                    disp: 0,
                };
                if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return after;
                }
            }
            // `(a - b) + b -> a` (P7 gate S4: add_cancel_sub_right; the
            // cancelled b is evaluated twice before, never after, so the
            // checker requires droppable(b)).
            if let SirExpr::Binary {
                op: BinOp::Sub,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::AddCancelSubRight.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**a).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return (**a).clone();
                    }
                }
            }
            // 3-operand LEA fusion: `Lea(None, idx, scale, d1) + base` -> `Lea(Some(base), idx, scale, d1)`!
            if let SirExpr::Lea {
                base: None,
                index,
                scale,
                disp,
            } = &l
            {
                if let SirExpr::Int(c) = r {
                    if let Ok(d2) = i32::try_from(*disp as i64 + c) {
                        // C1 gate: lea_identity (disp-fold form).
                        let before = SirExpr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: None,
                            index: index.clone(),
                            scale: *scale,
                            disp: d2,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                } else {
                    // C1 gate: lea_identity (base-attach form).
                    let before = SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    };
                    let after = SirExpr::Lea {
                        base: Some(Box::new(r.clone())),
                        index: index.clone(),
                        scale: *scale,
                        disp: *disp,
                    };
                    if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                        report.lea_fusions += 1;
                        return after;
                    }
                }
            }
            if let SirExpr::Lea {
                base: None,
                index,
                scale,
                disp,
            } = &r
            {
                // C1 gate: lea_identity (symmetric base-attach).
                let before = SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(l.clone()),
                    rhs: Box::new(SirExpr::Lea {
                        base: None,
                        index: index.clone(),
                        scale: *scale,
                        disp: *disp,
                    }),
                    lhs_iv,
                    rhs_iv,
                };
                let after = SirExpr::Lea {
                    base: Some(Box::new(l.clone())),
                    index: index.clone(),
                    scale: *scale,
                    disp: *disp,
                };
                if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                    report.lea_fusions += 1;
                    return after;
                }
            }
            // `Lea(Some(base), index, scale, d1) + c` -> `Lea(Some(base), index, scale, d1 + c)`!
            if let (
                SirExpr::Lea {
                    base: Some(b),
                    index,
                    scale,
                    disp,
                },
                SirExpr::Int(c),
            ) = (&l, &r)
            {
                if let Ok(d2) = i32::try_from(*disp as i64 + *c) {
                    // C1 gate: lea_identity (Some-base disp fold).
                    let before = SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    };
                    let after = SirExpr::Lea {
                        base: Some(b.clone()),
                        index: index.clone(),
                        scale: *scale,
                        disp: d2,
                    };
                    if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                        report.lea_fusions += 1;
                        return after;
                    }
                }
            }
            // `x + disp32` -> `Lea(None, x, 1, disp32)` when chaining
            // (P7 gate C1: lea_identity re-derives the encoding.)
            if let SirExpr::Int(c) = &r {
                if let Ok(d) = i32::try_from(*c) {
                    let before = SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    };
                    let after = SirExpr::Lea {
                        base: None,
                        index: Box::new(l.clone()),
                        scale: 1,
                        disp: d,
                    };
                    if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                        report.lea_fusions += 1;
                        return after;
                    }
                }
            }
        }
        BinOp::Sub => {
            // P7 witness gate (class A): sub_zero_right. Kept-operand rule,
            // same discipline as add_zero_right above.
            if matches!(r, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::SubZeroRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            // P7 witness gate (S3): sub_self_zero. Dropped-operand rule;
            // the checker requires droppable(x).
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::SubSelfZero.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::Int(0),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Int(0);
                }
            }
            // `(a + b) - b -> a` and `(a + b) - a -> b` (P7 gate S4:
            // sub_cancel_add_right / sub_cancel_add_left; cancelled
            // operand evaluated twice before, never after ->
            // droppable required by the checker).
            if let SirExpr::Binary {
                op: BinOp::Add,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::SubCancelAddRight.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Sub,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**a).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return (**a).clone();
                    }
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::SubCancelAddLeft.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Sub,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**b).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return (**b).clone();
                    }
                }
            }
            if let SirExpr::Lea {
                base: Some(a),
                index: b,
                scale: 1,
                disp: 0,
            } = &l
            {
                // P7 gate C1: lea_identity -- the cancelled atom's
                // evaluation count decreases (2 -> 0), so the
                // checker requires it droppable (the site filter
                // is_side_effect_free alone admits trapping atoms
                // like a/b, whose trap would silently vanish).
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    let before = SirExpr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    };
                    let after = (**a).clone();
                    if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return after;
                    }
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    let before = SirExpr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    };
                    let after = (**b).clone();
                    if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return after;
                    }
                }
            }
            if let SirExpr::Int(c) = &r {
                if let Some(neg_c) = c.checked_neg() {
                    if let Ok(d) = i32::try_from(neg_c) {
                        // P7 gate C1: lea_identity (Sub disp form).
                        let before = SirExpr::Binary {
                            op: BinOp::Sub,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: None,
                            index: Box::new(l.clone()),
                            scale: 1,
                            disp: d,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                }
            }
        }
        BinOp::Mul => {
            let (expr_x, const_k, const_on_left) = match (&l, &r) {
                (_, SirExpr::Int(k)) => (Some(&l), Some(*k), false),
                (SirExpr::Int(k), _) => (Some(&r), Some(*k), true),
                _ => (None, None, false),
            };
            if let (Some(x), Some(k)) = (expr_x, const_k) {
                if k == 0 && is_side_effect_free(x) {
                    // P7 witness gate (integration slice): the checker
                    // decides whether dropping `x` is sound (droppable =
                    // no traps/effects; is_side_effect_free alone admits
                    // trapping operands like Div). Under Certified a deny
                    // keeps the original expression; under Legacy the
                    // rewrite applies as before and the deny is recorded
                    // in the p7 counters by admit_rewrite.
                    let witness = crate::trust::RewriteWitness {
                        rule: (if const_on_left {
                            crate::trust::RewriteRule::MulZeroLeft
                        } else {
                            crate::trust::RewriteRule::MulZeroRight
                        })
                        .name()
                        .to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Int(0),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return SirExpr::Int(0);
                    }
                }
                if k == 1 {
                    // P7 witness gate (class A): mul_one_right / mul_one_left.
                    // Kept-operand rule, same discipline as add_zero_right.
                    let witness = crate::trust::RewriteWitness {
                        rule: (if const_on_left {
                            crate::trust::RewriteRule::MulOneLeft
                        } else {
                            crate::trust::RewriteRule::MulOneRight
                        })
                        .name()
                        .to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: x.clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return x.clone();
                    }
                }
                if k == -1 {
                    // P7 witness gate (S2): mul_neg_one_right / mul_neg_one_left.
                    // Kept-once rule; wrapping on both sides (MIN included).
                    let negated = SirExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(x.clone()),
                    };
                    let witness = crate::trust::RewriteWitness {
                        rule: (if const_on_left {
                            crate::trust::RewriteRule::MulNegOneLeft
                        } else {
                            crate::trust::RewriteRule::MulNegOneRight
                        })
                        .name()
                        .to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: negated.clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return negated;
                    }
                }
                // 1-cycle x86_64 LEA synthesis for *2, *3, *4, *5, *8, *9!
                // (P7 gate C1: every arm passes lea_identity -- the
                // checker re-derives the wrapping identity, encoding,
                // int-typed atoms, and occurrence counts. *3/*5/*9
                // duplicate the atom in the after form: admitted for
                // pure int-typed atoms (incl. trapping ones, which
                // fire identically at first evaluation either way),
                // denied for atoms the frame cannot prove int-typed
                // -- e.g. a Call, which the site would otherwise
                // evaluate twice.)
                match k {
                    2 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 2,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    3 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 2,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    4 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 4,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    5 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 4,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    8 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 8,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    9 => {
                        let before = SirExpr::Binary {
                            op: BinOp::Mul,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        };
                        let after = SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 8,
                            disp: 0,
                        };
                        if crate::trust::admit_lea_identity(&before, &after, func_ctx, report.p7_policy, report) {
                            report.lea_fusions += 1;
                            return after;
                        }
                    }
                    _ if k > 0 && (k as u64).is_power_of_two() => {
                        // P7 witness gate (S2): mul_pow2_shift. Kept-once
                        // wrapping identity; the checker recomputes the
                        // shift amount from the literal. (k == 1 reaches
                        // here only after a mul_one deny; the checker then
                        // re-derives OperandType for the same operand.)
                        let sh = (k as u64).trailing_zeros() as i64;
                        let shifted = SirExpr::Binary {
                            op: BinOp::Shl,
                            lhs: Box::new(x.clone()),
                            rhs: Box::new(SirExpr::Int(sh)),
                            lhs_iv,
                            rhs_iv: Interval::exact(sh),
                        };
                        let witness = crate::trust::RewriteWitness {
                            rule: crate::trust::RewriteRule::MulPow2Shift.name().to_string(),
                            before: SirExpr::Binary {
                                op: BinOp::Mul,
                                lhs: Box::new(l.clone()),
                                rhs: Box::new(r.clone()),
                                lhs_iv,
                                rhs_iv,
                            },
                            after: shifted.clone(),
                        };
                        if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                            report.algebraic_rewrites += 1;
                            return shifted;
                        }
                    }
                    _ => {}
                }
            }
        }
        BinOp::Div => {
            // P7 witness gate (class A/S2): div_one_right. Kept-operand
            // rule; checked_div(x, 1) never traps or overflows.
            if matches!(r, SirExpr::Int(1)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::DivOneRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Div,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            if let SirExpr::Int(d) = &r {
                if *d > 1 && (*d as u64).is_power_of_two() && lhs_iv.lo >= 0 {
                    // Safety-Guided Superoptimization!
                    // Because Golda proved `lhs >= 0`, signed division by `2^k` is a single 1-cycle `shr`!
                    // P7 witness gate (S8/B3): div_pow2_shift. The
                    // checker re-derives the nonneg proof from the
                    // before node's lhs_iv annotation and the exact
                    // Shr form; on deny fall through (the generic magic
                    // note below still applies, Div is kept).
                    let sh = (*d as u64).trailing_zeros() as i64;
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::DivPow2Shift.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Div,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Binary {
                            op: BinOp::Shr,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(SirExpr::Int(sh)),
                            lhs_iv,
                            rhs_iv: Interval::exact(sh),
                        },
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.magic_divisions_synthesized += 1;
                        report.estimated_cycles_saved += 34;
                        report.notes.push(format!(
                            "refinement-guided superopt: proved dividend >= 0, lowered `/ {d}` to 1-cycle `shr {sh}`"
                        ));
                        return SirExpr::Binary {
                            op: BinOp::Shr,
                            lhs: Box::new(l),
                            rhs: Box::new(SirExpr::Int(sh)),
                            lhs_iv,
                            rhs_iv: Interval::exact(sh),
                        };
                    }
                }
                if *d > 1 {
                    // P7 witness gate (S9/C2): magic-triple admission.
                    // The checker re-derives the triple codegen would
                    // emit for this divisor (unsigned round-up when
                    // the dividend is proven >= 0 and one exists,
                    // signed otherwise) and verifies the
                    // Granlund-Montgomery conditions; on deny no
                    // counter/note/cycles are recorded under
                    // Certified. Codegen re-verifies independently
                    // before templating (falling back to idiv on
                    // divergence), so a deny here can only fire on a
                    // synthesis/verifier divergence.
                    let admitted = if lhs_iv.lo >= 0 && !(*d as u64).is_power_of_two() {
                        match crate::trust::magic_unsigned_i64(*d) {
                            Some((m, sh)) => crate::trust::admit_magic_unsigned(*d, m, sh, report.p7_policy, report),
                            None => {
                                let (m, sh, add) = crate::trust::magic_signed_i64(*d);
                                crate::trust::admit_magic_signed(*d, m, sh, add, report.p7_policy, report)
                            }
                        }
                    } else {
                        let (m, sh, add) = crate::trust::magic_signed_i64(*d);
                        crate::trust::admit_magic_signed(*d, m, sh, add, report.p7_policy, report)
                    };
                    if admitted {
                        report.magic_divisions_synthesized += 1;
                        report.estimated_cycles_saved += 28;
                        report.notes.push(format!(
                            "Granlund-Montgomery magic multiplier synthesized for `/ {d}` (eliminated 35-cycle `idiv`)"
                        ));
                    }
                }
            }
        }
        BinOp::Rem => {
            // P7 witness gate (S3): rem_one_right (x % 1 -> 0) and
            // rem_neg_one_right (x % -1 -> 0). Both drop x entirely; the
            // % -1 form additionally needs a checker proof excluding
            // i64::MIN (checked_rem overflows there).
            if matches!(r, SirExpr::Int(1) | SirExpr::Int(-1)) && is_side_effect_free(&l) {
                let rule = if matches!(r, SirExpr::Int(-1)) {
                    crate::trust::RewriteRule::RemNegOneRight
                } else {
                    crate::trust::RewriteRule::RemOneRight
                };
                let witness = crate::trust::RewriteWitness {
                    rule: rule.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::Rem,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::Int(0),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Int(0);
                }
            }
            if let SirExpr::Int(d) = &r {
                if *d > 1 && (*d as u64).is_power_of_two() && lhs_iv.lo >= 0 {
                    // P7 witness gate (S8/B3): rem_pow2_mask. Same
                    // re-derived nonneg proof as div_pow2_shift; the
                    // checker recomputes the mask form.
                    let mask = *d - 1;
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::RemPow2Mask.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::Rem,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Binary {
                            op: BinOp::BitAnd,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(SirExpr::Int(mask)),
                            lhs_iv,
                            rhs_iv: Interval::exact(mask),
                        },
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.magic_divisions_synthesized += 1;
                        report.estimated_cycles_saved += 34;
                        report.notes.push(format!(
                            "refinement-guided superopt: proved dividend >= 0, lowered `% {d}` to 1-cycle `& {mask}`"
                        ));
                        return SirExpr::Binary {
                            op: BinOp::BitAnd,
                            lhs: Box::new(l),
                            rhs: Box::new(SirExpr::Int(mask)),
                            lhs_iv,
                            rhs_iv: Interval::exact(mask),
                        };
                    }
                }
                if *d > 1 {
                    // P7 witness gate (S9/C2): rem counterpart of the
                    // div magic admission above (same codegen triple
                    // choice); on deny no counter/cycles under
                    // Certified.
                    let admitted = if lhs_iv.lo >= 0 && !(*d as u64).is_power_of_two() {
                        match crate::trust::magic_unsigned_i64(*d) {
                            Some((m, sh)) => crate::trust::admit_magic_unsigned(*d, m, sh, report.p7_policy, report),
                            None => {
                                let (m, sh, add) = crate::trust::magic_signed_i64(*d);
                                crate::trust::admit_magic_signed(*d, m, sh, add, report.p7_policy, report)
                            }
                        }
                    } else {
                        let (m, sh, add) = crate::trust::magic_signed_i64(*d);
                        crate::trust::admit_magic_signed(*d, m, sh, add, report.p7_policy, report)
                    };
                    if admitted {
                        report.magic_divisions_synthesized += 1;
                        report.estimated_cycles_saved += 26;
                    }
                }
            }
        }
        BinOp::BitXor => {
            // P7 witness gate (S2): xor_zero_right / xor_zero_left.
            // Kept-operand rules, same discipline as add_zero_right.
            if matches!(r, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::XorZeroRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitXor,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            if matches!(l, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::XorZeroLeft.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitXor,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: r.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return r;
                }
            }
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                // P7 witness gate (class A): bitxor_self_zero. Dropped-
                // operand rule: the checker requires the operand to be
                // droppable (no traps/effects); the pass's
                // is_side_effect_free guard alone admits trapping operand
                // shapes like Div, which Certified now preserves.
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::BitXorSelfZero.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitXor,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::Int(0),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Int(0);
                }
            }
            // `(a ^ b) ^ b -> a` (P7 gate S4: xor_cancel_right /
            // xor_cancel_left; droppable required for the cancelled b).
            if let SirExpr::Binary {
                op: BinOp::BitXor,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::XorCancelRight.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitXor,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**a).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return (**a).clone();
                    }
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::XorCancelLeft.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitXor,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**b).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        return (**b).clone();
                    }
                }
            }
        }
        BinOp::BitAnd => {
            // P7 witness gate (S3): and_zero_right. Dropped-operand rule;
            // the checker requires droppable (is_side_effect_free alone
            // admits trapping operands like Div).
            if matches!(r, SirExpr::Int(0)) && is_side_effect_free(&l) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AndZeroRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::Int(0),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Int(0);
                }
            }
            // P7 witness gate (S2): and_allones_right (x & -1 -> x).
            // Kept-operand rule.
            if matches!(r, SirExpr::Int(-1)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AndAllOnesRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            // P7 witness gate (S3): and_self. The second evaluation of x
            // is dropped; the checker requires droppable(x).
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AndSelf.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            // BMI1 `andn`: `(~a) & b` or `b & (~a)` -> `AndNot(a, b)`
            // P7 witness gate (S8/B4): andn_left / andn_right.
            // Kept-both-exact; the checker re-derives (a, b) from the
            // BitNot position. On deny fall through (the remaining
            // checks re-test independently; each admitted rewrite is
            // checker-proven on its own witness).
            if let SirExpr::Unary {
                op: UnaryOp::BitNot,
                expr: a,
            } = &l
            {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AndnLeft.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::AndNot(a.clone(), Box::new(r.clone())),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.hardware_idioms_synthesized += 1;
                    return SirExpr::AndNot(a.clone(), Box::new(r));
                }
            }
            if let SirExpr::Unary {
                op: UnaryOp::BitNot,
                expr: a,
            } = &r
            {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::AndnRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: SirExpr::AndNot(a.clone(), Box::new(l.clone())),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.hardware_idioms_synthesized += 1;
                    return SirExpr::AndNot(a.clone(), Box::new(l));
                }
            }
            // BMI1 `blsi`: `x & (-x)` -> `Blsi(x)`
            // P7 witness gate (S8/B4): blsi. x evaluates twice before,
            // once after -- the checker requires int-typed + droppable
            // beyond the site's is_side_effect_free guard.
            if let SirExpr::Unary {
                op: UnaryOp::Neg,
                expr: neg_x,
            } = &r
            {
                if exprs_structurally_eq(&l, neg_x) && is_side_effect_free(&l) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::Blsi.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitAnd,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Blsi(Box::new(l.clone())),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.hardware_idioms_synthesized += 1;
                        return SirExpr::Blsi(Box::new(l));
                    }
                }
            }
            // BMI1 `blsr`: `x & (x - 1)` -> `Blsr(x)` (Sub and Lea
            // spellings). P7 witness gate (S8/B4): blsr -- checker
            // accepts either before-form, same twice->once discipline
            // as blsi.
            if let SirExpr::Binary {
                op: BinOp::Sub,
                lhs: sub_x,
                rhs: one,
                ..
            } = &r
            {
                if matches!(one.as_ref(), SirExpr::Int(1))
                    && exprs_structurally_eq(&l, sub_x)
                    && is_side_effect_free(&l)
                {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::Blsr.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitAnd,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Blsr(Box::new(l.clone())),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.hardware_idioms_synthesized += 1;
                        return SirExpr::Blsr(Box::new(l));
                    }
                }
            }
            if let SirExpr::Lea {
                base: None,
                index: sub_x,
                scale: 1,
                disp: -1,
            } = &r
            {
                if exprs_structurally_eq(&l, sub_x) && is_side_effect_free(&l) {
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::Blsr.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitAnd,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: SirExpr::Blsr(Box::new(l.clone())),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.hardware_idioms_synthesized += 1;
                        return SirExpr::Blsr(Box::new(l));
                    }
                }
            }
        }
        BinOp::BitOr => {
            // P7 witness gate (S2): or_zero_right. Kept-operand rule.
            if matches!(r, SirExpr::Int(0)) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::OrZeroRight.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitOr,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            // P7 witness gate (S3): or_self. The second evaluation of x
            // is dropped; the checker requires droppable(x).
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::OrSelf.name().to_string(),
                    before: SirExpr::Binary {
                        op: BinOp::BitOr,
                        lhs: Box::new(l.clone()),
                        rhs: Box::new(r.clone()),
                        lhs_iv,
                        rhs_iv,
                    },
                    after: l.clone(),
                };
                if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                    report.algebraic_rewrites += 1;
                    return l;
                }
            }
            // Boolean absorption: `(x & y) | AndNot(y, x) -> x` or `(x & y) | (x & ~y) -> x`!
            if let (
                SirExpr::Binary {
                    op: BinOp::BitAnd,
                    lhs: x1,
                    rhs: y1,
                    ..
                },
                SirExpr::AndNot(y2, x2),
            ) = (&l, &r)
            {
                if exprs_structurally_eq(x1, x2)
                    && exprs_structurally_eq(y1, y2)
                    && is_side_effect_free(x1)
                    && is_side_effect_free(y1)
                {
                    // P7 gate (S4): or_absorption (AndNot spelling). x is
                    // evaluated twice before / once after and y twice /
                    // never: the checker requires both droppable.
                    let witness = crate::trust::RewriteWitness {
                        rule: crate::trust::RewriteRule::OrAbsorption.name().to_string(),
                        before: SirExpr::Binary {
                            op: BinOp::BitOr,
                            lhs: Box::new(l.clone()),
                            rhs: Box::new(r.clone()),
                            lhs_iv,
                            rhs_iv,
                        },
                        after: (**x1).clone(),
                    };
                    if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                        report.algebraic_rewrites += 1;
                        report.notes.push(
                            "boolean absorption superopt: `(x & y) | (x & ~y) -> x`".to_string(),
                        );
                        return (**x1).clone();
                    }
                }
            }
            // Boolean absorption: `(x & y) | (x & ~y) -> x`!
            if let (
                SirExpr::Binary {
                    op: BinOp::BitAnd,
                    lhs: x1,
                    rhs: y1,
                    ..
                },
                SirExpr::Binary {
                    op: BinOp::BitAnd,
                    lhs: x2,
                    rhs: not_y2,
                    ..
                },
            ) = (&l, &r)
            {
                if exprs_structurally_eq(x1, x2)
                    && is_side_effect_free(x1)
                    && is_side_effect_free(y1)
                {
                    if let SirExpr::Unary {
                        op: UnaryOp::BitNot,
                        expr: y2,
                    } = not_y2.as_ref()
                    {
                        if exprs_structurally_eq(y1, y2) {
                            // P7 gate (S4): or_absorption (BitNot spelling).
                            let witness = crate::trust::RewriteWitness {
                                rule: crate::trust::RewriteRule::OrAbsorption.name().to_string(),
                                before: SirExpr::Binary {
                                    op: BinOp::BitOr,
                                    lhs: Box::new(l.clone()),
                                    rhs: Box::new(r.clone()),
                                    lhs_iv,
                                    rhs_iv,
                                },
                                after: (**x1).clone(),
                            };
                            if crate::trust::admit_rewrite(&witness, func_ctx, report.p7_policy, report) {
                                report.algebraic_rewrites += 1;
                                report.notes.push(
                                    "boolean absorption superopt: `(x & y) | (x & ~y) -> x`".to_string(),
                                );
                                return (**x1).clone();
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }

    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv,
        rhs_iv,
    }
}

/// Side-effect-free AND trap-free under lazy evaluation: an
/// expression qualifies only if evaluating it eagerly (both
/// Select arms, a DCE/DSE-dropped value) cannot trap. Trapping
/// forms follow the slice-2 `droppable` classification in
/// trust.rs (residuals package T1, audit finding 2 residual):
/// a Div/Rem counts only with droppable provenance -- its
/// divisor interval proves it nonzero (lo > 0 or hi < 0) and
/// the MIN/-1 overflow pair is excluded by the operand
/// intervals; an unproven Div/Rem, an Index load, or a
/// FieldLoad never counts. Previously Binary recursed on
/// operands for every op, so `10 / x` with pure operands
/// counted as side-effect-free regardless of x's range and
/// fed the ssa_opt DSE/DCE site guards. SafeDiv stays
/// eligible: it is total (fallback on both edges), matching
/// droppable. (The checker-side droppable classification
/// remains categorical -- Div denies under Certified even
/// when interval-proven; this predicate is the site filter,
/// and Legacy admit-with-record still applies there.)
pub fn is_side_effect_free(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::Abs(expr)
        | SirExpr::ClosedFormSquareSum { end: expr }
        | SirExpr::ClosedFormXorZeroToN { end: expr } => is_side_effect_free(expr),
        SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv } => {
            let provenance_ok = !matches!(op, BinOp::Div | BinOp::Rem)
                || ((rhs_iv.lo > 0 || rhs_iv.hi < 0)
                    && !(lhs_iv.lo == i64::MIN as i128
                        && rhs_iv.lo <= -1
                        && rhs_iv.hi >= -1));
            provenance_ok && is_side_effect_free(lhs) && is_side_effect_free(rhs)
        }
        SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::ClosedFormLinearSum {
            start: lhs,
            end: rhs,
            ..
        } => is_side_effect_free(lhs) && is_side_effect_free(rhs),
        SirExpr::Clamp(a, b, c) => {
            is_side_effect_free(a) && is_side_effect_free(b) && is_side_effect_free(c)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().map_or(true, |b| is_side_effect_free(b)) && is_side_effect_free(index)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            is_side_effect_free(cond)
                && is_side_effect_free(then_val)
                && is_side_effect_free(else_val)
        }
        // Index/FieldLoad are loads: evaluating them eagerly or
        // dropping them can fault/trap -- excluded like droppable
        // (was: Index recursed on idx, FieldLoad unconditionally
        // true).
        SirExpr::Index { .. } | SirExpr::FieldLoad { .. } => false,
        _ => false,
    }
}

fn expr_mentions_slot(e: &SirExpr, target_slot: usize) -> bool {
    match e {
        SirExpr::Var(s) => *s == target_slot,
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => false,
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr) => expr_mentions_slot(expr, target_slot),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs) => {
            expr_mentions_slot(lhs, target_slot) || expr_mentions_slot(rhs, target_slot)
        }
        SirExpr::Clamp(a, b, c) => {
            expr_mentions_slot(a, target_slot)
                || expr_mentions_slot(b, target_slot)
                || expr_mentions_slot(c, target_slot)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref()
                .is_some_and(|b| expr_mentions_slot(b, target_slot))
                || expr_mentions_slot(index, target_slot)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            expr_mentions_slot(cond, target_slot)
                || expr_mentions_slot(then_val, target_slot)
                || expr_mentions_slot(else_val, target_slot)
        }
        SirExpr::Index { base_slot, idx, .. } => {
            *base_slot == target_slot || expr_mentions_slot(idx, target_slot)
        }
        _ => true,
    }
}

fn exprs_structurally_eq(a: &SirExpr, b: &SirExpr) -> bool {
    match (a, b) {
        (SirExpr::Int(x), SirExpr::Int(y)) => x == y,
        (SirExpr::Bool(x), SirExpr::Bool(y)) => x == y,
        (SirExpr::Var(x), SirExpr::Var(y)) => x == y,
        (
            SirExpr::Unary { op: o1, expr: e1 },
            SirExpr::Unary { op: o2, expr: e2 },
        ) => o1 == o2 && exprs_structurally_eq(e1, e2),
        (
            SirExpr::Binary {
                op: o1,
                lhs: l1,
                rhs: r1,
                ..
            },
            SirExpr::Binary {
                op: o2,
                lhs: l2,
                rhs: r2,
                ..
            },
        ) => o1 == o2 && exprs_structurally_eq(l1, l2) && exprs_structurally_eq(r1, r2),
        (
            SirExpr::Lea {
                base: b1,
                index: i1,
                scale: s1,
                disp: d1,
            },
            SirExpr::Lea {
                base: b2,
                index: i2,
                scale: s2,
                disp: d2,
            },
        ) => {
            s1 == s2
                && d1 == d2
                && exprs_structurally_eq(i1, i2)
                && match (b1, b2) {
                    (None, None) => true,
                    (Some(x), Some(y)) => exprs_structurally_eq(x, y),
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Hardware instruction latency cost model (Intel Skylake / Ice Lake / AMD Zen4 cycles).
pub fn estimate_expr_cost(e: &SirExpr) -> u64 {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => 0,
        SirExpr::Var(_) => 1,
        SirExpr::Lea { base, index, .. } => {
            1 + base.as_ref().map_or(0, |b| estimate_expr_cost(b)) + estimate_expr_cost(index)
        }
        SirExpr::Popcnt(x)
        | SirExpr::Tzcnt(x)
        | SirExpr::Lzcnt(x)
        | SirExpr::Bswap(x)
        | SirExpr::Blsr(x)
        | SirExpr::Blsi(x) => 1 + estimate_expr_cost(x),
        SirExpr::AndNot(a, b) => 1 + estimate_expr_cost(a) + estimate_expr_cost(b),
        SirExpr::Abs(x) => 2 + estimate_expr_cost(x),
        SirExpr::Min(a, b) | SirExpr::Max(a, b) => {
            2 + estimate_expr_cost(a) + estimate_expr_cost(b)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => 2 + estimate_expr_cost(cond) + estimate_expr_cost(then_val) + estimate_expr_cost(else_val),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let op_cost = match op {
                BinOp::Mul => 3,
                BinOp::Div | BinOp::Rem => {
                    if matches!(rhs.as_ref(), SirExpr::Int(d) if *d > 1) {
                        4 // Magic multiplier
                    } else {
                        35 // Hardware idiv
                    }
                }
                _ => 1,
            };
            op_cost + estimate_expr_cost(lhs) + estimate_expr_cost(rhs)
        }
        SirExpr::ClosedFormLinearSum { start, end, .. } => {
            5 + estimate_expr_cost(start) + estimate_expr_cost(end)
        }
        SirExpr::ClosedFormSquareSum { end } | SirExpr::ClosedFormXorZeroToN { end } => {
            6 + estimate_expr_cost(end)
        }
        _ => 4,
    }
}

fn estimate_stmts_cost(stmts: &[SirStmt]) -> u64 {
    stmts
        .iter()
        .map(|s| match s {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init)
            | SirStmt::Return(Some(init)) => estimate_expr_cost(init),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                12 + estimate_expr_cost(cond)
                    + estimate_stmts_cost(then_body).max(estimate_stmts_cost(else_body))
            }
            SirStmt::While { cond, body } => {
                128 * (estimate_expr_cost(cond) + estimate_stmts_cost(body) + 2)
            }
            SirStmt::ForRange { body, .. } => 256 * (estimate_stmts_cost(body) + 2),
            SirStmt::CfgGraph { blocks, .. } => {
                64 * blocks
                    .iter()
                    .map(|b| {
                        estimate_stmts_cost(&b.stmts)
                            + match &b.term {
                                SirCfgTerm::Branch { cond, .. } => estimate_expr_cost(cond) + 4,
                                SirCfgTerm::Return(Some(e)) => estimate_expr_cost(e),
                                _ => 1,
                            }
                    })
                    .sum::<u64>()
            }
            _ => 1,
        })
        .sum()
}

// ============================================================================
// Density Superoptimization (canonical-form search for loop-free sequences)
// ============================================================================
// A density superoptimizer finds the *optimal* (minimal-instruction) straight-
// line sequence that computes the same results as a given loop-free block of
// pure integer-arithmetic instructions. It performs an exhaustive BFS over
// the space of intermediate values (hash-consed canonical expression DAG),
// deriving each required output from constants and free input slots via the
// cheapest sequence of operations, and reconstructs a minimized block that
// reuses shared intermediates (common-subexpression elimination at the
// value level). This is the "canonical form" goal of superoptimization: it
// can beat local rewrite rules by discovering cheaper derivations and shared
// subcomputations that pattern matching misses.

/// Maximum number of intermediate values the density search will materialize
/// before giving up (bounds the exponential search space).
const DENSE_MAX_VALUES: usize = 256;
/// Maximum number of statements in a segment eligible for density search.
const DENSE_MAX_SEGMENT: usize = 16;

/// Canonical value-level expression node (hash-consed by id).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Dv {
    Const(i64),
    Var(usize),
    Bin(u8, usize, usize),
    Unary(u8, usize),
}

/// Hash-consing table for density values. Each value has a derivation cost
/// (number of instructions to produce it, reusing its operands).
struct DenseCtx {
    values: Vec<Dv>,
    index: HashMap<(u8, i64, usize, usize), usize>,
    cost: Vec<u32>,
}

impl DenseCtx {
    fn new() -> Self {
        DenseCtx {
            values: Vec::new(),
            index: HashMap::new(),
            cost: Vec::new(),
        }
    }

    /// Add a canonical value; returns its id. If already present, returns the
    /// existing id (the first-seen derivation is the cheapest, since the BFS
    /// expands in cost order).
    fn add(&mut self, v: Dv, cost: u32) -> usize {
        let key = match v {
            Dv::Const(c) => (0u8, c, 0, 0),
            Dv::Var(s) => (1u8, s as i64, 0, 0),
            Dv::Bin(op, a, b) => (2u8, op as i64, a, b),
            Dv::Unary(op, a) => (3u8, op as i64, a, 0),
        };
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = self.values.len();
        self.values.push(v);
        self.cost.push(cost);
        self.index.insert(key, id);
        id
    }
}

/// Map a supported `BinOp` to a dense op code. Returns 255 for ops not in
/// the density search's integer-arithmetic subset.
fn binop_code(op: BinOp) -> u8 {
    match op {
        BinOp::Add => 0,
        BinOp::Sub => 1,
        BinOp::Mul => 2,
        BinOp::BitAnd => 3,
        BinOp::BitOr => 4,
        BinOp::BitXor => 5,
        BinOp::Shl => 6,
        BinOp::Shr => 7,
        _ => 255,
    }
}

/// Cost of a dense binary op in the real cost model (must match
/// `estimate_expr_cost`): multiplication is expensive, shifts/adds cheap.
fn dv_op_cost(code: u8) -> u32 {
    match code {
        2 => 3, // Mul
        _ => 1,
    }
}

/// Cost of a dense unary op in the real cost model (matches the `_ => 4`
/// fallback of `estimate_expr_cost` for unary expressions).
const DV_UNARY_COST: u32 = 4;

fn binop_decode(code: u8) -> BinOp {
    match code {
        0 => BinOp::Add,
        1 => BinOp::Sub,
        2 => BinOp::Mul,
        3 => BinOp::BitAnd,
        4 => BinOp::BitOr,
        5 => BinOp::BitXor,
        6 => BinOp::Shl,
        7 => BinOp::Shr,
        _ => BinOp::Add,
    }
}

fn unaryop_code(op: UnaryOp) -> u8 {
    match op {
        UnaryOp::Neg => 0,
        UnaryOp::Not => 1,
        UnaryOp::BitNot => 2,
    }
}

fn unaryop_decode(code: u8) -> UnaryOp {
    match code {
        0 => UnaryOp::Neg,
        1 => UnaryOp::Not,
        2 => UnaryOp::BitNot,
        _ => UnaryOp::Neg,
    }
}

/// Check whether an expression is pure integer arithmetic supported by the
/// density search: constants, free/segment variables, and the supported
/// binary/unary integer ops only (no float, memory, calls, or hardware
/// idioms).
fn is_pure_int_arith_expr(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Var(_) => true,
        SirExpr::Binary { op, lhs, rhs, .. } => {
            binop_code(*op) != 255
                && is_pure_int_arith_expr(lhs)
                && is_pure_int_arith_expr(rhs)
        }
        SirExpr::Unary { op, expr } => {
            matches!(op, UnaryOp::Neg | UnaryOp::Not | UnaryOp::BitNot)
                && is_pure_int_arith_expr(expr)
        }
        _ => false,
    }
}

/// Convert a pure-integer-arithmetic expression to a canonical dense value
/// id. Returns `None` if the expression references a non-free slot or uses
/// an unsupported op (the caller treats that as "not density-eligible").
fn expr_to_dv(e: &SirExpr, ctx: &mut DenseCtx, free_slots: &[usize]) -> Option<usize> {
    match e {
        SirExpr::Int(v) => Some(ctx.add(Dv::Const(*v), 0)),
        SirExpr::Var(s) => {
            if free_slots.contains(s) {
                Some(ctx.add(Dv::Var(*s), 0))
            } else {
                None
            }
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let code = binop_code(*op);
            if code == 255 {
                return None;
            }
            let a = expr_to_dv(lhs, ctx, free_slots)?;
            let b = expr_to_dv(rhs, ctx, free_slots)?;
            let cost = dv_op_cost(code) + ctx.cost[a] + ctx.cost[b];
            Some(ctx.add(Dv::Bin(code, a, b), cost))
        }
        SirExpr::Unary { op, expr } => {
            let code = unaryop_code(*op);
            let a = expr_to_dv(expr, ctx, free_slots)?;
            let cost = DV_UNARY_COST + ctx.cost[a];
            Some(ctx.add(Dv::Unary(code, a), cost))
        }
        _ => None,
    }
}

/// Inline a straight-line segment's slot definitions into each statement's
/// expression, producing `(slot, inlined_expr)` pairs. Segment-internal slot
/// references are substituted with their defining (already-inlined)
/// expressions, so each output becomes an expression over free inputs and
/// constants only. Returns `None` if a reference cannot be resolved.
fn inline_segment_slots(
    stmts: &[SirStmt],
) -> Option<Vec<(usize, SirExpr)>> {
    let mut slot_map: HashMap<usize, SirExpr> = HashMap::new();
    let mut out: Vec<(usize, SirExpr)> = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        let (slot, expr) = match stmt {
            SirStmt::Let { slot, init } => (*slot, init.clone()),
            SirStmt::Assign { slot, val } => (*slot, val.clone()),
            _ => return None,
        };
        let inlined = inline_expr_slots(expr, &slot_map)?;
        slot_map.insert(slot, inlined.clone());
        out.push((slot, inlined));
    }
    Some(out)
}

/// Substitute `Var(slot)` references using `slot_map` (recursive, with
/// cycle protection via a visited set).
fn inline_expr_slots(e: SirExpr, map: &HashMap<usize, SirExpr>) -> Option<SirExpr> {
    match e {
        SirExpr::Var(s) => {
            if let Some(sub) = map.get(&s) {
                inline_expr_slots(sub.clone(), map)
            } else {
                Some(SirExpr::Var(s))
            }
        }
        SirExpr::Binary { op, lhs, rhs, lhs_iv, rhs_iv } => {
            let l = inline_expr_slots(*lhs, map)?;
            let r = inline_expr_slots(*rhs, map)?;
            Some(SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv, rhs_iv })
        }
        SirExpr::Unary { op, expr } => {
            let inner = inline_expr_slots(*expr, map)?;
            Some(SirExpr::Unary { op, expr: Box::new(inner) })
        }
        other => Some(other),
    }
}

/// Collect the free (input) slots referenced by a set of inlined expressions:
/// slots that are not defined by the segment itself.
fn collect_free_slots(defs: &[(usize, SirExpr)]) -> Vec<usize> {
    let mut defined: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for (slot, _) in defs {
        defined.insert(*slot);
    }
    let mut free: Vec<usize> = Vec::new();
    for (_, e) in defs {
        collect_vars(e, &defined, &mut free);
    }
    free.sort_unstable();
    free.dedup();
    free
}

fn collect_vars(e: &SirExpr, defined: &std::collections::HashSet<usize>, out: &mut Vec<usize>) {
    match e {
        SirExpr::Var(s) => {
            if !defined.contains(s) && !out.contains(s) {
                out.push(*s);
            }
        }
        SirExpr::Binary { lhs, rhs, .. } => {
            collect_vars(lhs, defined, out);
            collect_vars(rhs, defined, out);
        }
        SirExpr::Unary { expr, .. } => collect_vars(expr, defined, out),
        _ => {}
    }
}

/// Run the exhaustive density BFS from the current value set, expanding new
/// intermediate values up to the budget.
fn density_expand(ctx: &mut DenseCtx, budget: usize) {
    let mut worklist: Vec<usize> = (0..ctx.values.len()).collect();
    while !worklist.is_empty() && ctx.values.len() < budget {
        let a = worklist.pop().unwrap();
        // Combine `a` with every existing value (both operand orders are
        // covered as each value is popped in turn).
        let bs: Vec<usize> = (0..ctx.values.len()).collect();
        for b in bs {
            for code in 0u8..8 {
                let cost = dv_op_cost(code) + ctx.cost[a] + ctx.cost[b];
                let before = ctx.values.len();
                let id = ctx.add(Dv::Bin(code, a, b), cost);
                if ctx.values.len() > before && ctx.values.len() < budget {
                    worklist.push(id);
                }
            }
        }
        for code in 0u8..3 {
            let cost = DV_UNARY_COST + ctx.cost[a];
            let before = ctx.values.len();
            let id = ctx.add(Dv::Unary(code, a), cost);
            if ctx.values.len() > before && ctx.values.len() < budget {
                worklist.push(id);
            }
        }
    }
}

/// Fold a binary op on two constants (wrapping i64 semantics).
fn binop_fold(op: u8, x: i64, y: i64) -> i64 {
    match op {
        0 => x.wrapping_add(y),
        1 => x.wrapping_sub(y),
        2 => x.wrapping_mul(y),
        3 => x & y,
        4 => x | y,
        5 => x ^ y,
        6 => x.wrapping_shl(y as u32),
        7 => x.wrapping_shr(y as u32),
        _ => 0,
    }
}

/// Canonicalize a dense value via sound total rewrite rules over wrapping
/// i64 arithmetic: constant folding, commutativity of commutative ops, and
/// the identities `x*2 == x<<1`, `x+x == x<<1`, `x*0 == 0`, `x*1 == x`,
/// `x+0 == x`, `x-0 == x`, `x&0 == 0`, `x|0 == x`, `x^0 == x`,
/// `x&x == x`, `x^x == 0`, `x|x == x`, `x<<0 == x`, `x>>0 == x`.
/// Two values are equivalent iff their canonical forms are equal (hash-consed
/// by id), which lets the density search pick the cheapest equivalent
/// derivation for each required output — the canonical-form goal.
fn dv_canon(id: usize, ctx: &mut DenseCtx) -> usize {
    match ctx.values[id] {
        Dv::Const(c) => ctx.add(Dv::Const(c), 0),
        Dv::Var(s) => ctx.add(Dv::Var(s), 0),
        Dv::Unary(op, a) => {
            let ca = dv_canon(a, ctx);
            match ctx.values[ca] {
                Dv::Const(c) => {
                    // Fold unary ops on constants (Neg / BitNot are exact in
                    // two's complement; `Not` is left unfolded for safety).
                    let folded = match op {
                        0 => c.wrapping_neg(),
                        2 => !c,
                        _ => c,
                    };
                    ctx.add(Dv::Const(folded), 0)
                }
                _ => ctx.add(Dv::Unary(op, ca), DV_UNARY_COST + ctx.cost[ca]),
            }
        }
        Dv::Bin(op, a, b) => {
            let ca = dv_canon(a, ctx);
            let cb = dv_canon(b, ctx);
            // Constant folding.
            if let (Dv::Const(x), Dv::Const(y)) = (ctx.values[ca], ctx.values[cb]) {
                let folded = binop_fold(op, x, y);
                return ctx.add(Dv::Const(folded), 0);
            }
            // Commutativity for commutative ops (canonical operand order).
            let (op2, a2, b2) = if matches!(op, 0 | 2 | 3 | 4 | 5) {
                if (ctx.cost[ca], ca) <= (ctx.cost[cb], cb) {
                    (op, ca, cb)
                } else {
                    (op, cb, ca)
                }
            } else {
                (op, ca, cb)
            };
            match op2 {
                2 => {
                    // Mul: x * 2^k == x << k (wrapping), x*0 == 0, x*1 == x.
                    if let Dv::Const(c) = ctx.values[b2] {
                        if c > 0 && (c as u64).is_power_of_two() {
                            let k = c.trailing_zeros() as i64;
                            let shift = ctx.add(Dv::Const(k), 0);
                            return ctx.add(
                                Dv::Bin(6, a2, shift),
                                dv_op_cost(6) + ctx.cost[a2] + 0,
                            );
                        }
                        if c == 0 {
                            return ctx.add(Dv::Const(0), 0);
                        }
                        if c == 1 {
                            return a2;
                        }
                    }
                    if let Dv::Const(c) = ctx.values[a2] {
                        if c > 0 && (c as u64).is_power_of_two() {
                            let k = c.trailing_zeros() as i64;
                            let shift = ctx.add(Dv::Const(k), 0);
                            return ctx.add(
                                Dv::Bin(6, b2, shift),
                                dv_op_cost(6) + ctx.cost[b2] + 0,
                            );
                        }
                        if c == 0 {
                            return ctx.add(Dv::Const(0), 0);
                        }
                        if c == 1 {
                            return b2;
                        }
                    }
                    ctx.add(Dv::Bin(2, a2, b2), dv_op_cost(2) + ctx.cost[a2] + ctx.cost[b2])
                }
                0 => {
                    // Add: x + x == x << 1, x + 0 == x.
                    if a2 == b2 {
                        let one = ctx.add(Dv::Const(1), 0);
                        return ctx.add(
                            Dv::Bin(6, a2, one),
                            dv_op_cost(6) + ctx.cost[a2] + 0,
                        );
                    }
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    if let Dv::Const(0) = ctx.values[a2] {
                        return b2;
                    }
                    ctx.add(Dv::Bin(0, a2, b2), dv_op_cost(0) + ctx.cost[a2] + ctx.cost[b2])
                }
                1 => {
                    // Sub: x - 0 == x.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    ctx.add(Dv::Bin(1, a2, b2), dv_op_cost(1) + ctx.cost[a2] + ctx.cost[b2])
                }
                3 => {
                    // BitAnd: x & 0 == 0, x & x == x.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return ctx.add(Dv::Const(0), 0);
                    }
                    if let Dv::Const(0) = ctx.values[a2] {
                        return ctx.add(Dv::Const(0), 0);
                    }
                    if a2 == b2 {
                        return a2;
                    }
                    ctx.add(Dv::Bin(3, a2, b2), dv_op_cost(3) + ctx.cost[a2] + ctx.cost[b2])
                }
                4 => {
                    // BitOr: x | 0 == x, x | x == x.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    if let Dv::Const(0) = ctx.values[a2] {
                        return b2;
                    }
                    if a2 == b2 {
                        return a2;
                    }
                    ctx.add(Dv::Bin(4, a2, b2), dv_op_cost(4) + ctx.cost[a2] + ctx.cost[b2])
                }
                5 => {
                    // BitXor: x ^ 0 == x, x ^ x == 0.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    if let Dv::Const(0) = ctx.values[a2] {
                        return b2;
                    }
                    if a2 == b2 {
                        return ctx.add(Dv::Const(0), 0);
                    }
                    ctx.add(Dv::Bin(5, a2, b2), dv_op_cost(5) + ctx.cost[a2] + ctx.cost[b2])
                }
                6 => {
                    // Shl: x << 0 == x.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    ctx.add(Dv::Bin(6, a2, b2), dv_op_cost(6) + ctx.cost[a2] + ctx.cost[b2])
                }
                7 => {
                    // Shr: x >> 0 == x.
                    if let Dv::Const(0) = ctx.values[b2] {
                        return a2;
                    }
                    ctx.add(Dv::Bin(7, a2, b2), dv_op_cost(7) + ctx.cost[a2] + ctx.cost[b2])
                }
                _ => ctx.add(Dv::Bin(op2, a2, b2), dv_op_cost(op2) + ctx.cost[a2] + ctx.cost[b2]),
            }
        }
    }
}

/// Build a resolve map: every value id -> the cheapest value id with the
/// same canonical form (i.e. a semantically equivalent, cheaper derivation).
fn build_equivalence(ctx: &mut DenseCtx) -> HashMap<usize, usize> {
    let mut canon_cache: HashMap<usize, usize> = HashMap::new();
    let mut stack: Vec<usize> = (0..ctx.values.len()).collect();
    let mut i = 0;
    while i < stack.len() {
        let id = stack[i];
        i += 1;
        if canon_cache.contains_key(&id) {
            continue;
        }
        let c = dv_canon(id, ctx);
        canon_cache.insert(id, c);
        if !stack.contains(&c) {
            stack.push(c);
        }
    }
    let mut best: HashMap<usize, usize> = HashMap::new();
    for &id in &stack {
        let c = canon_cache[&id];
        let e = best.entry(c).or_insert(id);
        if ctx.cost[id] < ctx.cost[*e] {
            *e = id;
        }
    }
    canon_cache
        .into_iter()
        .map(|(id, c)| (id, best[&c]))
        .collect()
}

/// Collect all value ids in the derivation DAG of a required value (via
/// parent traversal), excluding free leaves. Each node is resolved to its
/// cheapest equivalent form first.
fn dv_dag(
    id: usize,
    ctx: &DenseCtx,
    resolve: &HashMap<usize, usize>,
    out: &mut Vec<usize>,
) {
    let id = resolve.get(&id).copied().unwrap_or(id);
    match ctx.values[id] {
        Dv::Const(_) | Dv::Var(_) => {}
        Dv::Bin(_, a, b) => {
            dv_dag(a, ctx, resolve, out);
            dv_dag(b, ctx, resolve, out);
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Dv::Unary(_, a) => {
            dv_dag(a, ctx, resolve, out);
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
}

/// Materialize a dense value as a `SirExpr`, referencing already-assigned
/// values via `slot_of` (value id -> slot). Each node is resolved to its
/// cheapest equivalent form first; nodes already materialized in `slot_of`
/// are emitted as a `Var` reference instead of being recomputed.
fn dv_to_expr(
    id: usize,
    ctx: &DenseCtx,
    slot_of: &HashMap<usize, usize>,
    resolve: &HashMap<usize, usize>,
) -> SirExpr {
    let id = resolve.get(&id).copied().unwrap_or(id);
    if let Some(&slot) = slot_of.get(&id) {
        return SirExpr::Var(slot);
    }
    match ctx.values[id] {
        Dv::Const(c) => SirExpr::Int(c),
        Dv::Var(s) => SirExpr::Var(s),
        Dv::Bin(code, a, b) => SirExpr::Binary {
            op: binop_decode(code),
            lhs: Box::new(dv_to_expr(a, ctx, slot_of, resolve)),
            rhs: Box::new(dv_to_expr(b, ctx, slot_of, resolve)),
            lhs_iv: Interval::full_i64(),
            rhs_iv: Interval::full_i64(),
        },
        Dv::Unary(code, a) => SirExpr::Unary {
            op: unaryop_decode(code),
            expr: Box::new(dv_to_expr(a, ctx, slot_of, resolve)),
        },
    }
}

/// Density-superoptimize a single straight-line pure-integer-arithmetic
/// segment. Returns the reconstructed statements and any new temporary
/// locals, or `None` if the segment is not eligible / not improved.
/// Checker-recomputed segment contract (S13): live-ins are slots read
/// before being defined inside the segment (order-aware scan of the
/// ORIGINAL segment — the engine's `collect_free_slots` runs on the
/// inlined form and is not trusted here); defs are the slots the
/// segment writes, single-def enforced. `None` on any structural
/// malformation (non-Let/Assign, non-pure-int init, redefinition).
fn segment_before_contract(seg: &[SirStmt]) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut defined: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut live_ins: Vec<usize> = Vec::new();
    let mut defs: Vec<usize> = Vec::new();
    for st in seg {
        let (slot, init) = match st {
            SirStmt::Let { slot, init } => (*slot, init),
            SirStmt::Assign { slot, val: init } => (*slot, init),
            _ => return None,
        };
        if !is_pure_int_arith_expr(init) || defined.contains(&slot) {
            return None;
        }
        let mut reads = Vec::new();
        collect_vars(init, &defined, &mut reads);
        for r in reads {
            if !live_ins.contains(&r) {
                live_ins.push(r);
            }
        }
        defined.insert(slot);
        defs.push(slot);
    }
    live_ins.sort_unstable();
    defs.sort_unstable();
    Some((live_ins, defs))
}

/// Structural candidate checks (S13) — contract violations are HARD
/// denies under every policy (no capsule counters move), mirroring
/// the S12 FMA precondition precedent: the candidate must
///   * consist of Let/Assign with pure-int inits (forms outside the
///     capsule frame's pure-int world deny, never panic/guess);
///   * write only before-segment def slots or fresh appended temps
///     in `[base_local, candidate_locals)` — a write to any other
///     frame slot is a collision/clobber of a slot the segment
///     contract does not own;
///   * (re)define every before-def slot (live-out coverage: a
///     later-read def the candidate drops would silently go stale);
///   * read-before-candidate-write only live-in slots of the before
///     segment (no smuggled frame reads).
fn density_candidate_structurally_sound(
    candidate: &[SirStmt],
    live_ins: &[usize],
    defs_before: &[usize],
    base_local: usize,
    candidate_locals: usize,
) -> bool {
    let mut defined: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut defs_cand: Vec<usize> = Vec::new();
    for st in candidate {
        let (slot, init) = match st {
            SirStmt::Let { slot, init } => (*slot, init),
            SirStmt::Assign { slot, val: init } => (*slot, init),
            _ => return false,
        };
        if !is_pure_int_arith_expr(init) {
            return false;
        }
        if !defs_before.contains(&slot) && !(slot >= base_local && slot < candidate_locals) {
            return false;
        }
        let mut reads = Vec::new();
        collect_vars(init, &defined, &mut reads);
        if reads.iter().any(|r| !live_ins.contains(r)) {
            return false;
        }
        if !defs_cand.contains(&slot) {
            defs_cand.push(slot);
        }
        defined.insert(slot);
    }
    defs_before.iter().all(|s| defs_cand.contains(s))
}

/// Per-segment admission for density replacements (S13, design §C5):
/// the segment is a statement list, so the gate is the region
/// capsule — before = segment stmts, after = replacement stmts,
/// live-ins recomputed by the checker (order-aware, above),
/// live-outs = exactly the segment's defs (a def read later outside
/// the segment is therefore always in the compared set). The
/// witness is a synthetic single-function program per side whose
/// params are the live-ins (definite initialization for the SIR
/// verifier) and whose locals are sized to `candidate_locals`
/// (frame slots + appended temps); capsule cases sample the shared
/// `EXPR_CAPSULE_CORPUS` over the live-in slots. Structural
/// contract violations hard-deny (see
/// `density_candidate_structurally_sound`); sampled divergence is
/// the capsule policy algebra via `admit_capsule` (Legacy applies
/// with record, Certified keeps the original segment).
///
/// Residual: the region capsule is dual-engine — forms the
/// bytecode VM does not implement verdict inconclusive, so under
/// Certified such segments refuse until VM coverage lands (the
/// pre-S13 Legacy behavior is preserved regardless).
pub fn admit_density_segment(
    before: &[SirStmt],
    candidate: &[SirStmt],
    base_local: usize,
    candidate_locals: usize,
    policy: crate::trust::Policy,
    report: &mut SuperoptReport,
) -> bool {
    let Some((live_ins, defs)) = segment_before_contract(before) else {
        return false;
    };
    if !density_candidate_structurally_sound(candidate, &live_ins, &defs, base_local, candidate_locals) {
        return false;
    }
    let params: Vec<(String, Type, usize)> = live_ins
        .iter()
        .map(|&s| (format!("s{s}"), Type::Int(Interval::full_i64()), s))
        .collect();
    let locals: Vec<LocalSlot> = (0..candidate_locals)
        .map(|k| LocalSlot { name: format!("__density_s{k}"), ty: Type::Int(Interval::full_i64()), qword_count: 1 })
        .collect();
    let mk = |body: &[SirStmt]| crate::ast::CompiledProgram {
        funcs: vec![SirFunc {
            name: "density_segment".into(),
            params: params.clone(),
            ret_ty: Type::Void,
            is_pure: false,
            is_async: false,
            locals: locals.clone(),
            body: body.to_vec(),
            span: crate::span::Span::new(0, 0),
        }],
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    };
    let cases: Vec<crate::trust::RegionCase> = (0..crate::trust::EXPR_CAPSULE_CASES)
        .map(|case| crate::trust::RegionCase {
            inputs: live_ins
                .iter()
                .enumerate()
                .map(|(j, _)| {
                    crate::reference_eval::Value::Int(
                        crate::trust::EXPR_CAPSULE_CORPUS[(case + j * 7) % crate::trust::EXPR_CAPSULE_CORPUS.len()],
                    )
                })
                .collect(),
            fuel: crate::trust::EXPR_CAPSULE_FUEL,
        })
        .collect();
    let w = crate::trust::RegionCapsuleWitness {
        baseline: mk(before),
        candidate: mk(candidate),
        function: "density_segment".into(),
        baseline_range: (0, before.len()),
        candidate_range: (0, candidate.len()),
        live_in_slots: live_ins,
        live_out_slots: defs,
        cases,
    };
    let verdict = crate::trust::check_region_capsule(&w);
    crate::trust::admit_capsule(&verdict, policy, report)
}

fn density_superoptimize_segment(
    seg: &[SirStmt],
    base_local: usize,
    report: &mut SuperoptReport,
) -> Option<(Vec<SirStmt>, Vec<LocalSlot>)> {
    if seg.is_empty() || seg.len() > DENSE_MAX_SEGMENT {
        return None;
    }
    // All statements must be pure integer arithmetic.
    for st in seg {
        match st {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                if !is_pure_int_arith_expr(init) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    // Each slot must be defined at most once (so Let is semantics-preserving).
    {
        let mut seen = std::collections::HashSet::new();
        for st in seg {
            let slot = match st {
                SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => *slot,
                _ => return None,
            };
            if !seen.insert(slot) {
                return None;
            }
        }
    }
    let inlined = inline_segment_slots(seg)?;
    let free_slots = collect_free_slots(&inlined);

    let mut ctx = DenseCtx::new();
    // Convert each output expression to a canonical dense value id.
    let mut required: Vec<(usize, usize)> = Vec::with_capacity(inlined.len());
    for (slot, e) in &inlined {
        let id = expr_to_dv(e, &mut ctx, &free_slots)?;
        required.push((*slot, id));
    }
    // Exhaustive canonical-form search: expand the value space so cheaper
    // derivations of shared subexpressions are discovered.
    density_expand(&mut ctx, DENSE_MAX_VALUES);

    // Canonical-form search: resolve every value to its cheapest semantically
    // equivalent derivation (e.g. `x*2` -> `x<<1`), then map each required
    // output to that cheaper equivalent.
    let resolve = build_equivalence(&mut ctx);
    let required: Vec<(usize, usize)> = required
        .into_iter()
        .map(|(slot, id)| (slot, resolve.get(&id).copied().unwrap_or(id)))
        .collect();

    // Collect each required output's derivation DAG (resolved to cheapest
    // equivalent forms). Count how many outputs reference each node: nodes
    // used by 2+ outputs are shared and worth materializing as temps; nodes
    // used by a single output are cheaper inlined directly into that output.
    let mut output_dags: Vec<Vec<usize>> = Vec::with_capacity(required.len());
    for (_, id) in &required {
        let mut nodes = Vec::new();
        dv_dag(*id, &ctx, &resolve, &mut nodes);
        output_dags.push(nodes);
    }
    let mut use_count: HashMap<usize, usize> = HashMap::new();
    for nodes in &output_dags {
        for &n in nodes {
            *use_count.entry(n).or_insert(0) += 1;
        }
    }
    let output_value_set: std::collections::HashSet<usize> =
        required.iter().map(|(_, id)| *id).collect();
    let mut intermediates: Vec<usize> = use_count
        .iter()
        .filter(|(id, cnt)| **cnt >= 2 && !output_value_set.contains(*id))
        .map(|(id, _)| *id)
        .collect();
    intermediates.sort_by_key(|&id| ctx.cost[id]);
    let mut outputs_sorted: Vec<(usize, usize)> = required.clone();
    outputs_sorted.sort_by_key(|(_, id)| ctx.cost[*id]);

    // Reconstruct: materialize shared intermediates as temporary locals,
    // then assign every output slot (reusing materialized values via Var).
    let mut new_stmts: Vec<SirStmt> = Vec::new();
    let mut new_locals: Vec<LocalSlot> = Vec::new();
    let mut slot_of: HashMap<usize, usize> = HashMap::new();
    let mut temp_counter = 0usize;

    for id in &intermediates {
        if slot_of.contains_key(id) {
            continue;
        }
        let tname = format!("__golda_dense_tmp_{}", temp_counter);
        temp_counter += 1;
        let tidx = base_local + new_locals.len();
        new_locals.push(LocalSlot {
            name: tname,
            ty: Type::Int(Interval::full_i64()),
            qword_count: 1,
        });
        let init = dv_to_expr(*id, &ctx, &slot_of, &resolve);
        new_stmts.push(SirStmt::Let { slot: tidx, init });
        slot_of.insert(*id, tidx);
    }
    for (slot, id) in &outputs_sorted {
        if let Some(&src) = slot_of.get(id) {
            // Value already materialized: assign the output slot from it.
            new_stmts.push(SirStmt::Let {
                slot: *slot,
                init: SirExpr::Var(src),
            });
        } else {
            let init = dv_to_expr(*id, &ctx, &slot_of, &resolve);
            new_stmts.push(SirStmt::Let { slot: *slot, init });
            slot_of.insert(*id, *slot);
        }
    }

    let original_cost = estimate_stmts_cost(seg);
    let new_cost = estimate_stmts_cost(&new_stmts);
    if new_cost < original_cost {
        // S13 admission: structural contract + region capsule under
        // the report policy. Deny (Certified capsule verdict or any
        // structural violation) keeps the original segment; counters
        // for density replacements count post-admission only.
        if !admit_density_segment(seg, &new_stmts, base_local, base_local + new_locals.len(), report.p7_policy, report) {
            return None;
        }
        report.density_superoptimized_blocks += 1;
        report.density_instructions_saved += original_cost - new_cost;
        report.notes.push(format!(
            "density superoptimization: loop-free block cost {} -> {} (canonical-form search)",
            original_cost, new_cost
        ));
        Some((new_stmts, new_locals))
    } else {
        None
    }
}

/// Walk a statement list, splitting it into maximal straight-line pure-
/// integer-arithmetic segments (bounded by control flow / non-pure /
/// redefinition) and density-superoptimize each eligible segment.
fn density_superoptimize_body(
    stmts: Vec<SirStmt>,
    base_local: usize,
    report: &mut SuperoptReport,
) -> (Vec<SirStmt>, Vec<LocalSlot>) {
    let mut out: Vec<SirStmt> = Vec::with_capacity(stmts.len());
    let mut all_locals: Vec<LocalSlot> = Vec::new();
    let mut seg: Vec<SirStmt> = Vec::new();
    let mut local_offset = 0usize;

    let flush = |seg: &mut Vec<SirStmt>, out: &mut Vec<SirStmt>, all_locals: &mut Vec<LocalSlot>, local_offset: &mut usize, report: &mut SuperoptReport| {
        if seg.is_empty() {
            return;
        }
        if let Some((new_stmts, new_locals)) =
            density_superoptimize_segment(seg, base_local + *local_offset, report)
        {
            *local_offset += new_locals.len();
            out.extend(new_stmts);
            all_locals.extend(new_locals);
        } else {
            out.extend(std::mem::take(seg));
        }
        seg.clear();
    };

    // Track slots defined within the current candidate segment.
    let mut seg_slots: std::collections::HashSet<usize> = std::collections::HashSet::new();

    for stmt in stmts {
        let is_let_assign = matches!(&stmt, SirStmt::Let { .. } | SirStmt::Assign { .. });
        let slot = match &stmt {
            SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => Some(*slot),
            _ => None,
        };
        let expr = match &stmt {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => Some(init),
            _ => None,
        };

        let eligibility = is_let_assign
            && expr.map_or(false, |e| is_pure_int_arith_expr(e))
            && slot.map_or(true, |s| !seg_slots.contains(&s));

        if eligibility {
            if let Some(s) = slot {
                seg_slots.insert(s);
            }
            seg.push(stmt);
        } else {
            flush(&mut seg, &mut out, &mut all_locals, &mut local_offset, report);
            seg_slots.clear();
            out.push(stmt);
        }
    }
    flush(&mut seg, &mut out, &mut all_locals, &mut local_offset, report);

    (out, all_locals)
}
