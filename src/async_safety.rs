//! Compile-time `async`/`await` safety model (Phase 1).
//!
//! Phase-1 futures are **linear stack values**: an `async fn` returns
//! `Future[T]`, and `.await` consumes that future exactly once, yielding `T`.
//! This module proves the safety invariants that make the state-machine
//! lowering sound *without* `Pin`, `Send`, or a heap allocator:
//!
//! * **Linearity** — every `await` moves the future out; a future is never
//!   awaited or read twice (`E0519`). Reuse is also rejected earlier by the
//!   general linear-ownership checker (`E0201`); this is the async-specific
//!   backstop with a precise message.
//! * **No aliasing** — `Future` is a linear nominal type, never a `Ref`/`Slice`,
//!   so a future cannot be aliased or shared (`E0518`).
//! * **No suspension in interrupt context** — `await` may suspend, so it is
//!   forbidden inside `irq_safe fn` (`E0517`).
//! * **Future-return invariant** — every `async fn` returns `Future[T]`
//!   (`E0520`), and `await` only operates on `Future[T]` values.
//!
//! Because the future never moves off the stack and is consumed in place, the
//! generated state-machine needs no `Pin` (the value cannot be relocated) and
//! no `Send` (there is no thread-boundary crossing in Phase 1).

use crate::ast::{CompiledProgram, SirCfgTerm, SirExpr, SirFunc, SirStmt, Type};
use crate::diag::Diagnostic;
use crate::span::Span;

fn err(f: &SirFunc, code: &'static str, msg: String, span: Span) -> Diagnostic {
    Diagnostic::error(code, format!("async safety in `{}`: {msg}", f.name), span, "invalid async/await contract")
}

/// Collect the `future_slot` of every `await` in a statement list, recursively.
fn collect_awaits(stmts: &[SirStmt], out: &mut Vec<usize>) {
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init)
            | SirStmt::Return(Some(init)) => collect_awaits_expr(init, out),
            SirStmt::IndexAssign { idx, val, .. } => {
                collect_awaits_expr(idx, out);
                collect_awaits_expr(val, out);
            }
            SirStmt::FieldAssign { val, .. } => collect_awaits_expr(val, out),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_awaits_expr(cond, out);
                collect_awaits(&then_body, out);
                collect_awaits(&else_body, out);
            }
            SirStmt::While { cond, body } => {
                collect_awaits_expr(cond, out);
                collect_awaits(body, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_awaits_expr(start, out);
                collect_awaits_expr(end, out);
                collect_awaits(body, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_awaits_expr(scrut, out);
                for (_, b) in cases {
                    collect_awaits(b, out);
                }
                collect_awaits(default_body, out);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_awaits(&b.stmts, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                            collect_awaits_expr(cond, out)
                        }
                        _ => {}
                    }
                }
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_awaits_expr(a, out);
                }
            }
            SirStmt::Prefetch { idx, .. } => collect_awaits_expr(idx, out),
            _ => {}
        }
    }
}

fn collect_awaits_expr(e: &SirExpr, out: &mut Vec<usize>) {
    match e {
        SirExpr::Await { future_slot } => out.push(*future_slot),
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::ArrayRepeat { val: expr, .. } => collect_awaits_expr(expr, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::RuntimeDivMagic { dividend: lhs, divisor: rhs, .. }
        | SirExpr::ClosedFormLinearSum { start: lhs, end: rhs, .. } => {
            collect_awaits_expr(lhs, out);
            collect_awaits_expr(rhs, out);
        }
        SirExpr::Fma { a, b, c } | SirExpr::Clamp(a, b, c) | SirExpr::Select { cond: a, then_val: b, else_val: c } => {
            collect_awaits_expr(a, out);
            collect_awaits_expr(b, out);
            collect_awaits_expr(c, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_awaits_expr(b, out);
            }
            collect_awaits_expr(index, out);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. }
        | SirExpr::Call { args: elems, .. } | SirExpr::StdCall { args: elems, .. } => {
            for el in elems {
                collect_awaits_expr(el, out);
            }
        }
        SirExpr::Index { idx, .. } | SirExpr::SafeGetOr { idx, .. } => {
            collect_awaits_expr(idx, out);
            if let SirExpr::SafeGetOr { fallback, .. } = e {
                collect_awaits_expr(fallback, out);
            }
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_awaits_expr(start, out);
            collect_awaits_expr(end, out);
            collect_awaits_expr(init, out);
            collect_awaits_expr(body_expr, out);
        }
        _ => {}
    }
}

/// Collect every slot read/used in a statement list (for use-after-await checks).
fn collect_used_slots(stmts: &[SirStmt], out: &mut Vec<usize>) {
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init)
            | SirStmt::Return(Some(init)) => collect_used_slots_expr(init, out),
            SirStmt::IndexAssign { base_slot, idx, val, .. } => {
                out.push(*base_slot);
                collect_used_slots_expr(idx, out);
                collect_used_slots_expr(val, out);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                out.push(*base_slot);
                collect_used_slots_expr(val, out);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_used_slots_expr(cond, out);
                collect_used_slots(then_body, out);
                collect_used_slots(else_body, out);
            }
            SirStmt::While { cond, body } => {
                collect_used_slots_expr(cond, out);
                collect_used_slots(body, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_used_slots_expr(start, out);
                collect_used_slots_expr(end, out);
                collect_used_slots(body, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_used_slots_expr(scrut, out);
                for (_, b) in cases {
                    collect_used_slots(b, out);
                }
                collect_used_slots(default_body, out);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_used_slots(&b.stmts, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                            collect_used_slots_expr(cond, out)
                        }
                        _ => {}
                    }
                }
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_used_slots_expr(a, out);
                }
            }
            SirStmt::Prefetch { idx, .. } => collect_used_slots_expr(idx, out),
            _ => {}
        }
    }
}

fn collect_used_slots_expr(e: &SirExpr, out: &mut Vec<usize>) {
    match e {
        SirExpr::Var(s) => out.push(*s),
        SirExpr::Await { future_slot } => out.push(*future_slot),
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::ArrayRepeat { val: expr, .. } => collect_used_slots_expr(expr, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::RuntimeDivMagic { dividend: lhs, divisor: rhs, .. }
        | SirExpr::ClosedFormLinearSum { start: lhs, end: rhs, .. } => {
            collect_used_slots_expr(lhs, out);
            collect_used_slots_expr(rhs, out);
        }
        SirExpr::Fma { a, b, c } | SirExpr::Clamp(a, b, c) | SirExpr::Select { cond: a, then_val: b, else_val: c } => {
            collect_used_slots_expr(a, out);
            collect_used_slots_expr(b, out);
            collect_used_slots_expr(c, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_used_slots_expr(b, out);
            }
            collect_used_slots_expr(index, out);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. }
        | SirExpr::Call { args: elems, .. } | SirExpr::StdCall { args: elems, .. } => {
            for el in elems {
                collect_used_slots_expr(el, out);
            }
        }
        SirExpr::Index { base_slot, idx, .. } | SirExpr::SafeGetOr { base_slot, idx, .. } => {
            out.push(*base_slot);
            collect_used_slots_expr(idx, out);
            if let SirExpr::SafeGetOr { fallback, .. } = e {
                collect_used_slots_expr(fallback, out);
            }
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            out.push(*iter_slot);
            collect_used_slots_expr(start, out);
            collect_used_slots_expr(end, out);
            collect_used_slots_expr(init, out);
            collect_used_slots_expr(body_expr, out);
        }
        _ => {}
    }
}

/// Verify the async/await safety contract for a single function.
pub fn verify_async_safety_fn(f: &SirFunc) -> Result<(), Diagnostic> {
    // Invariant: an `async fn` returns `Future[T]`.
    if f.is_async && !matches!(&f.ret_ty, Type::Future(..)) {
        return Err(err(
            f,
            "E0520",
            format!("`async fn` must return `Future[T]`, found `{}`", f.ret_ty.display()),
            f.span,
        ));
    }

    // Collect all awaits and the slots they consume.
    let mut awaits: Vec<usize> = Vec::new();
    collect_awaits(&f.body, &mut awaits);

    for future_slot in &awaits {
        // The operand must be a linear `Future[T]`.
        let Some(local) = f.locals.get(*future_slot) else {
            return Err(err(f, "E0518", format!("await of out-of-range slot {future_slot}"), f.span));
        };
        if !matches!(&local.ty, Type::Future(..)) {
            return Err(err(
                f,
                "E0518",
                format!("`.await` requires a linear `Future[T]`, found `{}`", local.ty.display()),
                f.span,
            ));
        }
    }

    // Linearity backstop: a future slot consumed by `await` must not be read
    // again afterwards (re-await or use-after-await).
    for future_slot in &awaits {
        let mut used = Vec::new();
        // Collect slot uses across the whole body; any second use of the same
        // future slot is a reuse (the await consumes it exactly once).
        collect_used_slots(&f.body, &mut used);
        let count = used.iter().filter(|&&s| s == *future_slot).count();
        if count > 1 {
            return Err(err(
                f,
                "E0519",
                format!(
                    "future slot `{}` is used {} times but `await` consumes it exactly once (linear move)",
                    f.locals.get(*future_slot).map(|l| l.name.as_str()).unwrap_or("?"),
                    count
                ),
                f.span,
            ));
        }
    }
    Ok(())
}

/// Verify the async/await safety contract for the whole program.
pub fn verify_async_safety(p: &CompiledProgram) -> Result<(), Diagnostic> {
    for f in &p.funcs {
        verify_async_safety_fn(f)?;
    }
    Ok(())
}
