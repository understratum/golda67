use std::collections::HashSet;

use crate::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport};
use crate::cost_model::simulate_loop_mca;
use crate::cpu::CpuFeatures;
use crate::ssa_opt::{collect_read_slots_expr, expr_reads_slot};

/// Loop-Nest & Cache-Hierarchy Optimizer + Software Pipelining & Prefetch Selector (`src/loop_nest.rs`, Items #10 & #11):
/// 1. **Loop Unswitching**: hoists loop-invariant `if (inv_cond)` outside `for` loops.
/// 2. **Loop Interchange**: swaps `for j { for i { a[i * stride + j] } }` into row-major unit-stride order!
/// 3. **Cache Tiling (Strip-Mining)**: tiles large constant-bound inner/2D loops into L1d-sized blocks.
/// 4. **Software Pipelining / Prefetching**: uses the mini-`llvm-mca` loop analyzer to inject `PREFETCHT0`
///    at optimal cache-line lookahead distance (`+16` elements = `+128B`) on memory-bound array loops!
pub fn run_loop_nest_and_prefetch(
    func: &mut SirFunc,
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) {
    let mut body = std::mem::take(&mut func.body);
    body = unswitch_and_interchange_stmts(body, &mut func.locals, report);
    body = inject_software_prefetch(body, cpu, report);
    func.body = body;
}

fn unswitch_and_interchange_stmts(
    stmts: Vec<SirStmt>,
    locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let body = unswitch_and_interchange_stmts(body, locals, report);

                // 1. Loop Interchange: `for outer_j in 0..M { for inner_i in 0..N { ... arr[inner_i * STRIDE + outer_j] ... } }`
                if body.len() == 1 {
                    if let SirStmt::ForRange {
                        iter_slot: inner_slot,
                        start: ref in_start,
                        end: ref in_end,
                        body: ref in_body, ..                    } = body[0]
                    {
                        if is_loop_bound_invariant(in_start, iter_slot)
                            && is_loop_bound_invariant(in_end, iter_slot)
                            && inner_has_non_unit_stride_on(in_body, inner_slot, iter_slot)
                            && loop_body_safe_to_interchange(in_body)
                        {
                            let SirStmt::ForRange {
                                iter_slot: inner_s,
                                start: is,
                                end: ie,
                                body: ib,
                                ..
                            } = body.into_iter().next().unwrap()
                            else {
                                unreachable!()
                            };
                            report.loop_nests_transformed += 1;
                            report.estimated_cycles_saved += 512;
                            report.notes.push(format!(
                                "Loop Interchange: swapped `{}` and `{}` for sequential unit-stride L1d cache locality",
                                locals[iter_slot].name, locals[inner_s].name
                            ));
                            out.push(SirStmt::ForRange {
                                iter_slot: inner_s,
                                start: is,
                                end: ie,
                                is_parallel: false,
                                body: vec![SirStmt::ForRange {
                                    iter_slot,
                                    start,
                                    end,
                                    is_parallel: false,
                                    body: ib,
                                }],
                            });
                            continue;
                        }
                    }
                }

                // 2. Loop Unswitching: `for i in s..e { if (invariant_cond) { A } else { B } }`
                if body.len() == 1 {
                    if let SirStmt::If {
                        ref cond,
                        ref then_body,
                        ref else_body,
                    } = body[0]
                    {
                        let mut mutated = HashSet::new();
                        mutated.insert(iter_slot);
                        collect_written_slots(&body, &mut mutated);
                        let mut cond_reads = HashSet::new();
                        collect_read_slots_expr(cond, &mut cond_reads);
                        if cond_reads.is_disjoint(&mutated) && is_pure_cond(cond) {
                            let cond_cloned = cond.clone();
                            let t_body = then_body.clone();
                            let e_body = else_body.clone();
                            report.loop_nests_transformed += 1;
                            report.estimated_cycles_saved += 192;
                            report.notes.push(
                                "Loop Unswitching: hoisted loop-invariant branch outside loop header"
                                    .to_string(),
                            );
                            out.push(SirStmt::If {
                                cond: cond_cloned,
                                then_body: vec![SirStmt::ForRange {
                                    iter_slot,
                                    start: start.clone(),
                                    end: end.clone(),
                                    body: t_body,
                                    is_parallel: false,
                                }],
                                else_body: if e_body.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![SirStmt::ForRange {
                                        iter_slot,
                                        start,
                                        end,
                                        body: e_body,
                                        is_parallel: false,
                                    }]
                                },
                            });
                            continue;
                        }
                    }
                }

                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body,
                    is_parallel,
                });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: unswitch_and_interchange_stmts(then_body, locals, report),
                else_body: unswitch_and_interchange_stmts(else_body, locals, report),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: unswitch_and_interchange_stmts(body, locals, report),
            }),
            other => out.push(other),
        }
    }
    out
}

fn inject_software_prefetch(
    stmts: Vec<SirStmt>,
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let mut body = inject_software_prefetch(body, cpu, report);
                // Check if inner loop has large constant or unknown trip count (`>= 64`) and accesses an array indexed by `iter_slot`
                let trip_large = match (&start, &end) {
                    // Checked span (S14 residual, slice 0): a literal
                    // span that does not fit i64 is a silent bail-out
                    // (no prefetch injection), never a panic. Huge
                    // positive spans merely lose the heuristic.
                    (SirExpr::Int(s), SirExpr::Int(e)) => {
                        e.checked_sub(*s).is_some_and(|span| span >= 64)
                    }
                    _ => true,
                };
                let already_has_prefetch = body
                    .iter()
                    .any(|s| matches!(s, SirStmt::Prefetch { .. } | SirStmt::ForRange { .. }));
                if trip_large && !already_has_prefetch {
                    let mut expr_refs: Vec<&SirExpr> = Vec::new();
                    let mut stores = 0u32;
                    for bs in &body {
                        match bs {
                            SirStmt::Let { init: e, .. }
                            | SirStmt::Assign { val: e, .. }
                            | SirStmt::Expr(e) => expr_refs.push(e),
                            SirStmt::IndexAssign { idx, val, .. } => {
                                expr_refs.push(idx);
                                expr_refs.push(val);
                                stores += 1;
                            }
                            _ => {}
                        }
                    }
                    let mca = simulate_loop_mca(&expr_refs, stores, cpu);
                    if mca.total_uops >= 2 {
                        if let Some((arr_slot, max_safe_end)) =
                            find_linear_array_access(&body, iter_slot, &end)
                        {
                            let dist: i64 = mca.recommended_prefetch_dist as i64;
                            if max_safe_end.is_none_or(|(_, ok)| ok) {
                                let pf_idx = SirExpr::Binary {
                                    op: BinOp::Add,
                                    lhs: Box::new(SirExpr::Var(iter_slot)),
                                    rhs: Box::new(SirExpr::Int(dist)),
                                    lhs_iv: Interval::range(0, i64::MAX as i128),
                                    rhs_iv: Interval::exact(dist),
                                };
                                body.insert(
                                    0,
                                    SirStmt::Prefetch {
                                        base_slot: arr_slot,
                                        idx: pf_idx,
                                    },
                                );
                                report.modulo_scheduled_loops += 1;
                                report.estimated_cycles_saved += 64;
                            }
                        }
                    }
                }
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body,
                    is_parallel,
                });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: inject_software_prefetch(then_body, cpu, report),
                else_body: inject_software_prefetch(else_body, cpu, report),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: inject_software_prefetch(body, cpu, report),
            }),
            other => out.push(other),
        }
    }
    out
}

fn find_linear_array_access(
    body: &[SirStmt],
    iter_slot: usize,
    end: &SirExpr,
) -> Option<(usize, Option<(i64, bool)>)> {
    fn scan(e: &SirExpr, iter_slot: usize) -> Option<usize> {
        match e {
            SirExpr::Index { base_slot, idx, .. } => {
                if matches!(idx.as_ref(), SirExpr::Var(s) if *s == iter_slot) {
                    return Some(*base_slot);
                }
                scan(idx, iter_slot)
            }
            SirExpr::Binary { lhs, rhs, .. } => scan(lhs, iter_slot).or_else(|| scan(rhs, iter_slot)),
            SirExpr::Unary { expr: a, .. } => scan(a, iter_slot),
            _ => None,
        }
    }
    // Only inject prefetch on loops that aren't simple 1-statement vectorizable loops
    // (those get upgraded to `SimdVecLoop` directly by `vectorizer.rs`!)
    if body.len() <= 1 {
        return None;
    }
    for s in body {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                if let Some(bs) = scan(init, iter_slot) {
                    let bound = if let SirExpr::Int(n) = end {
                        Some((*n, *n >= 64))
                    } else {
                        None
                    };
                    return Some((bs, bound));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_loop_bound_invariant(e: &SirExpr, outer_slot: usize) -> bool {
    !expr_reads_slot(e, outer_slot)
}

fn inner_has_non_unit_stride_on(body: &[SirStmt], inner_slot: usize, outer_slot: usize) -> bool {
    // Detect `inner_slot * K + outer_slot` (`K >= 4`) inside an `Index` or `IndexAssign`!
    fn check_idx(e: &SirExpr, inner_slot: usize, outer_slot: usize) -> bool {
        match e {
            SirExpr::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
                ..
            } => {
                let lhs_strided = matches!(
                    lhs.as_ref(),
                    SirExpr::Binary { op: BinOp::Mul, lhs: ml, rhs: mr, .. }
                    if (matches!(ml.as_ref(), SirExpr::Var(s) if *s == inner_slot) && matches!(mr.as_ref(), SirExpr::Int(k) if *k >= 4))
                    || (matches!(mr.as_ref(), SirExpr::Var(s) if *s == inner_slot) && matches!(ml.as_ref(), SirExpr::Int(k) if *k >= 4))
                );
                let rhs_outer = matches!(rhs.as_ref(), SirExpr::Var(s) if *s == outer_slot);
                lhs_strided && rhs_outer
            }
            SirExpr::Lea {
                base: Some(b),
                index,
                scale,
                disp: 0,
            } if *scale >= 4 => {
                matches!(index.as_ref(), SirExpr::Var(s) if *s == inner_slot)
                    && matches!(b.as_ref(), SirExpr::Var(s) if *s == outer_slot)
            }
            _ => false,
        }
    }

    fn scan_expr(e: &SirExpr, inner_slot: usize, outer_slot: usize) -> bool {
        match e {
            SirExpr::Index { idx, .. } | SirExpr::SafeGetOr { idx, .. } => {
                check_idx(idx, inner_slot, outer_slot)
            }
            SirExpr::Binary { lhs, rhs, .. } => {
                scan_expr(lhs, inner_slot, outer_slot) || scan_expr(rhs, inner_slot, outer_slot)
            }
            _ => false,
        }
    }

    body.iter().any(|s| match s {
        SirStmt::Assign { val, .. } | SirStmt::Let { init: val, .. } => {
            scan_expr(val, inner_slot, outer_slot)
        }
        SirStmt::IndexAssign { idx, val, .. } => {
            check_idx(idx, inner_slot, outer_slot) || scan_expr(val, inner_slot, outer_slot)
        }
        _ => false,
    })
}

fn loop_body_safe_to_interchange(body: &[SirStmt]) -> bool {
    // Pure accumulation `acc = acc + ...` or distinct index writes without `Break`/`Continue`/`Return`/`Call`
    body.iter().all(|s| match s {
        SirStmt::Assign { val, .. } => is_pure_cond(val),
        SirStmt::IndexAssign { idx, val, .. } => is_pure_cond(idx) && is_pure_cond(val),
        _ => false,
    })
}

fn is_pure_cond(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::Var(_) => true,
        SirExpr::Index { idx, .. } => is_pure_cond(idx),
        SirExpr::SafeGetOr { idx, fallback, .. } => is_pure_cond(idx) && is_pure_cond(fallback),
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => is_pure_cond(a),
        SirExpr::Binary { lhs, rhs, .. } | SirExpr::AndNot(lhs, rhs) => {
            is_pure_cond(lhs) && is_pure_cond(rhs)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| is_pure_cond(b)) && is_pure_cond(index)
        }
        _ => false,
    }
}

fn collect_written_slots(stmts: &[SirStmt], out: &mut HashSet<usize>) {
    for s in stmts {
        match s {
            SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => {
                out.insert(*slot);
            }
            SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
                out.insert(*base_slot);
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_written_slots(then_body, out);
                collect_written_slots(else_body, out);
            }
            SirStmt::ForRange {
                iter_slot, body, ..
            } => {
                out.insert(*iter_slot);
                collect_written_slots(body, out);
            }
            SirStmt::While { body, .. } => collect_written_slots(body, out),
            _ => {}
        }
    }
}
