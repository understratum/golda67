//! Phase-5: across-await superoptimizer.
//!
//! `.await` on a scheduler-backed future (`sched.spawn`, `io.io_future`,
//! `io.irq_future`) lowers to a call to `__rt_sched_value`, which reads the
//! resolved value out of the BSS task table. When the future was spawned with
//! *constant* `(ready_after, value)` arguments and has been driven to
//! readiness, that round-trip is pure overhead: the resolved value is already
//! known at compile time.
//!
//! This pass walks SIR statements in order, tracking — for each local slot
//! bound to a `sched_spawn(ready_after, value)` with constant args — the
//! `(value, ready_after)` pair and whether the task has been driven to
//! readiness:
//!
//!   - `sched_run()` marks every tracked task ready (it round-robin polls all
//!     pending tasks until stable, so every task reaches `ready_after`).
//!   - `sched_poll(&f)` marks `f` ready when `ready_after <= 1` (the first
//!     poll increments `poll_count` to 1, which satisfies any `ready_after <= 1`).
//!   - `.await f` on a ready task folds to its constant `value`.
//!   - `sched_value(&f)` folds to `value` **only when the task is tracked as
//!     ready**. Otherwise the call is left intact: `select2`/`select3`/`io_poll`
//!     poll their task arguments internally, changing readiness, so the value
//!     is not statically known for an untracked task.
//!   - `sched_poll(&f)` on a ready (or about-to-be-ready) task folds to `1`.
//!
//! Control-flow joins (`if`/`while`/`for`/`cfg`) are handled conservatively:
//! each branch is processed against a clone of the incoming environment, and
//! any slot written or consumed inside a branch is killed from the outer
//! environment after the join (its post-join state is unknowable).

use std::collections::HashSet;

use crate::ast::{BinOp, SirExpr, SirFunc, SirStmt, SuperoptReport, UnaryOp};
use crate::stdlib::StdFn;

/// Entry point: fold across-await optimizations in `func`.
pub fn run_across_await(func: &mut SirFunc, report: &mut SuperoptReport) {
    let body = std::mem::take(&mut func.body);
    let mut env = Env::default();
    let new_body = fold_stmts(body, &mut env, report);
    func.body = new_body;
}

/// Per-function tracking environment.
#[derive(Default, Clone)]
struct Env {
    /// slot -> (value, ready_after, ready): scheduler futures spawned with
    /// constant args and their readiness state.
    spawns: std::collections::HashMap<usize, (i64, i64, bool)>,
    /// slot -> constant i64 value (for propagating `sched_spawn` args).
    consts: std::collections::HashMap<usize, i64>,
}

fn fold_stmts(stmts: Vec<SirStmt>, env: &mut Env, report: &mut SuperoptReport) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                // Phase-5: fold `let x = f.await` where `f` is a provably-ready
                // scheduler future. The `Await` node consumes the linear future,
                // so emit a `SchedFree` consume to preserve the lifetime, then
                // bind the statically-known constant value.
                if let SirExpr::Await { future_slot } = &init {
                    if let Some((value, _, ready)) = env.spawns.get(future_slot) {
                        if *ready {
                            let f = *future_slot;
                            let v = *value;
                            env.spawns.remove(&f);
                            env.consts.insert(slot, v);
                            report.await_folds += 1;
                            report.estimated_cycles_saved += 8;
                            out.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SchedFree,
                                args: vec![SirExpr::Var(f)],
                            }));
                            out.push(SirStmt::Let {
                                slot,
                                init: SirExpr::Int(v),
                            });
                            continue;
                        }
                    }
                }
                let folded = fold_expr(init, env, report);
                match &folded {
                    SirExpr::StdCall {
                        func: StdFn::SchedSpawn,
                        args,
                    } if args.len() == 2 => {
                        if let (Some(ra), Some(v)) =
                            (eval_const(&args[0], env), eval_const(&args[1], env))
                        {
                            env.spawns.insert(slot, (v, ra, false));
                            env.consts.remove(&slot);
                            out.push(SirStmt::Let { slot, init: folded });
                            continue;
                        }
                        env.spawns.remove(&slot);
                    }
                    SirExpr::Int(c) => {
                        env.consts.insert(slot, *c);
                        env.spawns.remove(&slot);
                    }
                    _ => {
                        env.spawns.remove(&slot);
                        env.consts.remove(&slot);
                    }
                }
                out.push(SirStmt::Let { slot, init: folded });
            }
            SirStmt::Assign { slot, val } => {
                if let SirExpr::Await { future_slot } = &val {
                    if let Some((value, _, ready)) = env.spawns.get(future_slot) {
                        if *ready {
                            let f = *future_slot;
                            let v = *value;
                            env.spawns.remove(&f);
                            env.consts.insert(slot, v);
                            report.await_folds += 1;
                            report.estimated_cycles_saved += 8;
                            out.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SchedFree,
                                args: vec![SirExpr::Var(f)],
                            }));
                            out.push(SirStmt::Assign {
                                slot,
                                val: SirExpr::Int(v),
                            });
                            continue;
                        }
                    }
                }
                let folded = fold_expr(val, env, report);
                match &folded {
                    SirExpr::Int(c) => {
                        env.consts.insert(slot, *c);
                    }
                    _ => {
                        env.consts.remove(&slot);
                    }
                }
                env.spawns.remove(&slot);
                out.push(SirStmt::Assign { slot, val: folded });
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                env.spawns.remove(&base_slot);
                env.consts.remove(&base_slot);
                out.push(SirStmt::IndexAssign {
                    base_slot,
                    idx: fold_expr(idx, env, report),
                    val: fold_expr(val, env, report),
                });
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                env.spawns.remove(&base_slot);
                env.consts.remove(&base_slot);
                out.push(SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val: fold_expr(val, env, report),
                });
            }
            SirStmt::Expr(e) => {
                if let SirExpr::Await { future_slot } = &e {
                    if let Some((value, _, ready)) = env.spawns.get(future_slot) {
                        if *ready {
                            let f = *future_slot;
                            let v = *value;
                            env.spawns.remove(&f);
                            report.await_folds += 1;
                            report.estimated_cycles_saved += 8;
                            out.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SchedFree,
                                args: vec![SirExpr::Var(f)],
                            }));
                            out.push(SirStmt::Expr(SirExpr::Int(v)));
                            continue;
                        }
                    }
                }
                out.push(SirStmt::Expr(fold_expr(e, env, report)));
            }
            SirStmt::Return(Some(e)) => {
                if let SirExpr::Await { future_slot } = &e {
                    if let Some((value, _, ready)) = env.spawns.get(future_slot) {
                        if *ready {
                            let f = *future_slot;
                            let v = *value;
                            env.spawns.remove(&f);
                            report.await_folds += 1;
                            report.estimated_cycles_saved += 8;
                            out.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SchedFree,
                                args: vec![SirExpr::Var(f)],
                            }));
                            out.push(SirStmt::Return(Some(SirExpr::Int(v))));
                            continue;
                        }
                    }
                }
                out.push(SirStmt::Return(Some(fold_expr(e, env, report))));
            }
            SirStmt::Return(None) => out.push(SirStmt::Return(None)),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let folded_cond = fold_expr(cond, env, report);
                let mut then_env = env.clone();
                let then_body = fold_stmts(then_body, &mut then_env, report);
                let mut else_env = env.clone();
                let else_body = fold_stmts(else_body, &mut else_env, report);
                let mut killed = touched_slots(&then_body);
                killed.extend(touched_slots(&else_body));
                env.spawns.retain(|s, _| !killed.contains(s));
                env.consts.retain(|s, _| !killed.contains(s));
                out.push(SirStmt::If {
                    cond: folded_cond,
                    then_body,
                    else_body,
                });
            }
            SirStmt::While { cond, body } => {
                let folded_cond = fold_expr(cond, env, report);
                let mut body_env = env.clone();
                let body = fold_stmts(body, &mut body_env, report);
                let killed = touched_slots(&body);
                env.spawns.retain(|s, _| !killed.contains(s));
                env.consts.retain(|s, _| !killed.contains(s));
                out.push(SirStmt::While {
                    cond: folded_cond,
                    body,
                });
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let folded_start = fold_expr(start, env, report);
                let folded_end = fold_expr(end, env, report);
                let mut body_env = env.clone();
                let body = fold_stmts(body, &mut body_env, report);
                let killed = touched_slots(&body);
                env.spawns.retain(|s, _| !killed.contains(s));
                env.consts.retain(|s, _| !killed.contains(s));
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start: folded_start,
                    end: folded_end,
                    body,
                    is_parallel,
                });
            }
            SirStmt::CfgGraph { entry, blocks } => {
                let mut new_blocks = Vec::with_capacity(blocks.len());
                let mut all_killed = HashSet::new();
                for b in blocks {
                    let mut b_env = env.clone();
                    let stmts = fold_stmts(b.stmts, &mut b_env, report);
                    all_killed.extend(touched_slots(&stmts));
                    let term = match b.term {
                        crate::ast::SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => crate::ast::SirCfgTerm::Branch {
                            cond: fold_expr(cond, env, report),
                            then_bb,
                            else_bb,
                        },
                        crate::ast::SirCfgTerm::Return(Some(e)) => {
                            crate::ast::SirCfgTerm::Return(Some(fold_expr(e, env, report)))
                        }
                        other => other,
                    };
                    new_blocks.push(crate::ast::SirCfgBlock {
                        id: b.id,
                        stmts,
                        term,
                    });
                }
                env.spawns.retain(|s, _| !all_killed.contains(s));
                env.consts.retain(|s, _| !all_killed.contains(s));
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

fn fold_expr(e: SirExpr, env: &mut Env, report: &mut SuperoptReport) -> SirExpr {
    match e {
        SirExpr::StdCall { func, args } => {
            let folded_args: Vec<SirExpr> =
                args.into_iter().map(|a| fold_expr(a, env, report)).collect();
            match func {
                StdFn::SchedRun => {
                    for (_, (_, _, ready)) in env.spawns.iter_mut() {
                        *ready = true;
                    }
                    SirExpr::StdCall {
                        func,
                        args: folded_args,
                    }
                }
                StdFn::SchedPoll if folded_args.len() == 1 => {
                    if let Some(f) = borrowed_slot(&folded_args[0]) {
                        let makes_ready = env
                            .spawns
                            .get(&f)
                            .map_or(false, |(_, ra, ready)| *ready || *ra <= 1);
                        if makes_ready {
                            if let Some((_, _, r)) = env.spawns.get_mut(&f) {
                                *r = true;
                            }
                            report.await_folds += 1;
                            report.estimated_cycles_saved += 4;
                            return SirExpr::Int(1);
                        }
                    }
                    SirExpr::StdCall {
                        func,
                        args: folded_args,
                    }
                }
                StdFn::SchedValue if folded_args.len() == 1 => {
                    // Only fold when the task is *definitely* ready. When it is
                    // not tracked as ready, `select2`/`select3`/`io_poll` may
                    // have polled it internally (changing its state), so the
                    // runtime value is unknown — leave the call in place.
                    if let Some(f) = borrowed_slot(&folded_args[0]) {
                        if let Some((value, _, ready)) = env.spawns.get(&f) {
                            if *ready {
                                report.await_folds += 1;
                                report.estimated_cycles_saved += 4;
                                return SirExpr::Int(*value);
                            }
                        }
                    }
                    SirExpr::StdCall {
                        func,
                        args: folded_args,
                    }
                }
                StdFn::SchedFree => {
                    if let Some(SirExpr::Var(f)) = folded_args.first() {
                        env.spawns.remove(f);
                    }
                    SirExpr::StdCall {
                        func,
                        args: folded_args,
                    }
                }
                StdFn::SchedCancel => {
                    if let Some(SirExpr::Var(f)) = folded_args.first() {
                        env.spawns.remove(f);
                    }
                    SirExpr::StdCall {
                        func,
                        args: folded_args,
                    }
                }
                _ => SirExpr::StdCall {
                    func,
                    args: folded_args,
                },
            }
        }
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| fold_expr(a, env, report)).collect(),
        },
        SirExpr::Unary { op, expr } => SirExpr::Unary {
            op,
            expr: Box::new(fold_expr(*expr, env, report)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op,
            lhs: Box::new(fold_expr(*lhs, env, report)),
            rhs: Box::new(fold_expr(*rhs, env, report)),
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
            lhs: Box::new(fold_expr(*lhs, env, report)),
            rhs: Box::new(fold_expr(*rhs, env, report)),
            fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(fold_expr(*a, env, report)),
            b: Box::new(fold_expr(*b, env, report)),
            c: Box::new(fold_expr(*c, env, report)),
        },
        SirExpr::RuntimeDivMagic {
            dividend,
            divisor,
            mul_slot,
            shift_slot,
        } => SirExpr::RuntimeDivMagic {
            dividend: Box::new(fold_expr(*dividend, env, report)),
            divisor: Box::new(fold_expr(*divisor, env, report)),
            mul_slot,
            shift_slot,
        },
        SirExpr::Popcnt(x) => SirExpr::Popcnt(Box::new(fold_expr(*x, env, report))),
        SirExpr::Tzcnt(x) => SirExpr::Tzcnt(Box::new(fold_expr(*x, env, report))),
        SirExpr::Lzcnt(x) => SirExpr::Lzcnt(Box::new(fold_expr(*x, env, report))),
        SirExpr::Bswap(x) => SirExpr::Bswap(Box::new(fold_expr(*x, env, report))),
        SirExpr::Blsr(x) => SirExpr::Blsr(Box::new(fold_expr(*x, env, report))),
        SirExpr::Blsi(x) => SirExpr::Blsi(Box::new(fold_expr(*x, env, report))),
        SirExpr::Abs(x) => SirExpr::Abs(Box::new(fold_expr(*x, env, report))),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
        ),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
        ),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(fold_expr(*a, env, report)),
            Box::new(fold_expr(*b, env, report)),
            Box::new(fold_expr(*c, env, report)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(fold_expr(*cond, env, report)),
            then_val: Box::new(fold_expr(*then_val, env, report)),
            else_val: Box::new(fold_expr(*else_val, env, report)),
        },
        SirExpr::ClosedFormLinearSum {
            start,
            end,
            coeff_a,
            coeff_b,
        } => SirExpr::ClosedFormLinearSum {
            start: Box::new(fold_expr(*start, env, report)),
            end: Box::new(fold_expr(*end, env, report)),
            coeff_a,
            coeff_b,
        },
        SirExpr::ClosedFormSquareSum { end } => SirExpr::ClosedFormSquareSum {
            end: Box::new(fold_expr(*end, env, report)),
        },
        SirExpr::ClosedFormXorZeroToN { end } => SirExpr::ClosedFormXorZeroToN {
            end: Box::new(fold_expr(*end, env, report)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.map(|b| Box::new(fold_expr(*b, env, report))),
            index: Box::new(fold_expr(*index, env, report)),
            scale,
            disp,
        },
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot,
            idx: Box::new(fold_expr(*idx, env, report)),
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
            idx: Box::new(fold_expr(*idx, env, report)),
            fallback: Box::new(fold_expr(*fallback, env, report)),
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot,
            elems: elems.into_iter().map(|x| fold_expr(x, env, report)).collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot,
            val: Box::new(fold_expr(*val, env, report)),
            len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot,
            fields: fields.into_iter().map(|x| fold_expr(x, env, report)).collect(),
        },
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        },
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            op,
            body_expr,
        } => SirExpr::ParReduce {
            iter_slot,
            start: Box::new(fold_expr(*start, env, report)),
            end: Box::new(fold_expr(*end, env, report)),
            init: Box::new(fold_expr(*init, env, report)),
            op,
            body_expr: Box::new(fold_expr(*body_expr, env, report)),
        },
        SirExpr::Await { .. } => e,
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) | SirExpr::Var(_) => e,
    }
}

/// Extract the borrowed slot from a `&f` argument (`SharedBorrow(Var(f))`),
/// also accepting a bare `Var(f)` for robustness.
fn borrowed_slot(arg: &SirExpr) -> Option<usize> {
    match arg {
        SirExpr::StdCall {
            func: StdFn::SharedBorrow,
            args,
        } => match args.first() {
            Some(SirExpr::Var(s)) => Some(*s),
            _ => None,
        },
        SirExpr::Var(s) => Some(*s),
        _ => None,
    }
}

/// Evaluate an expression to a constant `i64` using the tracked constants.
fn eval_const(e: &SirExpr, env: &Env) -> Option<i64> {
    match e {
        SirExpr::Int(v) => Some(*v),
        SirExpr::Var(s) => env.consts.get(s).copied(),
        SirExpr::Unary { op, expr } => {
            let v = eval_const(expr, env)?;
            Some(match op {
                UnaryOp::Neg => v.wrapping_neg(),
                UnaryOp::BitNot => !v,
                UnaryOp::Not => (v != 0) as i64,
            })
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let a = eval_const(lhs, env)?;
            let b = eval_const(rhs, env)?;
            Some(match op {
                BinOp::Add => a.wrapping_add(b),
                BinOp::Sub => a.wrapping_sub(b),
                BinOp::Mul => a.wrapping_mul(b),
                BinOp::BitXor => a ^ b,
                BinOp::BitAnd => a & b,
                BinOp::BitOr => a | b,
                BinOp::Shl => a.wrapping_shl(b as u32),
                BinOp::Shr => a.wrapping_shr(b as u32),
                _ => return None,
            })
        }
        _ => None,
    }
}

/// Slots written or consumed inside a statement list — these invalidate
/// tracked environment facts after a control-flow join.
fn touched_slots(stmts: &[SirStmt]) -> HashSet<usize> {
    let mut s = HashSet::new();
    for st in stmts {
        match st {
            SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => {
                s.insert(*slot);
            }
            SirStmt::IndexAssign { base_slot, .. }
            | SirStmt::FieldAssign { base_slot, .. } => {
                s.insert(*base_slot);
            }
            SirStmt::Expr(SirExpr::StdCall { func, args }) => {
                if matches!(func, StdFn::SchedFree | StdFn::SchedCancel) {
                    for a in args {
                        if let SirExpr::Var(slot) = a {
                            s.insert(*slot);
                        }
                    }
                }
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                s.extend(touched_slots(then_body));
                s.extend(touched_slots(else_body));
            }
            SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => {
                s.extend(touched_slots(body));
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    s.extend(touched_slots(&b.stmts));
                }
            }
            _ => {}
        }
    }
    s
}
