use std::collections::{HashMap, HashSet};

use crate::ast::{
    LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, StructDef, SuperoptReport, Type,
};
use crate::stdlib::StdFn;

/// Escape Analysis + SROA (Scalar Replacement of Aggregates) + Stack Promotion (`src/sroa_escape.rs`, Items #9 & #21).
///
/// 1. **Escape Analysis**: determines whether local `struct` aggregates or `OwnedBuf` buffers
///    escape the current function (`NoEscape` vs `Escapes` via `return` or whole-value `Call`).
/// 2. **SROA**: any `NoEscape` scalar-field `struct` (`let mut v = new Vec2 { x: 1, y: 2 }`) is
///    shattered into independent scalar register slots (`v$0`, `v$1`), turning every `FieldLoad`
///    and `FieldAssign` into pure zero-memory register operations!
/// 3. **Small `OwnedBuf` Stack Promotion**: if `alloc_buf(N)` is non-escaping and `N` is either
///    constant or proven within `1..=64` (with all dynamic accesses safe for the minimum length),
///    replaces heap allocation + `free_buf` with a bounded stack array while preserving runtime length.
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
        // Scalarizable if all fields are 1-qword scalar types (`int`, `float`, `bool`, `enum`, `BitInt`, `F32`)
        if sdef.fields.is_empty()
            || !sdef.fields.iter().all(|(_, fty)| {
                matches!(
                    fty,
                    Type::AbiWord {..}
                        | Type::Int(_)
                        | Type::Float(_)
                        | Type::F32
                        | Type::BitInt { .. }
                        | Type::Bool
                        | Type::Enum(_)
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

    // 2. Stack promotion of small constant-size non-escaping `OwnedBuf`s, including
    // allocations nested in supported control flow (for example, inside a loop).
    promote_non_escaping_small_bufs(func, report);

    // 3. Constant-Index Small Array SROA (`let mut regs = [x, 0, 0, 0]` / `[0; K]`, `1 <= K <= 8`):
    //    Shatters VM register files & small constant-indexed arrays into pure CPU registers!
    scalarize_const_indexed_small_arrays(func, report);

    // 4. Straight-Line Scalar Expression Tree Collapse:
    //    Folds post-SROA straight-line VM register/stack chains into a single `Return(expr)`!
    collapse_straightline_scalar_body(func);
}

fn find_escaping_struct_slots(
    stmts: &[SirStmt],
    locals: &[LocalSlot],
    escaping: &mut HashSet<usize>,
) {
    fn check_expr(e:&SirExpr,locals:&[LocalSlot],escaping:&mut HashSet<usize>){
        if let SirExpr::Var(slot)=e{if matches!(locals[*slot].ty,Type::Struct(_)){escaping.insert(*slot);}}
        for child in crate::sir_verify::expr_children(e){check_expr(child,locals,escaping);}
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
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                check_expr(scrut, locals, escaping);
                for (_, cb) in cases {
                    find_escaping_struct_slots(cb, locals, escaping);
                }
                find_escaping_struct_slots(default_body, locals, escaping);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    find_escaping_struct_slots(&b.stmts, locals, escaping);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => check_expr(cond, locals, escaping),
                        SirCfgTerm::Return(Some(e)) => check_expr(e, locals, escaping),
                        _ => {}
                    }
                }
            }
            SirStmt::TailCallSelf {args}=>for a in args{check_expr(a,locals,escaping);},
            SirStmt::Prefetch {idx,..}=>check_expr(idx,locals,escaping),
            SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue|SirStmt::SimdVecLoop {..}=>{},
        }
    }
}

fn rewrite_sroa_expr(mut expr:SirExpr,map:&HashMap<usize,Vec<usize>>)->SirExpr{
    if let SirExpr::FieldLoad {base_slot,offset_slots}=expr{
        return map.get(&base_slot).and_then(|fields|fields.get(offset_slots)).map_or(SirExpr::FieldLoad {base_slot,offset_slots},|slot|SirExpr::Var(*slot));
    }
    let rewrite=|e:&mut SirExpr|{let old=std::mem::replace(e,SirExpr::Int(0));*e=rewrite_sroa_expr(old,map);};
    // Exhaustive: constructor fields and unusual scalar operands must never
    // keep a reference to a backing slot that SROA has reduced to zero words.
    use SirExpr::*;
    match &mut expr{
        Int(_)|FloatBits(_)|Bool(_)|StrId(_)|Var(_)|FieldLoad {..}|Await {..}=>{},
        Unary {expr,..}|Popcnt(expr)|Tzcnt(expr)|Lzcnt(expr)|Bswap(expr)|Abs(expr)|Blsr(expr)|Blsi(expr)|ArrayRepeat {val:expr,..}|ClosedFormSquareSum {end:expr}|ClosedFormXorZeroToN {end:expr}=>rewrite(expr),
        Binary {lhs,rhs,..}|FloatBin {lhs,rhs,..}|Rotl(lhs,rhs)|Rotr(lhs,rhs)|Min(lhs,rhs)|Max(lhs,rhs)|AndNot(lhs,rhs)|RuntimeDivMagic {dividend:lhs,divisor:rhs,..}|ClosedFormLinearSum {start:lhs,end:rhs,..}=>{rewrite(lhs);rewrite(rhs);},
        Clamp(a,b,c)|Fma {a,b,c}|Select {cond:a,then_val:b,else_val:c}=>{rewrite(a);rewrite(b);rewrite(c);},
        Lea {base,index,..}=>{if let Some(base)=base{rewrite(base);}rewrite(index);},
        ArrayLit {elems,..}|StructLit {fields:elems,..}|Call {args:elems,..}|StdCall {args:elems,..}=>for e in elems{rewrite(e);},
        Index {idx,..}=>rewrite(idx),SafeGetOr {idx,fallback,..}=>{rewrite(idx);rewrite(fallback);},
        ParReduce {start,end,init,body_expr,..}=>{rewrite(start);rewrite(end);rewrite(init);rewrite(body_expr);},
    }expr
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
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start: rewrite_sroa_expr(start, map),
                end: rewrite_sroa_expr(end, map),
                body: rewrite_sroa_stmts(body, map),
                is_parallel,
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond: rewrite_sroa_expr(cond, map),
                body: rewrite_sroa_stmts(body, map),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut: rewrite_sroa_expr(scrut, map),
                cases: cases
                    .into_iter()
                    .map(|(vals, cb)| (vals, rewrite_sroa_stmts(cb, map)))
                    .collect(),
                default_body: rewrite_sroa_stmts(default_body, map),
            }),
            SirStmt::CfgGraph { entry, blocks } => out.push(SirStmt::CfgGraph {
                entry,
                blocks: blocks
                    .into_iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: rewrite_sroa_stmts(b.stmts, map),
                        term: match b.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: rewrite_sroa_expr(cond, map),
                                then_bb,
                                else_bb,
                            },
                            SirCfgTerm::Return(Some(e)) => {
                                SirCfgTerm::Return(Some(rewrite_sroa_expr(e, map)))
                            }
                            other => other,
                        },
                    })
                    .collect(),
            }),
            SirStmt::FieldAssign {base_slot,offset_slots,val}=>out.push(SirStmt::FieldAssign {base_slot,offset_slots,val:rewrite_sroa_expr(val,map)}),
            SirStmt::Prefetch {base_slot,idx}=>out.push(SirStmt::Prefetch {base_slot,idx:rewrite_sroa_expr(idx,map)}),
            SirStmt::TailCallSelf {args}=>out.push(SirStmt::TailCallSelf {args:args.into_iter().map(|a|rewrite_sroa_expr(a,map)).collect()}),
            other => out.push(other),
        }
    }
    out
}

#[derive(Clone)]
struct SmallBufPromotion {
    slot: usize,
    min_len: usize,
    capacity: usize,
    requested_len: SirExpr,
    dynamic_len: bool,
}

fn promote_non_escaping_small_bufs(func: &mut SirFunc, report: &mut SuperoptReport) {
    let mut candidates = Vec::new();
    collect_small_buf_allocations(&func.body, &func.locals, &mut candidates);
    candidates.sort_unstable_by_key(|candidate| candidate.slot);
    let mut allocation_counts = HashMap::new();
    for candidate in &candidates {
        *allocation_counts.entry(candidate.slot).or_insert(0usize) += 1;
    }

    for candidate in candidates {
        if allocation_counts.get(&candidate.slot) != Some(&1) {
            continue;
        }
        let dynamic_min_len = candidate.dynamic_len.then_some(candidate.min_len);
        if !buf_is_strictly_local(
            &func.body, candidate.slot, dynamic_min_len, candidate.min_len, candidate.capacity, &func.locals,
        ) {
            continue;
        }
        let arr_slot = func.locals.len();
        func.locals.push(LocalSlot {
            name: format!("__stack_buf_{}", candidate.slot),
            ty: Type::Array(Box::new(Type::int()), candidate.capacity),
            qword_count: candidate.capacity,
        });
        let actual_len_slot = if candidate.dynamic_len {
            let slot = func.locals.len();
            func.locals.push(LocalSlot {
                name: format!("__stack_buf_len_{}", candidate.slot),
                ty: Type::Int(crate::ast::Interval::range(candidate.min_len as i128, candidate.capacity as i128)),
                qword_count: 1,
            });
            Some(slot)
        } else {
            None
        };
        func.locals[candidate.slot].qword_count = 0;
        let body = std::mem::take(&mut func.body);
        func.body = rewrite_promoted_buf(
            body, candidate.slot, arr_slot, candidate.min_len, candidate.capacity,
            actual_len_slot, candidate.requested_len,
        );
        report.escape_stack_promotions += 1;
        report.estimated_cycles_saved += 350;
        report.notes.push(format!(
            "Escape Analysis: stack-promoted non-escaping `OwnedBuf` (capacity={}, minimum length={}) with 0 heap overhead",
            candidate.capacity, candidate.min_len
        ));
    }
}

fn buffer_alloc_interval(expr: &SirExpr, locals: &[LocalSlot]) -> Option<crate::ast::Interval> {
    match expr {
        SirExpr::Int(value) => Some(crate::ast::Interval::exact(*value)),
        SirExpr::Var(slot) => match &locals.get(*slot)?.ty {
            Type::Int(interval) => Some(*interval),
            _ => None,
        },
        _ => None,
    }
}

fn collect_small_buf_allocations(
    stmts: &[SirStmt], locals: &[LocalSlot], out: &mut Vec<SmallBufPromotion>,
) {
    for stmt in stmts {
        match stmt {
            SirStmt::Let {
                slot,
                init:
                    SirExpr::StdCall {
                        func: StdFn::AllocBuf,
                        args,
                    },
            } if args.len() == 1 => {
                let interval = buffer_alloc_interval(&args[0], locals);
                if let Some(interval) = interval {
                    if interval.lo >= 1 && interval.hi <= 64 && interval.lo <= interval.hi {
                        if let (Ok(min_len), Ok(capacity)) =
                            (usize::try_from(interval.lo), usize::try_from(interval.hi))
                        {
                            out.push(SmallBufPromotion {
                                slot: *slot,
                                min_len,
                                capacity,
                                requested_len: args[0].clone(),
                                dynamic_len: !matches!(args[0], SirExpr::Int(_)),
                            });
                        }
                    }
                }
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_small_buf_allocations(then_body, locals, out);
                collect_small_buf_allocations(else_body, locals, out);
            }
            SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                collect_small_buf_allocations(body, locals, out);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, body) in cases {
                    collect_small_buf_allocations(body, locals, out);
                }
                collect_small_buf_allocations(default_body, locals, out);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    collect_small_buf_allocations(&block.stmts, locals, out);
                }
            }
            _ => {}
        }
    }
}

fn access_index_interval(expr: &SirExpr, locals: &[LocalSlot]) -> Option<crate::ast::Interval> {
    match expr {
        SirExpr::Int(value) => Some(crate::ast::Interval::exact(*value)),
        SirExpr::Var(slot) => match &locals.get(*slot)?.ty {
            Type::Int(interval) => Some(*interval),
            _ => None,
        },
        SirExpr::Binary { op, lhs_iv, rhs_iv, .. } => match op {
            crate::ast::BinOp::Add => Some(lhs_iv.add(*rhs_iv)),
            crate::ast::BinOp::Sub => Some(lhs_iv.sub(*rhs_iv)),
            crate::ast::BinOp::Mul => Some(lhs_iv.mul(*rhs_iv)),
            // Division may trap (zero divisor or signed overflow); do not use its
            // abstract range as a proof that a dynamic buffer access is safe.
            _ => None,
        },
        _ => None,
    }
}

fn access_is_safe(index: &SirExpr, min_len: Option<usize>, locals: &[LocalSlot]) -> bool {
    min_len.is_none_or(|len| {
        crate::superopt::is_side_effect_free(index)
            && access_index_interval(index, locals)
                .is_some_and(|range| range.lo >= 0 && range.hi < len as i128)
    })
}

fn buf_is_strictly_local(
    stmts: &[SirStmt], bslot: usize, min_len: Option<usize>, expected_min_len: usize,
    capacity: usize, locals: &[LocalSlot],
) -> bool {
    fn ok_expr(e: &SirExpr, bslot: usize, min_len: Option<usize>, locals: &[LocalSlot]) -> bool {
        use SirExpr::*;
        match e {
            Var(slot) => *slot != bslot,
            StdCall {
                func: StdFn::AllocBuf,
                args,
            } => args.iter().all(|arg| ok_expr(arg, bslot, min_len, locals)),
            StdCall {
                func: StdFn::BufLen,
                args,
            } if args.len() == 1 && matches!(args[0], Var(slot) if slot == bslot) => true,
            StdCall {
                func: StdFn::BufRead,
                args,
            } if args.len() == 3 && matches!(args[0], Var(slot) if slot == bslot) => {
                access_is_safe(&args[1], min_len, locals)
                    && min_len.is_none_or(|_| matches!(
                        args[2], Int(_) | Bool(_) | FloatBits(_) | StrId(_) | Var(_)
                    ))
                    && crate::superopt::is_side_effect_free(&args[1])
                    && crate::superopt::is_side_effect_free(&args[2])
                    && ok_expr(&args[1], bslot, min_len, locals)
                    && ok_expr(&args[2], bslot, min_len, locals)
            }
            StdCall {
                func: StdFn::BufWrite,
                args,
            } if args.len() == 3 && matches!(args[0], Var(slot) if slot == bslot) => {
                access_is_safe(&args[1], min_len, locals)
                    && crate::superopt::is_side_effect_free(&args[1])
                    && crate::superopt::is_side_effect_free(&args[2])
                    && ok_expr(&args[1], bslot, min_len, locals)
                    && ok_expr(&args[2], bslot, min_len, locals)
            }
            StdCall {
                func: StdFn::FreeBuf,
                args,
            } if args.len() == 1 && matches!(args[0], Var(slot) if slot == bslot) => true,
            FieldLoad { base_slot, .. } | Await { future_slot: base_slot } => *base_slot != bslot,
            Index { base_slot, idx, .. } => *base_slot != bslot && ok_expr(idx, bslot, min_len, locals),
            SafeGetOr {
                base_slot,
                idx,
                fallback,
                ..
            } => *base_slot != bslot && ok_expr(idx, bslot, min_len, locals) && ok_expr(fallback, bslot, min_len, locals),
            RuntimeDivMagic {
                dividend,
                divisor,
                mul_slot,
                shift_slot,
            } => {
                *mul_slot != bslot
                    && *shift_slot != bslot
                    && ok_expr(dividend, bslot, min_len, locals)
                    && ok_expr(divisor, bslot, min_len, locals)
            }
            ArrayLit { slot, elems } | StructLit { slot, fields: elems } => {
                *slot != bslot && elems.iter().all(|elem| ok_expr(elem, bslot, min_len, locals))
            }
            ArrayRepeat { slot, val, .. } => *slot != bslot && ok_expr(val, bslot, min_len, locals),
            ParReduce {
                iter_slot,
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                *iter_slot != bslot
                    && ok_expr(start, bslot, min_len, locals)
                    && ok_expr(end, bslot, min_len, locals)
                    && ok_expr(init, bslot, min_len, locals)
                    && ok_expr(body_expr, bslot, min_len, locals)
            }
            other => crate::sir_verify::expr_children(other)
                .all(|child| ok_expr(child, bslot, min_len, locals)),
        }
    }

    stmts.iter().all(|stmt| match stmt {
        SirStmt::Let { slot, init } => {
            if *slot == bslot {
                matches!(
                    init,
                    SirExpr::StdCall { func: StdFn::AllocBuf, args }
                        if args.len() == 1
                            && buffer_alloc_interval(&args[0], locals).is_some_and(|interval|
                                interval.lo == expected_min_len as i128
                                    && interval.hi == capacity as i128)
                )
            } else {
                ok_expr(init, bslot, min_len, locals)
            }
        }
        SirStmt::Assign { slot, val } => *slot != bslot && ok_expr(val, bslot, min_len, locals),
        SirStmt::Expr(expr) | SirStmt::Return(Some(expr)) => ok_expr(expr, bslot, min_len, locals),
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => *base_slot != bslot && ok_expr(idx, bslot, min_len, locals) && ok_expr(val, bslot, min_len, locals),
        SirStmt::FieldAssign {
            base_slot, val, ..
        } => *base_slot != bslot && ok_expr(val, bslot, min_len, locals),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            ok_expr(cond, bslot, min_len, locals)
                && buf_is_strictly_local(then_body, bslot, min_len, expected_min_len, capacity, locals)
                && buf_is_strictly_local(else_body, bslot, min_len, expected_min_len, capacity, locals)
        }
        SirStmt::ForRange {
            iter_slot,
            start,
            end,
            body,
            ..
        } => {
            *iter_slot != bslot
                && ok_expr(start, bslot, min_len, locals)
                && ok_expr(end, bslot, min_len, locals)
                && buf_is_strictly_local(body, bslot, min_len, expected_min_len, capacity, locals)
        }
        SirStmt::While { cond, body } => {
            ok_expr(cond, bslot, min_len, locals) && buf_is_strictly_local(body, bslot, min_len, expected_min_len, capacity, locals)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            ok_expr(scrut, bslot, min_len, locals)
                && cases.iter().all(|(_, body)| buf_is_strictly_local(body, bslot, min_len, expected_min_len, capacity, locals))
                && buf_is_strictly_local(default_body, bslot, min_len, expected_min_len, capacity, locals)
        }
        SirStmt::TailCallSelf { args } => args.iter().all(|arg| ok_expr(arg, bslot, min_len, locals)),
        SirStmt::Prefetch { base_slot, idx } => {
            *base_slot != bslot && ok_expr(idx, bslot, min_len, locals)
        }
        SirStmt::SimdVecLoop {
            dst_slot,
            src_a,
            src_b,
            kind,
            ..
        } => {
            *dst_slot != bslot
                && *src_a != bslot
                && src_b.is_none_or(|slot| slot != bslot)
                && kind.dyn_len_slot().is_none_or(|slot| slot != bslot)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().all(|block| {
            buf_is_strictly_local(&block.stmts, bslot, min_len, expected_min_len, capacity, locals)
                && match &block.term {
                    crate::ast::SirCfgTerm::Branch { cond, .. } => ok_expr(cond, bslot, min_len, locals),
                    crate::ast::SirCfgTerm::Return(Some(expr)) => ok_expr(expr, bslot, min_len, locals),
                    crate::ast::SirCfgTerm::Jump(_)
                    | crate::ast::SirCfgTerm::Return(None)
                    | crate::ast::SirCfgTerm::ExitCfg => true,
                }
        }),
        SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => true,
    })
}

fn rewrite_promoted_buf(
    stmts: Vec<SirStmt>,
    bslot: usize,
    arr_slot: usize,
    min_len: usize,
    capacity: usize,
    actual_len_slot: Option<usize>,
    requested_len: SirExpr,
) -> Vec<SirStmt> {
    fn rw_e(
        e: SirExpr, bslot: usize, arr_slot: usize, min_len: usize,
        actual_len_slot: Option<usize>, capacity: usize,
    ) -> SirExpr {
        use SirExpr::*;
        let rw = |e: Box<SirExpr>| Box::new(rw_e(*e, bslot, arr_slot, min_len, actual_len_slot, capacity));
        let rw_vec = |xs: Vec<SirExpr>| xs.into_iter()
            .map(|x| rw_e(x, bslot, arr_slot, min_len, actual_len_slot, capacity)).collect();
        match e {
            StdCall { func: StdFn::BufLen, args }
                if args.len() == 1 && matches!(args[0], Var(s) if s == bslot) =>
            {
                actual_len_slot.map_or(Int(min_len as i64), Var)
            }
            StdCall { func: StdFn::BufRead, args }
                if args.len() == 3 && matches!(args[0], Var(s) if s == bslot) =>
            {
                let mut args = args.into_iter();
                let _buffer = args.next();
                let idx = rw_e(args.next().unwrap(), bslot, arr_slot, min_len, actual_len_slot, capacity);
                let fallback = rw_e(args.next().unwrap(), bslot, arr_slot, min_len, actual_len_slot, capacity);
                SafeGetOr { base_slot: arr_slot, len: capacity,
                    idx: Box::new(idx), fallback: Box::new(fallback) }
            }
            Binary { op, lhs, rhs, lhs_iv, rhs_iv } => Binary {
                op, lhs: rw(lhs), rhs: rw(rhs), lhs_iv, rhs_iv,
            },
            FloatBin { op, lhs, rhs, fast_math } => FloatBin { op, lhs: rw(lhs), rhs: rw(rhs), fast_math },
            Unary { op, expr } => Unary { op, expr: rw(expr) },
            Popcnt(x) => Popcnt(rw(x)), Tzcnt(x) => Tzcnt(rw(x)), Lzcnt(x) => Lzcnt(rw(x)),
            Bswap(x) => Bswap(rw(x)), Abs(x) => Abs(rw(x)), Blsr(x) => Blsr(rw(x)), Blsi(x) => Blsi(rw(x)),
            Rotl(a,b) => Rotl(rw(a),rw(b)), Rotr(a,b) => Rotr(rw(a),rw(b)),
            Min(a,b) => Min(rw(a),rw(b)), Max(a,b) => Max(rw(a),rw(b)), AndNot(a,b) => AndNot(rw(a),rw(b)),
            Clamp(a,b,c) => Clamp(rw(a),rw(b),rw(c)),
            Fma { a,b,c } => Fma { a:rw(a),b:rw(b),c:rw(c) },
            Select { cond,then_val,else_val } => Select { cond:rw(cond),then_val:rw(then_val),else_val:rw(else_val) },
            ClosedFormLinearSum { start,end,coeff_a,coeff_b } => ClosedFormLinearSum { start:rw(start),end:rw(end),coeff_a,coeff_b },
            ClosedFormSquareSum { end } => ClosedFormSquareSum { end:rw(end) },
            ClosedFormXorZeroToN { end } => ClosedFormXorZeroToN { end:rw(end) },
            Lea { base,index,scale,disp } => Lea { base:base.map(rw),index:rw(index),scale,disp },
            ArrayLit { slot,elems } => ArrayLit { slot,elems:rw_vec(elems) },
            ArrayRepeat { slot,val,len } => ArrayRepeat { slot,val:rw(val),len },
            Index { base_slot,idx,elem_size } => Index { base_slot,idx:rw(idx),elem_size },
            SafeGetOr { base_slot,len,idx,fallback } => SafeGetOr { base_slot,len,idx:rw(idx),fallback:rw(fallback) },
            StructLit { slot,fields } => StructLit { slot,fields:rw_vec(fields) },
            Call { func_name,args } => Call { func_name,args:rw_vec(args) },
            StdCall { func,args } => StdCall { func,args:rw_vec(args) },
            RuntimeDivMagic { dividend,divisor,mul_slot,shift_slot } => RuntimeDivMagic {
                dividend:rw(dividend),divisor:rw(divisor),mul_slot,shift_slot,
            },
            ParReduce { iter_slot,start,end,init,op,body_expr } => ParReduce {
                iter_slot,start:rw(start),end:rw(end),init:rw(init),op,body_expr:rw(body_expr),
            },
            other => other,
        }
    }

    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Let { slot, .. } if slot == bslot => {
                if let Some(len_slot) = actual_len_slot {
                    out.push(SirStmt::Let { slot: len_slot, init: rw_e(requested_len.clone(), bslot, arr_slot, min_len, actual_len_slot, capacity) });
                }
                out.push(SirStmt::Let { slot: arr_slot, init: SirExpr::ArrayRepeat {
                    slot: arr_slot, val: Box::new(SirExpr::Int(0)), len: capacity,
                }});
            }
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args })
                if args.len() == 1 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {}
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::BufWrite, args })
                if args.len() == 3 && matches!(args[0], SirExpr::Var(s) if s == bslot) =>
            {
                let mut args = args.into_iter(); let _buffer = args.next();
                let idx = rw_e(args.next().unwrap(), bslot, arr_slot, min_len, actual_len_slot, capacity);
                let val = rw_e(args.next().unwrap(), bslot, arr_slot, min_len, actual_len_slot, capacity);
                let len_expr = actual_len_slot.map_or(SirExpr::Int(min_len as i64), SirExpr::Var);
                let cond = SirExpr::Binary {
                    op: crate::ast::BinOp::And,
                    lhs: Box::new(SirExpr::Binary { op: crate::ast::BinOp::Ge,
                        lhs: Box::new(idx.clone()), rhs: Box::new(SirExpr::Int(0)),
                        lhs_iv: crate::ast::Interval::full_i64(), rhs_iv: crate::ast::Interval::exact(0) }),
                    rhs: Box::new(SirExpr::Binary { op: crate::ast::BinOp::Lt,
                        lhs: Box::new(idx.clone()), rhs: Box::new(len_expr.clone()),
                        lhs_iv: crate::ast::Interval::full_i64(), rhs_iv: crate::ast::Interval::range(min_len as i128, capacity as i128) }),
                    lhs_iv: crate::ast::Interval::range(0,1), rhs_iv: crate::ast::Interval::range(0,1),
                };
                out.push(SirStmt::If { cond, then_body: vec![SirStmt::IndexAssign { base_slot:arr_slot,idx,val }], else_body:vec![] });
            }
            SirStmt::Let { slot,init } => out.push(SirStmt::Let { slot,init:rw_e(init,bslot,arr_slot,min_len,actual_len_slot, capacity) }),
            SirStmt::Assign { slot,val } => out.push(SirStmt::Assign { slot,val:rw_e(val,bslot,arr_slot,min_len,actual_len_slot, capacity) }),
            SirStmt::IndexAssign { base_slot,idx,val } => out.push(SirStmt::IndexAssign { base_slot,idx:rw_e(idx,bslot,arr_slot,min_len,actual_len_slot, capacity),val:rw_e(val,bslot,arr_slot,min_len,actual_len_slot, capacity) }),
            SirStmt::FieldAssign { base_slot,offset_slots,val } => out.push(SirStmt::FieldAssign { base_slot,offset_slots,val:rw_e(val,bslot,arr_slot,min_len,actual_len_slot, capacity) }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(rw_e(e,bslot,arr_slot,min_len,actual_len_slot, capacity))),
            SirStmt::Return(Some(e)) => out.push(SirStmt::Return(Some(rw_e(e,bslot,arr_slot,min_len,actual_len_slot, capacity)))),
            SirStmt::If { cond,then_body,else_body } => out.push(SirStmt::If {
                cond:rw_e(cond,bslot,arr_slot,min_len,actual_len_slot, capacity),
                then_body:rewrite_promoted_buf(then_body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()),
                else_body:rewrite_promoted_buf(else_body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()),
            }),
            SirStmt::ForRange { iter_slot,start,end,body,is_parallel } => out.push(SirStmt::ForRange {
                iter_slot,start:rw_e(start,bslot,arr_slot,min_len,actual_len_slot, capacity),end:rw_e(end,bslot,arr_slot,min_len,actual_len_slot, capacity),
                body:rewrite_promoted_buf(body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()),is_parallel,
            }),
            SirStmt::While { cond,body } => out.push(SirStmt::While { cond:rw_e(cond,bslot,arr_slot,min_len,actual_len_slot, capacity),
                body:rewrite_promoted_buf(body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()) }),
            SirStmt::Switch { scrut,cases,default_body } => out.push(SirStmt::Switch {
                scrut:rw_e(scrut,bslot,arr_slot,min_len,actual_len_slot, capacity),
                cases:cases.into_iter().map(|(vals,body)|(vals,rewrite_promoted_buf(body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()))).collect(),
                default_body:rewrite_promoted_buf(default_body,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()),
            }),
            SirStmt::CfgGraph { entry,blocks } => out.push(SirStmt::CfgGraph { entry,blocks:blocks.into_iter().map(|block|SirCfgBlock {
                id:block.id,stmts:rewrite_promoted_buf(block.stmts,bslot,arr_slot,min_len,capacity,actual_len_slot,requested_len.clone()),
                term:match block.term {
                    SirCfgTerm::Branch { cond,then_bb,else_bb } => SirCfgTerm::Branch { cond:rw_e(cond,bslot,arr_slot,min_len,actual_len_slot, capacity),then_bb,else_bb },
                    SirCfgTerm::Return(Some(e))=>SirCfgTerm::Return(Some(rw_e(e,bslot,arr_slot,min_len,actual_len_slot, capacity))),other=>other,
                }
            }).collect() }),
            SirStmt::TailCallSelf { args } => out.push(SirStmt::TailCallSelf { args:args.into_iter().map(|e|rw_e(e,bslot,arr_slot,min_len,actual_len_slot, capacity)).collect() }),
            SirStmt::Prefetch { base_slot,idx } => out.push(SirStmt::Prefetch { base_slot,idx:rw_e(idx,bslot,arr_slot,min_len,actual_len_slot, capacity) }),
            other => out.push(other),
        }
    }
    out
}


// ============================================================================
// 3. CONSTANT-INDEX SMALL ARRAY SROA (`[T; K]`, `1 <= K <= 8` -> CPU REGISTERS)
// ============================================================================

fn scalarize_const_indexed_small_arrays(func: &mut SirFunc, report: &mut SuperoptReport) {
    let param_slots: HashSet<usize> = func.params.iter().map(|(_, _, s)| *s).collect();
    let mut candidate_lens: HashMap<usize, (Type, usize)> = HashMap::new();

    for (slot, loc) in func.locals.iter().enumerate() {
        if param_slots.contains(&slot) || loc.qword_count == 0 {
            continue;
        }
        if let Type::Array(elem_ty, len) = &loc.ty {
            if (1..=8).contains(len)
                && matches!(
                    elem_ty.as_ref(),
                    Type::Int(_)
                        | Type::BitInt { bits: 64, .. }
                        | Type::Float(_)
                        | Type::Bool
                        | Type::Enum(_)
                )
            {
                candidate_lens.insert(slot, ((**elem_ty).clone(), *len));
            }
        }
    }

    if candidate_lens.is_empty() {
        return;
    }

    let mut def_counts: HashMap<usize, usize> = HashMap::new();
    let mut disqualified: HashSet<usize> = HashSet::new();
    scan_array_sroa_stmts(
        &func.body,
        &candidate_lens,
        &func.locals,
        &mut def_counts,
        &mut disqualified,
    );

    let mut array_slot_map: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut sorted_slots: Vec<usize> = candidate_lens.keys().copied().collect();
    sorted_slots.sort_unstable();

    for slot in sorted_slots {
        if disqualified.contains(&slot) || def_counts.get(&slot).copied().unwrap_or(0) != 1 {
            continue;
        }
        let (elem_ty, len) = candidate_lens[&slot].clone();
        let base_name = func.locals[slot].name.clone();
        let mut eslots = Vec::with_capacity(len);
        for k in 0..len {
            let ns = func.locals.len();
            func.locals.push(LocalSlot {
                name: format!("{base_name}${k}"),
                ty: elem_ty.clone(),
                qword_count: 1,
            });
            eslots.push(ns);
        }
        func.locals[slot].qword_count = 0;
        array_slot_map.insert(slot, eslots);
        report.sroa_scalarized_arrays += 1;
        report.sroa_scalarized_aggregates += 1;
        report.estimated_cycles_saved += (len as u64) * 24;
        report.notes.push(format!(
            "Array SROA: shattered `[_; {len}]` register file `{base_name}` into {len} pure CPU register slots"
        ));
    }

    if array_slot_map.is_empty() {
        return;
    }

    let body = std::mem::take(&mut func.body);
    func.body = rewrite_array_sroa_stmts(body, &array_slot_map);
}

fn scan_array_sroa_expr(
    e: &SirExpr,
    candidates: &HashMap<usize, (Type, usize)>,
    disqualified: &mut HashSet<usize>,
) {
    match e {
        SirExpr::Var(s) => {
            if candidates.contains_key(s) {
                disqualified.insert(*s);
            }
        }
        SirExpr::Index { base_slot, idx, .. } => {
            if let Some((_, len)) = candidates.get(base_slot) {
                match idx.as_ref() {
                    SirExpr::Int(k) if *k >= 0 && (*k as usize) < *len => {}
                    _ => {
                        disqualified.insert(*base_slot);
                    }
                }
            }
            scan_array_sroa_expr(idx, candidates, disqualified);
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            if let Some((_, len)) = candidates.get(base_slot) {
                let pure_fb = matches!(
                    fallback.as_ref(),
                    SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_)
                );
                match idx.as_ref() {
                    SirExpr::Int(k) if *k >= 0 && (*k as usize) < *len && pure_fb => {}
                    _ => {
                        disqualified.insert(*base_slot);
                    }
                }
            }
            scan_array_sroa_expr(idx, candidates, disqualified);
            scan_array_sroa_expr(fallback, candidates, disqualified);
        }
        SirExpr::FieldLoad { base_slot, .. } => {
            if candidates.contains_key(base_slot) {
                disqualified.insert(*base_slot);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Abs(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::ArrayRepeat { val: a, .. } => scan_array_sroa_expr(a, candidates, disqualified),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            scan_array_sroa_expr(lhs, candidates, disqualified);
            scan_array_sroa_expr(rhs, candidates, disqualified);
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            scan_array_sroa_expr(a, candidates, disqualified);
            scan_array_sroa_expr(b, candidates, disqualified);
            scan_array_sroa_expr(c, candidates, disqualified);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                scan_array_sroa_expr(b, candidates, disqualified);
            }
            scan_array_sroa_expr(index, candidates, disqualified);
        }
        SirExpr::ArrayLit { elems, .. }
        | SirExpr::StructLit { fields: elems, .. }
        | SirExpr::Call { args: elems, .. }
        | SirExpr::StdCall { args: elems, .. } => {
            for el in elems {
                scan_array_sroa_expr(el, candidates, disqualified);
            }
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            scan_array_sroa_expr(start, candidates, disqualified);
            scan_array_sroa_expr(end, candidates, disqualified);
            scan_array_sroa_expr(init, candidates, disqualified);
            scan_array_sroa_expr(body_expr, candidates, disqualified);
        }
        _ => {}
    }
}

fn scan_array_sroa_stmts(
    stmts: &[SirStmt],
    candidates: &HashMap<usize, (Type, usize)>,
    locals: &[LocalSlot],
    def_counts: &mut HashMap<usize, usize>,
    disqualified: &mut HashSet<usize>,
) {
    for st in stmts {
        match st {
            SirStmt::Let { slot, init } => {
                if let Some((_, len)) = candidates.get(slot) {
                    *def_counts.entry(*slot).or_insert(0) += 1;
                    let valid_init = match init {
                        SirExpr::ArrayLit { elems, .. } => elems.len() == *len,
                        SirExpr::ArrayRepeat { len: rlen, .. } => *rlen == *len,
                        _ => false,
                    };
                    if !valid_init {
                        disqualified.insert(*slot);
                    }
                }
                scan_array_sroa_expr(init, candidates, disqualified);
            }
            SirStmt::Assign { slot, val } => {
                if candidates.contains_key(slot) {
                    disqualified.insert(*slot);
                }
                scan_array_sroa_expr(val, candidates, disqualified);
            }
            SirStmt::IndexAssign { base_slot, idx, val } => {
                if let Some((elem_ty, len)) = candidates.get(base_slot) {
                    // ABI word buffers can contain logical bool payloads.
                    // Turning such a word into an Int local silently erased its
                    // type. Keep heterogeneous carrier storage in memory until
                    // explicit pack/unpack SIR is available.
                    if bool_result(val,locals)!=matches!(elem_ty,Type::Bool) {
                        disqualified.insert(*base_slot);
                    }
                    match idx {
                        SirExpr::Int(k) if *k >= 0 && (*k as usize) < *len => {}
                        _ => {
                            disqualified.insert(*base_slot);
                        }
                    }
                }
                scan_array_sroa_expr(idx, candidates, disqualified);
                scan_array_sroa_expr(val, candidates, disqualified);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                if candidates.contains_key(base_slot) {
                    disqualified.insert(*base_slot);
                }
                scan_array_sroa_expr(val, candidates, disqualified);
            }
            SirStmt::Prefetch { base_slot, idx } => {
                if candidates.contains_key(base_slot) {
                    disqualified.insert(*base_slot);
                }
                scan_array_sroa_expr(idx, candidates, disqualified);
            }
            SirStmt::SimdVecLoop {
                dst_slot,
                src_a,
                src_b,
                ..
            } => {
                disqualified.insert(*dst_slot);
                disqualified.insert(*src_a);
                if let Some(sb) = src_b {
                    disqualified.insert(*sb);
                }
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    scan_array_sroa_expr(a, candidates, disqualified);
                }
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                scan_array_sroa_expr(e, candidates, disqualified);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                scan_array_sroa_expr(cond, candidates, disqualified);
                scan_array_sroa_stmts(then_body, candidates, locals, def_counts, disqualified);
                scan_array_sroa_stmts(else_body, candidates, locals, def_counts, disqualified);
            }
            SirStmt::While { cond, body } => {
                scan_array_sroa_expr(cond, candidates, disqualified);
                scan_array_sroa_stmts(body, candidates, locals, def_counts, disqualified);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                scan_array_sroa_expr(start, candidates, disqualified);
                scan_array_sroa_expr(end, candidates, disqualified);
                scan_array_sroa_stmts(body, candidates, locals, def_counts, disqualified);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                scan_array_sroa_expr(scrut, candidates, disqualified);
                for (_, cb) in cases {
                    scan_array_sroa_stmts(cb, candidates, locals, def_counts, disqualified);
                }
                scan_array_sroa_stmts(default_body, candidates, locals, def_counts, disqualified);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    scan_array_sroa_stmts(&b.stmts, candidates, locals, def_counts, disqualified);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            scan_array_sroa_expr(cond, candidates, disqualified)
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            scan_array_sroa_expr(e, candidates, disqualified)
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn rewrite_array_sroa_expr(e: SirExpr, map: &HashMap<usize, Vec<usize>>) -> SirExpr {
    match e {
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => {
            let r_idx = rewrite_array_sroa_expr(*idx, map);
            if let (Some(eslots), SirExpr::Int(k)) = (map.get(&base_slot), &r_idx) {
                if *k >= 0 && (*k as usize) < eslots.len() {
                    return SirExpr::Var(eslots[*k as usize]);
                }
            }
            SirExpr::Index {
                base_slot,
                idx: Box::new(r_idx),
                elem_size,
            }
        }
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => {
            let r_idx = rewrite_array_sroa_expr(*idx, map);
            let r_fb = rewrite_array_sroa_expr(*fallback, map);
            if let (Some(eslots), SirExpr::Int(k)) = (map.get(&base_slot), &r_idx) {
                if *k >= 0 && (*k as usize) < eslots.len() {
                    return SirExpr::Var(eslots[*k as usize]);
                }
            }
            SirExpr::SafeGetOr {
                base_slot,
                len,
                idx: Box::new(r_idx),
                fallback: Box::new(r_fb),
            }
        }
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op,
            expr: Box::new(rewrite_array_sroa_expr(*a, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op,
            lhs: Box::new(rewrite_array_sroa_expr(*lhs, map)),
            rhs: Box::new(rewrite_array_sroa_expr(*rhs, map)),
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
            lhs: Box::new(rewrite_array_sroa_expr(*lhs, map)),
            rhs: Box::new(rewrite_array_sroa_expr(*rhs, map)),
            fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(rewrite_array_sroa_expr(*a, map)),
            b: Box::new(rewrite_array_sroa_expr(*b, map)),
            c: Box::new(rewrite_array_sroa_expr(*c, map)),
        },
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
            Box::new(rewrite_array_sroa_expr(*c, map)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(rewrite_array_sroa_expr(*cond, map)),
            then_val: Box::new(rewrite_array_sroa_expr(*then_val, map)),
            else_val: Box::new(rewrite_array_sroa_expr(*else_val, map)),
        },
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
        ),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
        ),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(rewrite_array_sroa_expr(*a, map)),
            Box::new(rewrite_array_sroa_expr(*b, map)),
        ),
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(rewrite_array_sroa_expr(*a, map))),
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.map(|b| Box::new(rewrite_array_sroa_expr(*b, map))),
            index: Box::new(rewrite_array_sroa_expr(*index, map)),
            scale,
            disp,
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot,
            elems: elems
                .into_iter()
                .map(|el| rewrite_array_sroa_expr(el, map))
                .collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot,
            val: Box::new(rewrite_array_sroa_expr(*val, map)),
            len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot,
            fields: fields
                .into_iter()
                .map(|f| rewrite_array_sroa_expr(f, map))
                .collect(),
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args
                .into_iter()
                .map(|a| rewrite_array_sroa_expr(a, map))
                .collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args
                .into_iter()
                .map(|a| rewrite_array_sroa_expr(a, map))
                .collect(),
        },
        other => other,
    }
}

fn rewrite_array_sroa_stmts(stmts: Vec<SirStmt>, map: &HashMap<usize, Vec<usize>>) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Let { slot, init } if map.contains_key(&slot) => {
                let eslots = &map[&slot];
                match init {
                    SirExpr::ArrayLit { elems, .. } => {
                        for (&es, el) in eslots.iter().zip(elems.into_iter()) {
                            out.push(SirStmt::Let {
                                slot: es,
                                init: rewrite_array_sroa_expr(el, map),
                            });
                        }
                    }
                    SirExpr::ArrayRepeat { val, .. } => {
                        let v0 = rewrite_array_sroa_expr(*val, map);
                        out.push(SirStmt::Let {
                            slot: eslots[0],
                            init: v0,
                        });
                        for &es in &eslots[1..] {
                            out.push(SirStmt::Let {
                                slot: es,
                                init: SirExpr::Var(eslots[0]),
                            });
                        }
                    }
                    other => out.push(SirStmt::Let {
                        slot,
                        init: rewrite_array_sroa_expr(other, map),
                    }),
                }
            }
            SirStmt::IndexAssign {
                base_slot,
                idx: SirExpr::Int(k),
                val,
            } if map.contains_key(&base_slot) => {
                let eslots = &map[&base_slot];
                out.push(SirStmt::Assign {
                    slot: eslots[k as usize],
                    val: rewrite_array_sroa_expr(val, map),
                });
            }
            SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                slot,
                init: rewrite_array_sroa_expr(init, map),
            }),
            SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                slot,
                val: rewrite_array_sroa_expr(val, map),
            }),
            SirStmt::IndexAssign { base_slot, idx, val } => out.push(SirStmt::IndexAssign {
                base_slot,
                idx: rewrite_array_sroa_expr(idx, map),
                val: rewrite_array_sroa_expr(val, map),
            }),
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => out.push(SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val: rewrite_array_sroa_expr(val, map),
            }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(rewrite_array_sroa_expr(e, map))),
            SirStmt::Return(Some(e)) => {
                out.push(SirStmt::Return(Some(rewrite_array_sroa_expr(e, map))))
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond: rewrite_array_sroa_expr(cond, map),
                then_body: rewrite_array_sroa_stmts(then_body, map),
                else_body: rewrite_array_sroa_stmts(else_body, map),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond: rewrite_array_sroa_expr(cond, map),
                body: rewrite_array_sroa_stmts(body, map),
            }),
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start: rewrite_array_sroa_expr(start, map),
                end: rewrite_array_sroa_expr(end, map),
                body: rewrite_array_sroa_stmts(body, map),
                is_parallel,
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut: rewrite_array_sroa_expr(scrut, map),
                cases: cases
                    .into_iter()
                    .map(|(vals, cb)| (vals, rewrite_array_sroa_stmts(cb, map)))
                    .collect(),
                default_body: rewrite_array_sroa_stmts(default_body, map),
            }),
            SirStmt::TailCallSelf { args } => out.push(SirStmt::TailCallSelf {
                args: args
                    .into_iter()
                    .map(|a| rewrite_array_sroa_expr(a, map))
                    .collect(),
            }),
            SirStmt::CfgGraph { entry, blocks } => out.push(SirStmt::CfgGraph {
                entry,
                blocks: blocks
                    .into_iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: rewrite_array_sroa_stmts(b.stmts, map),
                        term: match b.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: rewrite_array_sroa_expr(cond, map),
                                then_bb,
                                else_bb,
                            },
                            SirCfgTerm::Return(Some(e)) => {
                                SirCfgTerm::Return(Some(rewrite_array_sroa_expr(e, map)))
                            }
                            other => other,
                        },
                    })
                    .collect(),
            }),
            other => out.push(other),
        }
    }
    out
}

fn expr_is_pure_algebraic(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a) => expr_is_pure_algebraic(a),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            !matches!(op, crate::ast::BinOp::SafeDiv | crate::ast::BinOp::Rem)
                && expr_is_pure_algebraic(lhs)
                && expr_is_pure_algebraic(rhs)
        }
        SirExpr::AndNot(a, b) | SirExpr::Rotl(a, b) | SirExpr::Rotr(a, b) => {
            expr_is_pure_algebraic(a) && expr_is_pure_algebraic(b)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| expr_is_pure_algebraic(b))
                && expr_is_pure_algebraic(index)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            expr_is_pure_algebraic(cond)
                && expr_is_pure_algebraic(then_val)
                && expr_is_pure_algebraic(else_val)
        }
        _ => false,
    }
}

fn expr_ast_nodes(e: &SirExpr) -> usize {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => 1,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a) => 1 + expr_ast_nodes(a),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs) => 1 + expr_ast_nodes(lhs) + expr_ast_nodes(rhs),
        SirExpr::Lea { base, index, .. } => {
            1 + base.as_ref().map_or(0, |b| expr_ast_nodes(b)) + expr_ast_nodes(index)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => 1 + expr_ast_nodes(cond) + expr_ast_nodes(then_val) + expr_ast_nodes(else_val),
        _ => 100,
    }
}

fn subst_scalar_env(e: &SirExpr, env: &HashMap<usize, SirExpr>) -> SirExpr {
    match e {
        SirExpr::Var(s) => env.get(s).cloned().unwrap_or_else(|| SirExpr::Var(*s)),
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op: *op,
            expr: Box::new(subst_scalar_env(a, env)),
        },
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(subst_scalar_env(a, env))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(subst_scalar_env(a, env))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(subst_scalar_env(a, env))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(subst_scalar_env(a, env))),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(subst_scalar_env(a, env))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(subst_scalar_env(a, env))),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(subst_scalar_env(a, env)),
            Box::new(subst_scalar_env(b, env)),
        ),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(subst_scalar_env(a, env)),
            Box::new(subst_scalar_env(b, env)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(subst_scalar_env(a, env)),
            Box::new(subst_scalar_env(b, env)),
        ),
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(subst_scalar_env(lhs, env)),
            rhs: Box::new(subst_scalar_env(rhs, env)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.as_ref().map(|b| Box::new(subst_scalar_env(b, env))),
            index: Box::new(subst_scalar_env(index, env)),
            scale: *scale,
            disp: *disp,
        },
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(subst_scalar_env(cond, env)),
            then_val: Box::new(subst_scalar_env(then_val, env)),
            else_val: Box::new(subst_scalar_env(else_val, env)),
        },
        other => other.clone(),
    }
}

fn collapse_straightline_scalar_body(func: &mut SirFunc) {
    if func.name == "main" || !(2..=64).contains(&func.body.len()) {
        return;
    }
    let last_idx = func.body.len() - 1;
    let SirStmt::Return(Some(ret_expr)) = &func.body[last_idx] else {
        return;
    };
    if !expr_is_pure_algebraic(ret_expr) {
        return;
    }

    let mut env: HashMap<usize, SirExpr> = HashMap::new();
    let mut param_slots = HashSet::new();
    for (_, _, pslot) in &func.params {
        param_slots.insert(*pslot);
        env.insert(*pslot, SirExpr::Var(*pslot));
    }

    for st in &func.body[..last_idx] {
        let (slot, rhs) = match st {
            SirStmt::Let { slot, init } => (*slot, init),
            SirStmt::Assign { slot, val } => (*slot, val),
            _ => return,
        };
        let Some(loc) = func.locals.get(slot) else {
            return;
        };
        if loc.qword_count != 1
            || !matches!(
                loc.ty,
                Type::Int(_) | Type::BitInt { bits: 64, .. } | Type::Bool | Type::Enum(_)
            )
            || !expr_is_pure_algebraic(rhs)
        {
            return;
        }
        let sub_rhs = subst_scalar_env(rhs, &env);
        if expr_ast_nodes(&sub_rhs) > 36 {
            return;
        }
        env.insert(slot, sub_rhs);
    }

    let final_ret = subst_scalar_env(ret_expr, &env);
    if expr_ast_nodes(&final_ret) > 40 {
        return;
    }

    let mut used_vars = HashSet::new();
    fn collect_vars(e: &SirExpr, out: &mut HashSet<usize>) {
        match e {
            SirExpr::Var(s) => {
                out.insert(*s);
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a) => collect_vars(a, out),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs) => {
                collect_vars(lhs, out);
                collect_vars(rhs, out);
            }
            SirExpr::Lea { base, index, .. } => {
                if let Some(b) = base {
                    collect_vars(b, out);
                }
                collect_vars(index, out);
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                collect_vars(cond, out);
                collect_vars(then_val, out);
                collect_vars(else_val, out);
            }
            _ => {}
        }
    }
    collect_vars(&final_ret, &mut used_vars);
    for (slot, loc) in func.locals.iter_mut().enumerate() {
        if !param_slots.contains(&slot) && !used_vars.contains(&slot) {
            loc.qword_count = 0;
        }
    }
    func.body = vec![SirStmt::Return(Some(final_ret))];
}


fn bool_result(e:&SirExpr,locals:&[LocalSlot])->bool {
    match e {
        SirExpr::Bool(_)=>true,
        SirExpr::Var(s)=>locals.get(*s).is_some_and(|l|matches!(l.ty,Type::Bool)),
        SirExpr::Binary { op,.. }=>matches!(op,crate::ast::BinOp::Eq|crate::ast::BinOp::Ne|crate::ast::BinOp::Lt|crate::ast::BinOp::Le|crate::ast::BinOp::Gt|crate::ast::BinOp::Ge|crate::ast::BinOp::And|crate::ast::BinOp::Or),
        SirExpr::Unary { op:crate::ast::UnaryOp::Not,.. }=>true,
        SirExpr::Select { then_val,.. }=>bool_result(then_val,locals),
        _=>false,
    }
}
