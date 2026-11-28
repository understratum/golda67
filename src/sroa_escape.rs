use std::collections::{HashMap, HashSet};

use crate::ast::{LocalSlot, SirExpr, SirFunc, SirStmt, StructDef, SuperoptReport, Type};
use crate::stdlib::StdFn;

/// Escape Analysis + SROA (Scalar Replacement of Aggregates) + Stack Promotion (`src/sroa_escape.rs`, Items #9 & #21).
///
/// 1. **Escape Analysis**: determines whether local `struct` aggregates or `OwnedBuf` buffers
///    escape the current function (`NoEscape` vs `Escapes` via `return` or whole-value `Call`).
/// 2. **SROA**: any `NoEscape` scalar-field `struct` (`let mut v = new Vec2 { x: 1, y: 2 }`) is
///    shattered into independent scalar register slots (`v$0`, `v$1`), turning every `FieldLoad`
///    and `FieldAssign` into pure zero-memory register operations!
/// 3. **Small `OwnedBuf` Stack Promotion**: if `let b = alloc_buf(N)` has constant `N <= 64` and
///    `NoEscape`, replaces heap `mmap`/arena allocation + `free_buf` with a zero-syscall stack array!
pub fn run_escape_and_sroa(
    func: &mut SirFunc,
    structs: &[StructDef],
    report: &mut SuperoptReport,
) {
    // 1. Identify struct locals that DO NOT escape as whole values (`Return(Var(s))`, `Call(..., Var(s))`, `Assign` of whole struct)
    let mut escaping_slots = HashSet::new();
    find_escaping_struct_slots(&func.body, &func.locals, &mut escaping_slots);
    for (_, _, pslot) in &func.params {
        escaping_slots.insert(*pslot);
    }

    // Map `struct_slot -> Vec<scalar_field_slot>` for eligible scalar-field structs
    let mut sroa_map: HashMap<usize, Vec<usize>> = HashMap::new();
    let orig_local_count = func.locals.len();
    for slot in 0..orig_local_count {
        if escaping_slots.contains(&slot) {
            continue;
        }
        let Type::Struct(ref sname) = func.locals[slot].ty.clone() else {
            continue;
        };
        let Some(sdef) = structs.iter().find(|d| d.name == *sname) else {
            continue;
        };
        // Scalarizable if all fields are 1-qword scalar types (`int`, `float`, `bool`, `enum`)
        if sdef.fields.is_empty()
            || !sdef.fields.iter().all(|(_, fty)| {
                matches!(
                    fty,
                    Type::Int(_) | Type::Float(_) | Type::Bool | Type::Enum(_)
                )
            })
        {
            continue;
        }

        let base_name = func.locals[slot].name.clone();
        let mut field_slots = Vec::with_capacity(sdef.fields.len());
        for (fname, fty) in &sdef.fields {
            let fslot = func.locals.len();
            func.locals.push(LocalSlot {
                name: format!("{base_name}${fname}"),
                ty: fty.clone(),
                qword_count: 1,
            });
            field_slots.push(fslot);
        }
        // Shrink original aggregate slot so stack allocator doesn't waste frame bytes!
        func.locals[slot].qword_count = 0;
        sroa_map.insert(slot, field_slots);
    }

    if !sroa_map.is_empty() {
        let mut body = std::mem::take(&mut func.body);
        body = rewrite_sroa_stmts(body, &sroa_map);
        func.body = body;
        report.sroa_scalarized_aggregates += sroa_map.len();
        report.estimated_cycles_saved += (sroa_map.len() as u64) * 24;
        report.notes.push(format!(
            "SROA + Escape Analysis: scalarized {} non-escaping struct aggregate(s) into pure CPU registers",
            sroa_map.len()
        ));
    }

    // 2. Stack Promotion of small constant-size non-escaping `OwnedBuf` (`alloc_buf(N)` for `1 <= N <= 64`)
    promote_non_escaping_small_bufs(func, report);
}

fn find_escaping_struct_slots(
    stmts: &[SirStmt],
    locals: &[LocalSlot],
    escaping: &mut HashSet<usize>,
) {
    fn check_expr(e: &SirExpr, locals: &[LocalSlot], escaping: &mut HashSet<usize>) {
        match e {
            SirExpr::Var(s) => {
                if matches!(locals[*s].ty, Type::Struct(_)) {
                    escaping.insert(*s);
                }
            }
            SirExpr::FieldLoad { .. } => {
                // `FieldLoad` accesses a scalar field, NOT escaping the whole struct!
            }
            SirExpr::StructLit { fields, .. } => {
                for f in fields {
                    check_expr(f, locals, escaping);
                }
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a) => check_expr(a, locals, escaping),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => {
                check_expr(lhs, locals, escaping);
                check_expr(rhs, locals, escaping);
            }
            SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
                for a in args {
                    check_expr(a, locals, escaping);
                }
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                check_expr(cond, locals, escaping);
                check_expr(then_val, locals, escaping);
                check_expr(else_val, locals, escaping);
            }
            SirExpr::Index { idx, .. } => check_expr(idx, locals, escaping),
            _ => {}
        }
    }

    for s in stmts {
        match s {
            SirStmt::Let { slot, init } => {
                if matches!(locals[*slot].ty, Type::Struct(_))
                    && !matches!(init, SirExpr::StructLit { .. })
                {
                    escaping.insert(*slot);
                }
                check_expr(init, locals, escaping);
            }
            SirStmt::Assign { slot, val } => {
                if matches!(locals[*slot].ty, Type::Struct(_)) {
                    escaping.insert(*slot);
                }
                check_expr(val, locals, escaping);
            }
            SirStmt::FieldAssign { val, .. } => check_expr(val, locals, escaping),
            SirStmt::IndexAssign { idx, val, .. } => {
                check_expr(idx, locals, escaping);
                check_expr(val, locals, escaping);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => check_expr(e, locals, escaping),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                check_expr(cond, locals, escaping);
                find_escaping_struct_slots(then_body, locals, escaping);
                find_escaping_struct_slots(else_body, locals, escaping);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                check_expr(start, locals, escaping);
                check_expr(end, locals, escaping);
                find_escaping_struct_slots(body, locals, escaping);
            }
            SirStmt::While { cond, body } => {
                check_expr(cond, locals, escaping);
                find_escaping_struct_slots(body, locals, escaping);
            }
            _ => {}
        }
    }
}

fn rewrite_sroa_expr(expr: SirExpr, map: &HashMap<usize, Vec<usize>>) -> SirExpr {
    match expr {
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => {
            if let Some(fslots) = map.get(&base_slot) {
                if let Some(&fslot) = fslots.get(offset_slots) {
                    return SirExpr::Var(fslot);
                }
            }
            SirExpr::FieldLoad {
                base_slot,
                offset_slots,
            }
        }
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op,
            expr: Box::new(rewrite_sroa_expr(*a, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op,
            lhs: Box::new(rewrite_sroa_expr(*lhs, map)),
            rhs: Box::new(rewrite_sroa_expr(*rhs, map)),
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
            lhs: Box::new(rewrite_sroa_expr(*lhs, map)),
            rhs: Box::new(rewrite_sroa_expr(*rhs, map)),
            fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(rewrite_sroa_expr(*a, map)),
            b: Box::new(rewrite_sroa_expr(*b, map)),
            c: Box::new(rewrite_sroa_expr(*c, map)),
        },
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(rewrite_sroa_expr(*a, map)),
            Box::new(rewrite_sroa_expr(*b, map)),
        ),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(rewrite_sroa_expr(*a, map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(rewrite_sroa_expr(*a, map))),
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(rewrite_sroa_expr(*a, map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(rewrite_sroa_expr(*a, map))),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(rewrite_sroa_expr(*a, map)),
            Box::new(rewrite_sroa_expr(*b, map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(rewrite_sroa_expr(*a, map)),
            Box::new(rewrite_sroa_expr(*b, map)),
        ),
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.map(|b| Box::new(rewrite_sroa_expr(*b, map))),
            index: Box::new(rewrite_sroa_expr(*index, map)),
            scale,
            disp,
        },
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(rewrite_sroa_expr(*cond, map)),
            then_val: Box::new(rewrite_sroa_expr(*then_val, map)),
            else_val: Box::new(rewrite_sroa_expr(*else_val, map)),
        },
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot,
            idx: Box::new(rewrite_sroa_expr(*idx, map)),
            elem_size,
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| rewrite_sroa_expr(a, map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args.into_iter().map(|a| rewrite_sroa_expr(a, map)).collect(),
        },
        other => other,
    }
}

fn rewrite_sroa_stmts(stmts: Vec<SirStmt>, map: &HashMap<usize, Vec<usize>>) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts {
        match s {
            SirStmt::Let {
                slot,
                init: SirExpr::StructLit { fields, .. },
            } if map.contains_key(&slot) => {
                let fslots = &map[&slot];
                for (fslot, fexpr) in fslots.iter().zip(fields.into_iter()) {
                    out.push(SirStmt::Let {
                        slot: *fslot,
                        init: rewrite_sroa_expr(fexpr, map),
                    });
                }
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } if map.contains_key(&base_slot) => {
                let fslot = map[&base_slot][offset_slots];
                out.push(SirStmt::Assign {
                    slot: fslot,
                    val: rewrite_sroa_expr(val, map),
                });
            }
            SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                slot,
                init: rewrite_sroa_expr(init, map),
            }),
            SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                slot,
                val: rewrite_sroa_expr(val, map),
            }),
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => out.push(SirStmt::IndexAssign {
                base_slot,
                idx: rewrite_sroa_expr(idx, map),
                val: rewrite_sroa_expr(val, map),
            }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(rewrite_sroa_expr(e, map))),
            SirStmt::Return(Some(e)) => out.push(SirStmt::Return(Some(rewrite_sroa_expr(e, map)))),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond: rewrite_sroa_expr(cond, map),
                then_body: rewrite_sroa_stmts(then_body, map),
                else_body: rewrite_sroa_stmts(else_body, map),
            }),
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start: rewrite_sroa_expr(start, map),
                end: rewrite_sroa_expr(end, map),
                body: rewrite_sroa_stmts(body, map),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond: rewrite_sroa_expr(cond, map),
                body: rewrite_sroa_stmts(body, map),
            }),
            other => out.push(other),
        }
    }
    out
}

fn promote_non_escaping_small_bufs(func: &mut SirFunc, report: &mut SuperoptReport) {
    // Detect `let b = alloc_buf(N)` (`1 <= N <= 64`) where `b` is only used in `buf_write`, `buf_read`, `buf_len`, `free_buf` at top level!
    let mut candidate_sizes: HashMap<usize, usize> = HashMap::new();
    for st in &func.body {
        if let SirStmt::Let {
            slot,
            init:
                SirExpr::StdCall {
                    func: StdFn::AllocBuf,
                    args,
                },
        } = st
        {
            if args.len() == 1 {
                if let SirExpr::Int(n) = args[0] {
                    if (1..=64).contains(&n) {
                        candidate_sizes.insert(*slot, n as usize);
                    }
                }
            }
        }
    }
    if candidate_sizes.is_empty() {
        return;
    }

    // Verify `b` never escapes into user calls or returns or reassigned
    for (&bslot, &len) in &candidate_sizes {
        if !buf_is_strictly_local(&func.body, bslot) {
            continue;
        }
        let arr_slot = func.locals.len();
        func.locals.push(LocalSlot {
            name: format!("__stack_buf_{bslot}"),
            ty: Type::Array(Box::new(Type::int()), len),
            qword_count: len,
        });
        func.locals[bslot].qword_count = 0;
        let body = std::mem::take(&mut func.body);
        func.body = rewrite_promoted_buf(body, bslot, arr_slot, len);
        report.escape_stack_promotions += 1;
        report.estimated_cycles_saved += 350; // Eliminated mmap/arena + bounds metadata!
        report.notes.push(format!(
            "Escape Analysis: stack-promoted non-escaping `OwnedBuf` (len={len}) with 0 heap overhead"
        ));
    }
}

fn buf_is_strictly_local(stmts: &[SirStmt], bslot: usize) -> bool {
    fn ok_expr(e: &SirExpr, bslot: usize) -> bool {
        match e {
            SirExpr::Var(s) => *s != bslot,
            SirExpr::StdCall {
                func: StdFn::AllocBuf,
                ..
            } => true,
            SirExpr::StdCall {
                func: StdFn::BufLen,
                args,
            } if args.len() == 1 && matches!(args[0], SirExpr::Var(s) if s == bslot) => true,
            SirExpr::StdCall {
                func: StdFn::BufRead,
                args,
            } if args.len() == 2 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                ok_expr(&args[1], bslot)
            }
            SirExpr::StdCall {
                func: StdFn::BufWrite,
                args,
            } if args.len() == 3 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                ok_expr(&args[1], bslot) && ok_expr(&args[2], bslot)
            }
            SirExpr::StdCall {
                func: StdFn::FreeBuf,
                args,
            } if args.len() == 1 && matches!(args[0], SirExpr::Var(s) if s == bslot) => true,
            SirExpr::Binary { lhs, rhs, .. } => ok_expr(lhs, bslot) && ok_expr(rhs, bslot),
            SirExpr::Unary { expr: a, .. } => ok_expr(a, bslot),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => ok_expr(cond, bslot) && ok_expr(then_val, bslot) && ok_expr(else_val, bslot),
            SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
                args.iter().all(|a| ok_expr(a, bslot))
            }
            _ => true,
        }
    }

    stmts.iter().all(|s| match s {
        SirStmt::Let { slot, init } => {
            if *slot == bslot {
                matches!(
                    init,
                    SirExpr::StdCall {
                        func: StdFn::AllocBuf,
                        ..
                    }
                )
            } else {
                ok_expr(init, bslot)
            }
        }
        SirStmt::Assign { slot, val } => *slot != bslot && ok_expr(val, bslot),
        SirStmt::Expr(e) | SirStmt::Return(Some(e)) => ok_expr(e, bslot),
        SirStmt::IndexAssign { idx, val, .. } => ok_expr(idx, bslot) && ok_expr(val, bslot),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            ok_expr(cond, bslot)
                && buf_is_strictly_local(then_body, bslot)
                && buf_is_strictly_local(else_body, bslot)
        }
        SirStmt::ForRange {
            start, end, body, ..
        } => ok_expr(start, bslot) && ok_expr(end, bslot) && buf_is_strictly_local(body, bslot),
        SirStmt::While { cond, body } => ok_expr(cond, bslot) && buf_is_strictly_local(body, bslot),
        _ => true,
    })
}

fn rewrite_promoted_buf(
    stmts: Vec<SirStmt>,
    bslot: usize,
    arr_slot: usize,
    len: usize,
) -> Vec<SirStmt> {
    fn rw_e(e: SirExpr, bslot: usize, arr_slot: usize, len: usize) -> SirExpr {
        match e {
            SirExpr::StdCall {
                func: StdFn::BufLen,
                ref args,
            } if args.len() == 1 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                SirExpr::Int(len as i64)
            }
            SirExpr::StdCall {
                func: StdFn::BufRead,
                mut args,
            } if args.len() == 2 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                let idx = rw_e(args.pop().unwrap(), bslot, arr_slot, len);
                SirExpr::SafeGetOr {
                    base_slot: arr_slot,
                    len,
                    idx: Box::new(idx),
                    fallback: Box::new(SirExpr::Int(0)),
                }
            }
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                lhs_iv,
                rhs_iv,
            } => SirExpr::Binary {
                op,
                lhs: Box::new(rw_e(*lhs, bslot, arr_slot, len)),
                rhs: Box::new(rw_e(*rhs, bslot, arr_slot, len)),
                lhs_iv,
                rhs_iv,
            },
            SirExpr::Unary { op, expr: a } => SirExpr::Unary {
                op,
                expr: Box::new(rw_e(*a, bslot, arr_slot, len)),
            },
            SirExpr::Call { func_name, args } => SirExpr::Call {
                func_name,
                args: args
                    .into_iter()
                    .map(|a| rw_e(a, bslot, arr_slot, len))
                    .collect(),
            },
            SirExpr::StdCall { func, args } => SirExpr::StdCall {
                func,
                args: args
                    .into_iter()
                    .map(|a| rw_e(a, bslot, arr_slot, len))
                    .collect(),
            },
            other => other,
        }
    }

    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Let { slot, .. } if slot == bslot => {
                out.push(SirStmt::Let {
                    slot: arr_slot,
                    init: SirExpr::ArrayRepeat {
                        slot: arr_slot,
                        val: Box::new(SirExpr::Int(0)),
                        len,
                    },
                });
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::FreeBuf,
                ref args,
            }) if args.len() == 1 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                // Elided! Stack frame automatically reclaims stack-promoted buffer!
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::BufWrite,
                mut args,
            }) if args.len() == 3 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                let val = rw_e(args.pop().unwrap(), bslot, arr_slot, len);
                let idx = rw_e(args.pop().unwrap(), bslot, arr_slot, len);
                // Bounds-safe guarded write (matching `buf_write` semantics: ignore if out-of-bounds)
                let cond = SirExpr::Binary {
                    op: crate::ast::BinOp::And,
                    lhs: Box::new(SirExpr::Binary {
                        op: crate::ast::BinOp::Ge,
                        lhs: Box::new(idx.clone()),
                        rhs: Box::new(SirExpr::Int(0)),
                        lhs_iv: crate::ast::Interval::full_i64(),
                        rhs_iv: crate::ast::Interval::exact(0),
                    }),
                    rhs: Box::new(SirExpr::Binary {
                        op: crate::ast::BinOp::Lt,
                        lhs: Box::new(idx.clone()),
                        rhs: Box::new(SirExpr::Int(len as i64)),
                        lhs_iv: crate::ast::Interval::full_i64(),
                        rhs_iv: crate::ast::Interval::exact(len as i64),
                    }),
                    lhs_iv: crate::ast::Interval::range(0, 1),
                    rhs_iv: crate::ast::Interval::range(0, 1),
                };
                out.push(SirStmt::If {
                    cond,
                    then_body: vec![SirStmt::IndexAssign {
                        base_slot: arr_slot,
                        idx,
                        val,
                    }],
                    else_body: Vec::new(),
                });
            }
            SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                slot,
                init: rw_e(init, bslot, arr_slot, len),
            }),
            SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                slot,
                val: rw_e(val, bslot, arr_slot, len),
            }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(rw_e(e, bslot, arr_slot, len))),
            SirStmt::Return(Some(e)) => {
                out.push(SirStmt::Return(Some(rw_e(e, bslot, arr_slot, len))))
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond: rw_e(cond, bslot, arr_slot, len),
                then_body: rewrite_promoted_buf(then_body, bslot, arr_slot, len),
                else_body: rewrite_promoted_buf(else_body, bslot, arr_slot, len),
            }),
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start: rw_e(start, bslot, arr_slot, len),
                end: rw_e(end, bslot, arr_slot, len),
                body: rewrite_promoted_buf(body, bslot, arr_slot, len),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond: rw_e(cond, bslot, arr_slot, len),
                body: rewrite_promoted_buf(body, bslot, arr_slot, len),
            }),
            other => out.push(other),
        }
    }
    out
}
