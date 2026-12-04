use std::collections::HashMap;

use crate::ast::{
    BinOp, Interval, LocalSlot, ReduceOp, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    SuperoptReport, UnaryOp,
};

pub fn superoptimize_function(
    func: &mut SirFunc,
    prior_funcs: &[SirFunc],
    report: &mut SuperoptReport,
) {
    let before_cost = estimate_stmts_cost(&func.body);
    let body = inline_pure_calls(std::mem::take(&mut func.body), &mut func.locals, prior_funcs, report);
    func.body = superopt_stmts(body, report);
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

fn inline_pure_calls(
    stmts: Vec<SirStmt>,
    caller_locals: &mut Vec<LocalSlot>,
    prior_funcs: &[SirFunc],
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                let mut pre = Vec::new();
                let new_init = inline_in_expr(init, caller_locals, prior_funcs, &mut pre, report);
                out.extend(pre);
                out.push(SirStmt::Let {
                    slot,
                    init: new_init,
                });
            }
            SirStmt::Assign { slot, val } => {
                let mut pre = Vec::new();
                let new_val = inline_in_expr(val, caller_locals, prior_funcs, &mut pre, report);
                out.extend(pre);
                out.push(SirStmt::Assign { slot, val: new_val });
            }
            SirStmt::Return(Some(e)) => {
                let mut pre = Vec::new();
                let ne = inline_in_expr(e, caller_locals, prior_funcs, &mut pre, report);
                out.extend(pre);
                out.push(SirStmt::Return(Some(ne)));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let mut pre = Vec::new();
                let nc = inline_in_expr(cond, caller_locals, prior_funcs, &mut pre, report);
                out.extend(pre);
                out.push(SirStmt::If {
                    cond: nc,
                    then_body: inline_pure_calls(then_body, caller_locals, prior_funcs, report),
                    else_body: inline_pure_calls(else_body, caller_locals, prior_funcs, report),
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: inline_pure_calls(body, caller_locals, prior_funcs, report),
                });
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: inline_pure_calls(body, caller_locals, prior_funcs, report),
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
    report: &mut SuperoptReport,
) -> SirExpr {
    match expr {
        SirExpr::Call { func_name, args } => {
            let new_args: Vec<SirExpr> = args
                .into_iter()
                .map(|a| inline_in_expr(a, caller_locals, prior_funcs, hoisted, report))
                .collect();
            if let Some(callee) = prior_funcs.iter().find(|f| f.name == func_name) {
                if is_inlineable_kernel(callee) {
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
                        report.algebraic_rewrites += 1;
                        return remap_expr_slots(ret_e, &slot_map);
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
                let nl = inline_in_expr(*lhs, caller_locals, prior_funcs, hoisted, report);
                SirExpr::Binary {
                    op,
                    lhs: Box::new(nl),
                    rhs,
                    lhs_iv,
                    rhs_iv,
                }
            } else {
                let nl = inline_in_expr(*lhs, caller_locals, prior_funcs, hoisted, report);
                let nr = inline_in_expr(*rhs, caller_locals, prior_funcs, hoisted, report);
                SirExpr::Binary {
                    op,
                    lhs: Box::new(nl),
                    rhs: Box::new(nr),
                    lhs_iv,
                    rhs_iv,
                }
            }
        }
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args
                .into_iter()
                .map(|a| inline_in_expr(a, caller_locals, prior_funcs, hoisted, report))
                .collect(),
        },
        SirExpr::Unary { op, expr } => SirExpr::Unary {
            op,
            expr: Box::new(inline_in_expr(
                *expr,
                caller_locals,
                prior_funcs,
                hoisted,
                report,
            )),
        },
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

fn superopt_stmts(stmts: Vec<SirStmt>, report: &mut SuperoptReport) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                let opt = superopt_expr(init, report);
                out.push(SirStmt::Let { slot, init: opt });
            }
            SirStmt::Assign { slot, val } => {
                let opt = superopt_expr(val, report);
                // Eliminate self-assignment `x = x`
                if matches!(&opt, SirExpr::Var(s) if *s == slot) {
                    report.algebraic_rewrites += 1;
                    continue;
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
                    idx: superopt_expr(idx, report),
                    val: superopt_expr(val, report),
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
                    val: superopt_expr(val, report),
                });
            }
            SirStmt::Expr(e) => {
                let opt = superopt_expr(e, report);
                out.push(SirStmt::Expr(opt));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let cond_opt = superopt_expr(cond, report);
                let then_opt = superopt_stmts(then_body, report);
                let else_opt = superopt_stmts(else_body, report);

                // Constant branch elimination
                if let SirExpr::Bool(b) = cond_opt {
                    report.algebraic_rewrites += 1;
                    if b {
                        out.extend(then_opt);
                    } else {
                        out.extend(else_opt);
                    }
                    continue;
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
                            report.branchless_selects += 1;
                            report.estimated_cycles_saved += 16; // Branch misprediction penalty avoided
                            report.notes.push(
                                "branchless CMOV synthesis: replaced `if/else` assignment with `cmovcc`"
                                    .to_string(),
                            );
                            out.push(SirStmt::Assign {
                                slot: *s1,
                                val: SirExpr::Select {
                                    cond: Box::new(cond_opt),
                                    then_val: Box::new(v1.clone()),
                                    else_val: Box::new(v2.clone()),
                                },
                            });
                            continue;
                        }
                        (SirStmt::Return(Some(v1)), SirStmt::Return(Some(v2)))
                            if is_side_effect_free(v1) && is_side_effect_free(v2) =>
                        {
                            report.branchless_selects += 1;
                            report.estimated_cycles_saved += 16;
                            report.notes.push(
                                "branchless CMOV synthesis: replaced `if/else` return with `cmovcc`"
                                    .to_string(),
                            );
                            out.push(SirStmt::Return(Some(SirExpr::Select {
                                cond: Box::new(cond_opt),
                                then_val: Box::new(v1.clone()),
                                else_val: Box::new(v2.clone()),
                            })));
                            continue;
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
                let cond_opt = superopt_expr(cond, report);
                let body_opt = superopt_stmts(body, report);

                // Synthesize hardware `popcnt` from Brian Kernighan bit-counting loop:
                // `while x != 0 { x = x & (x - 1); c = c + 1 }`
                if let Some(collapsed) = try_collapse_kernighan_popcnt(&cond_opt, &body_opt) {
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
            } => {
                let start_opt = superopt_expr(start, report);
                let end_opt = superopt_expr(end, report);
                let body_opt = superopt_stmts(body, report);

                if let Some(collapsed_stmt) =
                    try_collapse_for_range(iter_slot, &start_opt, &end_opt, &body_opt, report)
                {
                    out.push(collapsed_stmt);
                    continue;
                }

                out.push(SirStmt::ForRange {
                    iter_slot,
                    start: start_opt,
                    end: end_opt,
                    body: body_opt,
                });
            }
            SirStmt::Return(Some(e)) => {
                out.push(SirStmt::Return(Some(superopt_expr(e, report))));
            }
            SirStmt::CfgGraph { entry, blocks } => {
                let new_blocks = blocks
                    .into_iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: superopt_stmts(b.stmts, report),
                        term: match b.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: superopt_expr(cond, report),
                                then_bb,
                                else_bb,
                            },
                            SirCfgTerm::Return(Some(e)) => {
                                SirCfgTerm::Return(Some(superopt_expr(e, report)))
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
                        report,
                    ),
                });
            }

            // Subcase 1b: `term` is `i * i` and `start` is `0` or `1` -> Faulhaber's O(1) sum of squares!
            if is_var_squared(&term, iter_slot)
                && matches!(start, SirExpr::Int(0) | SirExpr::Int(1))
            {
                report.loops_collapsed_o1 += 1;
                report.estimated_cycles_saved += 1_000_000;
                report.notes.push(
                    "O(1) Faulhaber loop collapse: replaced `for` loop summing `i * i` with closed-form `(n-1)*n*(2n-1)/6`"
                        .to_string(),
                );
                let closed = SirExpr::ClosedFormSquareSum {
                    end: Box::new(end.clone()),
                };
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
                        rhs: Box::new(SirExpr::ClosedFormXorZeroToN {
                            end: Box::new(end.clone()),
                        }),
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

fn superopt_expr(expr: SirExpr, report: &mut SuperoptReport) -> SirExpr {
    match expr {
        SirExpr::Unary { op, expr } => {
            let inner = superopt_expr(*expr, report);
            match (op, inner) {
                (UnaryOp::Neg, SirExpr::Int(v)) => SirExpr::Int(v.wrapping_neg()),
                (UnaryOp::Neg, SirExpr::Unary { op: UnaryOp::Neg, expr: x }) => {
                    report.algebraic_rewrites += 1;
                    *x
                }
                (UnaryOp::BitNot, SirExpr::Int(v)) => SirExpr::Int(!v),
                (UnaryOp::BitNot, SirExpr::Unary { op: UnaryOp::BitNot, expr: x }) => {
                    report.algebraic_rewrites += 1;
                    *x
                }
                (UnaryOp::Not, SirExpr::Bool(b)) => SirExpr::Bool(!b),
                (UnaryOp::Not, SirExpr::Unary { op: UnaryOp::Not, expr: x }) => {
                    report.algebraic_rewrites += 1;
                    *x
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
            let l = superopt_expr(*lhs, report);
            let r = superopt_expr(*rhs, report);
            superopt_binary(op, l, r, lhs_iv, rhs_iv, report)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            let c = superopt_expr(*cond, report);
            let tv = superopt_expr(*then_val, report);
            let ev = superopt_expr(*else_val, report);
            if let SirExpr::Bool(b) = c {
                return if b { tv } else { ev };
            }
            if exprs_structurally_eq(&tv, &ev) && is_side_effect_free(&c) {
                report.algebraic_rewrites += 1;
                return tv;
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
            let s = superopt_expr(*start, report);
            let e = superopt_expr(*end, report);
            let ini = superopt_expr(*init, report);
            let b = superopt_expr(*body_expr, report);

            // Superoptimize `par_reduce(s..e, init, +, i => a*i + b)` to O(1)!
            if op == ReduceOp::Add {
                if let Some((ca, cb)) = extract_linear_in_var(&b, iter_slot) {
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
                        report,
                    );
                }
                if is_var_squared(&b, iter_slot)
                    && matches!(s, SirExpr::Int(0) | SirExpr::Int(1))
                {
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
                        report,
                    );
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
        SirExpr::Popcnt(x) => SirExpr::Popcnt(Box::new(superopt_expr(*x, report))),
        SirExpr::Tzcnt(x) => SirExpr::Tzcnt(Box::new(superopt_expr(*x, report))),
        SirExpr::Lzcnt(x) => SirExpr::Lzcnt(Box::new(superopt_expr(*x, report))),
        SirExpr::Bswap(x) => SirExpr::Bswap(Box::new(superopt_expr(*x, report))),
        SirExpr::Blsr(x) => SirExpr::Blsr(Box::new(superopt_expr(*x, report))),
        SirExpr::Blsi(x) => SirExpr::Blsi(Box::new(superopt_expr(*x, report))),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(superopt_expr(*a, report)),
            Box::new(superopt_expr(*b, report)),
        ),
        SirExpr::Abs(x) => SirExpr::Abs(Box::new(superopt_expr(*x, report))),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(superopt_expr(*a, report)),
            Box::new(superopt_expr(*b, report)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(superopt_expr(*a, report)),
            Box::new(superopt_expr(*b, report)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(superopt_expr(*a, report)),
            Box::new(superopt_expr(*b, report)),
            Box::new(superopt_expr(*c, report)),
        ),
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot,
            idx: Box::new(superopt_expr(*idx, report)),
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
            idx: Box::new(superopt_expr(*idx, report)),
            fallback: Box::new(superopt_expr(*fallback, report)),
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| superopt_expr(a, report)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args.into_iter().map(|a| superopt_expr(a, report)).collect(),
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
            report.algebraic_rewrites += 1;
            return f;
        }
    }

    match op {
        BinOp::Add => {
            if matches!(r, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if matches!(l, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return r;
            }
            // `x + x` -> `x << 1`
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return SirExpr::Lea {
                    base: Some(Box::new(l.clone())),
                    index: Box::new(l),
                    scale: 1,
                    disp: 0,
                };
            }
            // `(a - b) + b -> a`
            if let SirExpr::Binary {
                op: BinOp::Sub,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**a).clone();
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
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: None,
                            index: index.clone(),
                            scale: *scale,
                            disp: d2,
                        };
                    }
                } else {
                    report.lea_fusions += 1;
                    return SirExpr::Lea {
                        base: Some(Box::new(r)),
                        index: index.clone(),
                        scale: *scale,
                        disp: *disp,
                    };
                }
            }
            if let SirExpr::Lea {
                base: None,
                index,
                scale,
                disp,
            } = r
            {
                report.lea_fusions += 1;
                return SirExpr::Lea {
                    base: Some(Box::new(l)),
                    index,
                    scale,
                    disp,
                };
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
                    report.lea_fusions += 1;
                    return SirExpr::Lea {
                        base: Some(b.clone()),
                        index: index.clone(),
                        scale: *scale,
                        disp: d2,
                    };
                }
            }
            // `x + disp32` -> `Lea(None, x, 1, disp32)` when chaining
            if let SirExpr::Int(c) = &r {
                if let Ok(d) = i32::try_from(*c) {
                    report.lea_fusions += 1;
                    return SirExpr::Lea {
                        base: None,
                        index: Box::new(l),
                        scale: 1,
                        disp: d,
                    };
                }
            }
        }
        BinOp::Sub => {
            if matches!(r, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return SirExpr::Int(0);
            }
            // `(a + b) - b -> a` and `(a + b) - a -> b`
            if let SirExpr::Binary {
                op: BinOp::Add,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**a).clone();
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**b).clone();
                }
            }
            if let SirExpr::Lea {
                base: Some(a),
                index: b,
                scale: 1,
                disp: 0,
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**a).clone();
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**b).clone();
                }
            }
            if let SirExpr::Int(c) = &r {
                if let Some(neg_c) = c.checked_neg() {
                    if let Ok(d) = i32::try_from(neg_c) {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: None,
                            index: Box::new(l),
                            scale: 1,
                            disp: d,
                        };
                    }
                }
            }
        }
        BinOp::Mul => {
            let (expr_x, const_k) = match (&l, &r) {
                (_, SirExpr::Int(k)) => (Some(&l), Some(*k)),
                (SirExpr::Int(k), _) => (Some(&r), Some(*k)),
                _ => (None, None),
            };
            if let (Some(x), Some(k)) = (expr_x, const_k) {
                if k == 0 && is_side_effect_free(x) {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Int(0);
                }
                if k == 1 {
                    report.algebraic_rewrites += 1;
                    return x.clone();
                }
                if k == -1 {
                    report.algebraic_rewrites += 1;
                    return SirExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(x.clone()),
                    };
                }
                // 1-cycle x86_64 LEA synthesis for *2, *3, *4, *5, *8, *9!
                match k {
                    2 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 2,
                            disp: 0,
                        };
                    }
                    3 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 2,
                            disp: 0,
                        };
                    }
                    4 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 4,
                            disp: 0,
                        };
                    }
                    5 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 4,
                            disp: 0,
                        };
                    }
                    8 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: None,
                            index: Box::new(x.clone()),
                            scale: 8,
                            disp: 0,
                        };
                    }
                    9 => {
                        report.lea_fusions += 1;
                        return SirExpr::Lea {
                            base: Some(Box::new(x.clone())),
                            index: Box::new(x.clone()),
                            scale: 8,
                            disp: 0,
                        };
                    }
                    _ if k > 0 && (k as u64).is_power_of_two() => {
                        let sh = (k as u64).trailing_zeros() as i64;
                        report.algebraic_rewrites += 1;
                        return SirExpr::Binary {
                            op: BinOp::Shl,
                            lhs: Box::new(x.clone()),
                            rhs: Box::new(SirExpr::Int(sh)),
                            lhs_iv,
                            rhs_iv: Interval::exact(sh),
                        };
                    }
                    _ => {}
                }
            }
        }
        BinOp::Div => {
            if matches!(r, SirExpr::Int(1)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if let SirExpr::Int(d) = &r {
                if *d > 1 && (*d as u64).is_power_of_two() && lhs_iv.lo >= 0 {
                    // Safety-Guided Superoptimization!
                    // Because Golda proved `lhs >= 0`, signed division by `2^k` is a single 1-cycle `shr`!
                    let sh = (*d as u64).trailing_zeros() as i64;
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
                if *d > 1 {
                    report.magic_divisions_synthesized += 1;
                    report.estimated_cycles_saved += 28;
                    report.notes.push(format!(
                        "Granlund-Montgomery magic multiplier synthesized for `/ {d}` (eliminated 35-cycle `idiv`)"
                    ));
                }
            }
        }
        BinOp::Rem => {
            if matches!(r, SirExpr::Int(1) | SirExpr::Int(-1)) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return SirExpr::Int(0);
            }
            if let SirExpr::Int(d) = &r {
                if *d > 1 && (*d as u64).is_power_of_two() && lhs_iv.lo >= 0 {
                    let mask = *d - 1;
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
                if *d > 1 {
                    report.magic_divisions_synthesized += 1;
                    report.estimated_cycles_saved += 26;
                }
            }
        }
        BinOp::BitXor => {
            if matches!(r, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if matches!(l, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return r;
            }
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return SirExpr::Int(0);
            }
            // `(a ^ b) ^ b -> a`
            if let SirExpr::Binary {
                op: BinOp::BitXor,
                lhs: a,
                rhs: b,
                ..
            } = &l
            {
                if exprs_structurally_eq(b, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**a).clone();
                }
                if exprs_structurally_eq(a, &r) && is_side_effect_free(&r) {
                    report.algebraic_rewrites += 1;
                    return (**b).clone();
                }
            }
        }
        BinOp::BitAnd => {
            if matches!(r, SirExpr::Int(0)) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return SirExpr::Int(0);
            }
            if matches!(r, SirExpr::Int(-1)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return l;
            }
            // BMI1 `andn`: `(~a) & b` or `b & (~a)` -> `AndNot(a, b)`
            if let SirExpr::Unary {
                op: UnaryOp::BitNot,
                expr: a,
            } = &l
            {
                report.hardware_idioms_synthesized += 1;
                return SirExpr::AndNot(a.clone(), Box::new(r));
            }
            if let SirExpr::Unary {
                op: UnaryOp::BitNot,
                expr: a,
            } = &r
            {
                report.hardware_idioms_synthesized += 1;
                return SirExpr::AndNot(a.clone(), Box::new(l));
            }
            // BMI1 `blsi`: `x & (-x)` -> `Blsi(x)`
            if let SirExpr::Unary {
                op: UnaryOp::Neg,
                expr: neg_x,
            } = &r
            {
                if exprs_structurally_eq(&l, neg_x) && is_side_effect_free(&l) {
                    report.hardware_idioms_synthesized += 1;
                    return SirExpr::Blsi(Box::new(l));
                }
            }
            // BMI1 `blsr`: `x & (x - 1)` -> `Blsr(x)`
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
                    report.hardware_idioms_synthesized += 1;
                    return SirExpr::Blsr(Box::new(l));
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
                    report.hardware_idioms_synthesized += 1;
                    return SirExpr::Blsr(Box::new(l));
                }
            }
        }
        BinOp::BitOr => {
            if matches!(r, SirExpr::Int(0)) {
                report.algebraic_rewrites += 1;
                return l;
            }
            if exprs_structurally_eq(&l, &r) && is_side_effect_free(&l) {
                report.algebraic_rewrites += 1;
                return l;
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
                    report.algebraic_rewrites += 1;
                    report.notes.push(
                        "boolean absorption superopt: `(x & y) | (x & ~y) -> x`".to_string(),
                    );
                    return (**x1).clone();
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
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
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
        SirExpr::Index { idx, .. } => is_side_effect_free(idx),
        SirExpr::FieldLoad { .. } => true,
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

/// Computes exact Granlund-Montgomery signed 64-bit magic multiplier `(magic_m, shift_s, add_flag)`
/// for positive constant divisor `d >= 2`, replacing 35-cycle `idiv` with 3-cycle `imul + sar`!
pub fn magic_signed_i64(d: i64) -> (i64, u8, bool) {
    debug_assert!(d >= 2);
    if (d as u64).is_power_of_two() {
        let k = d.trailing_zeros() as u8;
        let m_u64 = (1u64 << 63) + 1;
        return (m_u64 as i64, k - 1, true);
    }
    let ad = d as u128;
    let two63: u128 = 1u128 << 63;
    let t = two63 + ((d as u64) >> 63) as u128;
    let anc = t - 1 - (t % ad);
    let mut p: u32 = 63;
    let mut q1 = two63 / anc;
    let mut r1 = two63 - q1 * anc;
    let mut q2 = two63 / ad;
    let mut r2 = two63 - q2 * ad;

    loop {
        p += 1;
        q1 *= 2;
        r1 *= 2;
        if r1 >= anc {
            q1 += 1;
            r1 -= anc;
        }
        q2 *= 2;
        r2 *= 2;
        if r2 >= ad {
            q2 += 1;
            r2 -= ad;
        }
        let delta = ad - r2;
        if q1 > delta || (q1 == delta && r1 == 0) {
            break;
        }
    }

    let m_u64 = (q2 + 1) as u64;
    let m_i64 = m_u64 as i64;
    let shift = (p - 64) as u8;
    let need_add = m_i64 < 0;
    (m_i64, shift, need_add)
}
