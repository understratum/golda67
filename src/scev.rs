use std::collections::HashMap;

use crate::ast::{BinOp, Interval, SirExpr, SirFunc, SirStmt, SuperoptReport};

/// Scalar Evolution (`SCEV`) over Golda's 128-bit Refinement Lattice (`src/scev.rs`, Item #4).
///
/// Models Chains of Recurrences `{start, +, step}<loop>` across arbitrary nested loops:
/// - Computes exact trip counts (`trip_count = max(0, end - start)`),
/// - Evaluates tight closed-form intervals `[min..max]` for affine multi-dimensional subscripts
///   such as `mat[i * COLS + j]`, `buf[tile * 32 + lane]`, and `ring[(i + 1) & 63]`,
/// - Automatically promotes `SirExpr::SafeGetOr` (`get_or(arr, i * 8 + j, 0)`) into zero-branch,
///   zero-check `SirExpr::Index` (`mov rax, [rsi + rcx*8]`) whenever `SCEV(idx) ⊆ [0..len - 1]`!
#[derive(Debug, Clone)]
pub enum Scev {
    Const(i128),
    /// `{start, +, step}<loop_slot>` with exact `trip_count` (`0..trip_count - 1`)
    AddRec {
        start: i128,
        step: i128,
        max_step_idx: i128, // `trip_count - 1`
        loop_slot: usize,
    },
    Bounded(Interval),
}

impl Scev {
    pub fn interval(&self) -> Interval {
        match self {
            Scev::Const(c) => Interval::range(*c, *c),
            Scev::AddRec {
                start,
                step,
                max_step_idx,
                ..
            } => {
                let end_val = start.saturating_add(step.saturating_mul(*max_step_idx));
                Interval::range((*start).min(end_val), (*start).max(end_val))
            }
            Scev::Bounded(iv) => *iv,
        }
    }

    pub fn add(&self, rhs: &Scev) -> Scev {
        match (self, rhs) {
            (Scev::Const(a), Scev::Const(b)) => Scev::Const(a.saturating_add(*b)),
            (
                Scev::AddRec {
                    start,
                    step,
                    max_step_idx,
                    loop_slot,
                },
                Scev::Const(k),
            )
            | (
                Scev::Const(k),
                Scev::AddRec {
                    start,
                    step,
                    max_step_idx,
                    loop_slot,
                },
            ) => Scev::AddRec {
                start: start.saturating_add(*k),
                step: *step,
                max_step_idx: *max_step_idx,
                loop_slot: *loop_slot,
            },
            _ => {
                let ia = self.interval();
                let ib = rhs.interval();
                Scev::Bounded(Interval::range(
                    ia.lo.saturating_add(ib.lo),
                    ia.hi.saturating_add(ib.hi),
                ))
            }
        }
    }

    pub fn mul(&self, rhs: &Scev) -> Scev {
        match (self, rhs) {
            (Scev::Const(a), Scev::Const(b)) => Scev::Const(a.saturating_mul(*b)),
            (
                Scev::AddRec {
                    start,
                    step,
                    max_step_idx,
                    loop_slot,
                },
                Scev::Const(k),
            )
            | (
                Scev::Const(k),
                Scev::AddRec {
                    start,
                    step,
                    max_step_idx,
                    loop_slot,
                },
            ) => Scev::AddRec {
                start: start.saturating_mul(*k),
                step: step.saturating_mul(*k),
                max_step_idx: *max_step_idx,
                loop_slot: *loop_slot,
            },
            _ => {
                let ia = self.interval();
                let ib = rhs.interval();
                if ia.lo >= 0 && ib.lo >= 0 {
                    Scev::Bounded(Interval::range(
                        ia.lo.saturating_mul(ib.lo),
                        ia.hi.saturating_mul(ib.hi),
                    ))
                } else {
                    Scev::Bounded(Interval::full_i64())
                }
            }
        }
    }
}

pub fn eval_scev(expr: &SirExpr, env: &HashMap<usize, Scev>) -> Scev {
    match expr {
        SirExpr::Int(v) => Scev::Const(i128::from(*v)),
        SirExpr::Var(s) => env
            .get(s)
            .cloned()
            .unwrap_or_else(|| Scev::Bounded(Interval::full_i64())),
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => {
            let idx_s = eval_scev(index, env).mul(&Scev::Const(i128::from(*scale)));
            let with_base = match base {
                Some(b) => eval_scev(b, env).add(&idx_s),
                None => idx_s,
            };
            with_base.add(&Scev::Const(i128::from(*disp)))
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let l = eval_scev(lhs, env);
            let r = eval_scev(rhs, env);
            match op {
                BinOp::Add => l.add(&r),
                BinOp::Sub => {
                    if let Scev::Const(k) = r {
                        l.add(&Scev::Const(-k))
                    } else {
                        let il = l.interval();
                        let ir = r.interval();
                        Scev::Bounded(Interval::range(
                            il.lo.saturating_sub(ir.hi),
                            il.hi.saturating_sub(ir.lo),
                        ))
                    }
                }
                BinOp::Mul => l.mul(&r),
                BinOp::BitAnd => {
                    if let Scev::Const(mask) = r {
                        if mask >= 0 {
                            return Scev::Bounded(Interval::range(0, mask));
                        }
                    }
                    Scev::Bounded(Interval::full_i64())
                }
                _ => Scev::Bounded(Interval::full_i64()),
            }
        }
        _ => Scev::Bounded(Interval::full_i64()),
    }
}

/// Computes exact constant trip count of a `ForRange { start, end }` if statically determinable.
pub fn exact_trip_count(start: &SirExpr, end: &SirExpr, env: &HashMap<usize, Scev>) -> Option<usize> {
    let s = eval_scev(start, env).interval();
    let e = eval_scev(end, env).interval();
    if s.lo == s.hi && e.lo == e.hi {
        if e.lo <= s.lo {
            Some(0)
        } else {
            usize::try_from(e.lo - s.lo).ok()
        }
    } else {
        None
    }
}

pub fn run_scev_bounds_and_trip_pass(func: &mut SirFunc, report: &mut SuperoptReport) {
    let mut env: HashMap<usize, Scev> = HashMap::new();
    for (_, pty, slot) in &func.params {
        if pty.is_int() {
            env.insert(*slot, Scev::Bounded(pty.interval()));
        }
    }
    // Witness checkers consult only `locals`; the pass holds `&mut`
    // slices of the body, so thread a locals-only view (see trust.rs).
    let func_view = crate::trust::locals_only_view(func);
    visit_stmts(&mut func.body, &func_view, &mut env, report);
}

fn invalidate_assigned_slots(stmts: &[SirStmt], env: &mut HashMap<usize, Scev>) {
    for s in stmts {
        match s {
            SirStmt::Assign { slot, .. } | SirStmt::Let { slot, .. } => {
                env.remove(slot);
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                invalidate_assigned_slots(then_body, env);
                invalidate_assigned_slots(else_body, env);
            }
            SirStmt::ForRange {
                iter_slot, body, ..
            } => {
                env.remove(iter_slot);
                invalidate_assigned_slots(body, env);
            }
            SirStmt::While { body, .. } => {
                invalidate_assigned_slots(body, env);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases {
                    invalidate_assigned_slots(cb, env);
                }
                invalidate_assigned_slots(default_body, env);
            }
            _ => {}
        }
    }
}

fn visit_stmts(
    stmts: &mut [SirStmt],
    func_view: &SirFunc,
    env: &mut HashMap<usize, Scev>,
    report: &mut SuperoptReport,
) {
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                visit_expr(init, func_view, env, report);
                let sc = eval_scev(init, env);
                env.insert(*slot, sc);
            }
            SirStmt::Assign { slot, val } => {
                visit_expr(val, func_view, env, report);
                env.remove(slot);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                visit_expr(idx, func_view, env, report);
                visit_expr(val, func_view, env, report);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                visit_expr(e, func_view, env, report);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                visit_expr(cond, func_view, env, report);
                let mut t_env = env.clone();
                let mut e_env = env.clone();
                visit_stmts(then_body, func_view, &mut t_env, report);
                visit_stmts(else_body, func_view, &mut e_env, report);
                invalidate_assigned_slots(then_body, env);
                invalidate_assigned_slots(else_body, env);
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..            } => {
                visit_expr(start, func_view, env, report);
                visit_expr(end, func_view, env, report);
                let s_iv = eval_scev(start, env).interval();
                let e_iv = eval_scev(end, env).interval();
                let mut loop_env = env.clone();
                invalidate_assigned_slots(body, &mut loop_env);
                if let Some(tc) = exact_trip_count(start, end, env) {
                    report.scev_trip_counts += 1;
                    if tc > 0 {
                        loop_env.insert(
                            *iter_slot,
                            Scev::AddRec {
                                start: s_iv.lo,
                                step: 1,
                                max_step_idx: (tc - 1) as i128,
                                loop_slot: *iter_slot,
                            },
                        );
                    }
                } else if s_iv.lo < e_iv.hi && e_iv.hi < Interval::MAX_I64 {
                    loop_env.insert(
                        *iter_slot,
                        Scev::Bounded(Interval::range(s_iv.lo, e_iv.hi - 1)),
                    );
                }
                visit_stmts(body, func_view, &mut loop_env, report);
                env.remove(iter_slot);
                invalidate_assigned_slots(body, env);
            }
            SirStmt::While { cond, body } => {
                invalidate_assigned_slots(body, env);
                visit_expr(cond, func_view, env, report);
                let mut w_env = env.clone();
                visit_stmts(body, func_view, &mut w_env, report);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                visit_expr(scrut, func_view, env, report);
                for (_, cb) in cases.iter_mut() {
                    let mut c_env = env.clone();
                    visit_stmts(cb, func_view, &mut c_env, report);
                    invalidate_assigned_slots(cb, env);
                }
                let mut d_env = env.clone();
                visit_stmts(default_body, func_view, &mut d_env, report);
                invalidate_assigned_slots(default_body, env);
            }
            _ => {}
        }
    }
}

fn visit_expr(expr: &mut SirExpr, func_view: &SirFunc, env: &HashMap<usize, Scev>, report: &mut SuperoptReport) {
    match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => visit_expr(a, func_view, env, report),
        SirExpr::Binary {
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
            ..
        } => {
            visit_expr(lhs, func_view, env, report);
            visit_expr(rhs, func_view, env, report);
            *lhs_iv = eval_scev(lhs, env).interval();
            *rhs_iv = eval_scev(rhs, env).interval();
        }
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => {
            visit_expr(idx, func_view, env, report);
            visit_expr(fallback, func_view, env, report);
            let idx_iv = eval_scev(idx, env).interval();
            if idx_iv.lo >= 0 && idx_iv.hi < (*len as i128) {
                // P7 witness gate: SCEV's interval proof upgrades
                // `SafeGetOr` to a zero-check `Index`, but the P7 checker
                // independently requires the fallback to be droppable and
                // its own `prove_in_range` to discharge the bound against
                // the array's actual length. Under Certified a deny keeps
                // the checked form; under Legacy the elimination applies
                // as before and the deny is recorded by admit_rewrite.
                let witness = crate::trust::RewriteWitness {
                    rule: crate::trust::RewriteRule::BoundsCheckElimination
                        .name()
                        .to_string(),
                    before: SirExpr::SafeGetOr {
                        base_slot: *base_slot,
                        len: *len,
                        idx: idx.clone(),
                        fallback: fallback.clone(),
                    },
                    after: SirExpr::Index {
                        base_slot: *base_slot,
                        idx: idx.clone(),
                        elem_size: 8,
                    },
                };
                if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
                    // SCEV proved 2D/affine index is ALWAYS in `[0..len - 1]`!
                    // Upgrade `SafeGetOr` to zero-check `SirExpr::Index`!
                    let taken_idx = std::mem::replace(idx.as_mut(), SirExpr::Int(0));
                    *expr = SirExpr::Index {
                        base_slot: *base_slot,
                        idx: Box::new(taken_idx),
                        elem_size: 8,
                    };
                    report.scev_bounds_proven += 1;
                    report.bounds_checks_eliminated_by_proof += 1;
                    report.estimated_cycles_saved += 16;
                    report.notes.push(
                        "SCEV bounds proof: eliminated runtime bounds check on affine/nested array index"
                            .to_string(),
                    );
                }
            }
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            visit_expr(cond, func_view, env, report);
            visit_expr(then_val, func_view, env, report);
            visit_expr(else_val, func_view, env, report);
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                visit_expr(a, func_view, env, report);
            }
        }
        _ => {}
    }
}
