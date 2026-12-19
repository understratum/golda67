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

fn promote_non_escaping_small_bufs(func: &mut SirFunc, report: &mut SuperoptReport) {
    // Collect fixed-size owners in deterministic slot order. Nested allocations
    // are safe to reuse as one frame-backed array because each Let reinitializes
    // its storage and the escape check requires all uses to stay local.
    let mut candidate_sizes = Vec::new();
    collect_small_buf_allocations(&func.body, &mut candidate_sizes);
    candidate_sizes.sort_unstable_by_key(|(slot, _)| *slot);
    if candidate_sizes.is_empty() {
        return;
    }

    for (bslot, len) in candidate_sizes {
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

fn collect_small_buf_allocations(stmts: &[SirStmt], out: &mut Vec<(usize, usize)>) {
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
                if let SirExpr::Int(n) = args[0] {
                    if (1..=64).contains(&n) {
                        out.push((*slot, n as usize));
                    }
                }
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_small_buf_allocations(then_body, out);
                collect_small_buf_allocations(else_body, out);
            }
            SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                collect_small_buf_allocations(body, out);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, body) in cases {
                    collect_small_buf_allocations(body, out);
                }
                collect_small_buf_allocations(default_body, out);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    collect_small_buf_allocations(&block.stmts, out);
                }
            }
            _ => {}
        }
    }
}

fn buf_is_strictly_local(stmts: &[SirStmt], bslot: usize) -> bool {
    fn contains_slot(e: &SirExpr, target: usize) -> bool {
        matches!(e, SirExpr::Var(slot) if *slot == target)
            || crate::sir_verify::expr_children(e).any(|child| contains_slot(child, target))
    }

    fn ok_expr(e: &SirExpr, bslot: usize) -> bool {
        use SirExpr::*;
        match e {
            Var(slot) => *slot != bslot,
            StdCall {
                func: StdFn::AllocBuf,
                args,
            } => args.iter().all(|arg| ok_expr(arg, bslot)),
            StdCall {
                func: StdFn::BufLen,
                args,
            } if args.len() == 1 && matches!(args[0], Var(slot) if slot == bslot) => true,
            StdCall {
                func: StdFn::BufRead,
                args,
            } if args.len() == 3 && matches!(args[0], Var(slot) if slot == bslot) => {
                ok_expr(&args[1], bslot) && ok_expr(&args[2], bslot)
            }
            StdCall {
                func: StdFn::BufWrite,
                args,
            } if args.len() == 3 && matches!(args[0], Var(slot) if slot == bslot) => {
                ok_expr(&args[1], bslot) && ok_expr(&args[2], bslot)
            }
            StdCall {
                func: StdFn::FreeBuf,
                args,
            } if args.len() == 1 && matches!(args[0], Var(slot) if slot == bslot) => true,
            FieldLoad { base_slot, .. } | Await { future_slot: base_slot } => *base_slot != bslot,
            Index { base_slot, idx, .. } => *base_slot != bslot && ok_expr(idx, bslot),
            SafeGetOr {
                base_slot,
                idx,
                fallback,
                ..
            } => *base_slot != bslot && ok_expr(idx, bslot) && ok_expr(fallback, bslot),
            RuntimeDivMagic {
                dividend,
                divisor,
                mul_slot,
                shift_slot,
            } => {
                *mul_slot != bslot
                    && *shift_slot != bslot
                    && ok_expr(dividend, bslot)
                    && ok_expr(divisor, bslot)
            }
            ArrayLit { slot, elems } | StructLit { slot, fields: elems } => {
                *slot != bslot && elems.iter().all(|elem| ok_expr(elem, bslot))
            }
            ArrayRepeat { slot, val, .. } => *slot != bslot && ok_expr(val, bslot),
            ParReduce {
                iter_slot,
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                *iter_slot != bslot
                    && ok_expr(start, bslot)
                    && ok_expr(end, bslot)
                    && ok_expr(init, bslot)
                    && ok_expr(body_expr, bslot)
            }
            other => {
                let rewrite_recurses = matches!(
                    other,
                    Binary { .. } | Unary { .. } | Call { .. } | StdCall { .. }
                );
                (rewrite_recurses || !contains_slot(other, bslot))
                    && crate::sir_verify::expr_children(other)
                        .all(|child| ok_expr(child, bslot))
            }
        }
    }

    stmts.iter().all(|stmt| match stmt {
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
        SirStmt::Expr(expr) | SirStmt::Return(Some(expr)) => ok_expr(expr, bslot),
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => *base_slot != bslot && ok_expr(idx, bslot) && ok_expr(val, bslot),
        SirStmt::FieldAssign {
            base_slot, val, ..
        } => *base_slot != bslot && ok_expr(val, bslot),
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
            iter_slot,
            start,
            end,
            body,
            ..
        } => {
            *iter_slot != bslot
                && ok_expr(start, bslot)
                && ok_expr(end, bslot)
                && buf_is_strictly_local(body, bslot)
        }
        SirStmt::While { cond, body } => {
            ok_expr(cond, bslot) && buf_is_strictly_local(body, bslot)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            ok_expr(scrut, bslot)
                && cases.iter().all(|(_, body)| buf_is_strictly_local(body, bslot))
                && buf_is_strictly_local(default_body, bslot)
        }
        SirStmt::TailCallSelf { args } => args.iter().all(|arg| ok_expr(arg, bslot)),
        SirStmt::Prefetch { base_slot, idx } => {
            *base_slot != bslot && ok_expr(idx, bslot)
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
            buf_is_strictly_local(&block.stmts, bslot)
                && match &block.term {
                    crate::ast::SirCfgTerm::Branch { cond, .. } => ok_expr(cond, bslot),
                    crate::ast::SirCfgTerm::Return(Some(expr)) => ok_expr(expr, bslot),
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
            } if args.len() == 3 && matches!(args[0], SirExpr::Var(s) if s == bslot) => {
                let fallback = rw_e(args.pop().unwrap(), bslot, arr_slot, len);
                let idx = rw_e(args.pop().unwrap(), bslot, arr_slot, len);
                SirExpr::SafeGetOr {
                    base_slot: arr_slot,
                    len,
                    idx: Box::new(idx),
                    fallback: Box::new(fallback),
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
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start: rw_e(start, bslot, arr_slot, len),
                end: rw_e(end, bslot, arr_slot, len),
                body: rewrite_promoted_buf(body, bslot, arr_slot, len),
                is_parallel,
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond: rw_e(cond, bslot, arr_slot, len),
                body: rewrite_promoted_buf(body, bslot, arr_slot, len),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut: rw_e(scrut, bslot, arr_slot, len),
                cases: cases
                    .into_iter()
                    .map(|(values, body)| {
                        (values, rewrite_promoted_buf(body, bslot, arr_slot, len))
                    })
                    .collect(),
                default_body: rewrite_promoted_buf(default_body, bslot, arr_slot, len),
            }),
            SirStmt::CfgGraph { entry, blocks } => out.push(SirStmt::CfgGraph {
                entry,
                blocks: blocks
                    .into_iter()
                    .map(|block| SirCfgBlock {
                        id: block.id,
                        stmts: rewrite_promoted_buf(block.stmts, bslot, arr_slot, len),
                        term: match block.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: rw_e(cond, bslot, arr_slot, len),
                                then_bb,
                                else_bb,
                            },
                            SirCfgTerm::Return(Some(expr)) => {
                                SirCfgTerm::Return(Some(rw_e(expr, bslot, arr_slot, len)))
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
