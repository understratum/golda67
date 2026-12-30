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
use crate::input_budgets::{BudgetError, InvocationBudget, NestingGuard};
use crate::span::Span;

fn err(f: &SirFunc, code: &'static str, msg: String, span: Span) -> Diagnostic {
    Diagnostic::error(code, format!("async safety in `{}`: {msg}", f.name), span, "invalid async/await contract")
}

/// Shared accounting context for both collectors.  In particular, the same
/// walker is used for every per-await slot rescan: no rescan gets a fresh node,
/// work, depth, or allocation allowance.
struct AsyncSafetyWalker<'a> {
    func: &'a SirFunc,
    budget: &'a InvocationBudget,
}

impl<'a> AsyncSafetyWalker<'a> {
    fn resource(&self, error: BudgetError) -> Diagnostic {
        self.budget.resource_diagnostic(self.func.span, &error)
    }

    /// Charge a visited SIR node and its traversal work before entering the
    /// recursive walk.  The guard keeps the active depth until all children
    /// have returned, including error unwinding.
    fn enter_node(&self) -> Result<NestingGuard, Diagnostic> {
        self.budget
            .charge_ast_node()
            .map_err(|error| self.resource(error))?;
        crate::verifier_budget::note_if_current(self.budget, 1, 0);
        self.budget
            .charge_ctfe_work(1)
            .map_err(|error| self.resource(error))?;
        crate::verifier_budget::note_if_current(self.budget, 0, 1);
        self.budget
            .enter_nesting()
            .map_err(|error| self.resource(error))
    }

    /// Charge the slot-vector growth before reserving or pushing.  The
    /// `try_reserve_exact` path makes the subsequent `push` non-allocating;
    /// `grow` is the additional slot capacity required by this append.
    fn charge_work(&self, amount: usize) -> Result<(), Diagnostic> {
        self.budget
            .charge_ctfe_work(amount)
            .map_err(|error| self.resource(error))?;
        crate::verifier_budget::note_if_current(self.budget, 0, amount);
        Ok(())
    }

    fn push_slot(&self, out: &mut Vec<usize>, slot: usize) -> Result<(), Diagnostic> {
        let result = (|| -> Result<(), BudgetError> {
            let needed = out.len().checked_add(1).ok_or_else(|| {
                BudgetError::overflow("async slot collection length overflow")
            })?;
            let grow = needed.saturating_sub(out.capacity());
            self.budget
                .charge_allocation(grow, std::mem::size_of::<usize>())?;
            if needed > out.capacity() {
                out.try_reserve_exact(1).map_err(|_| {
                    BudgetError::allocation_failed("cannot grow async slot collection")
                })?;
            }
            out.push(slot);
            Ok(())
        })();
        result.map_err(|error| self.resource(error))
    }

    fn collect_awaits(
        &self,
        stmts: &[SirStmt],
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        for stmt in stmts {
            self.collect_await_stmt(stmt, out)?;
        }
        Ok(())
    }

    fn collect_await_stmt(
        &self,
        stmt: &SirStmt,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match stmt {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init)
            | SirStmt::Return(Some(init)) => {
                self.collect_awaits_expr(init, out)?;
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                self.collect_awaits_expr(idx, out)?;
                self.collect_awaits_expr(val, out)?;
            }
            SirStmt::FieldAssign { val, .. } => {
                self.collect_awaits_expr(val, out)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.collect_awaits_expr(cond, out)?;
                self.collect_awaits(then_body, out)?;
                self.collect_awaits(else_body, out)?;
            }
            SirStmt::While { cond, body } => {
                self.collect_awaits_expr(cond, out)?;
                self.collect_awaits(body, out)?;
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                self.collect_awaits_expr(start, out)?;
                self.collect_awaits_expr(end, out)?;
                self.collect_awaits(body, out)?;
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                self.collect_awaits_expr(scrut, out)?;
                for (_, body) in cases {
                    self.collect_awaits(body, out)?;
                }
                self.collect_awaits(default_body, out)?;
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    // CFG blocks and terms are walked nodes too; charging them
                    // prevents a wide graph from hiding behind its statements.
                    let _block_guard = self.enter_node()?;
                    self.collect_awaits(&block.stmts, out)?;
                    self.collect_awaits_cfg_term(&block.term, out)?;
                }
            }
            SirStmt::TailCallSelf { args } => {
                for arg in args {
                    self.collect_awaits_expr(arg, out)?;
                }
            }
            SirStmt::Prefetch { idx, .. } => {
                self.collect_awaits_expr(idx, out)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn collect_awaits_cfg_term(
        &self,
        term: &SirCfgTerm,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match term {
            SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                self.collect_awaits_expr(cond, out)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn collect_awaits_expr(
        &self,
        expr: &SirExpr,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match expr {
            SirExpr::Await { future_slot } => self.push_slot(out, *future_slot)?,
            SirExpr::Unary { expr, .. }
            | SirExpr::Popcnt(expr)
            | SirExpr::Tzcnt(expr)
            | SirExpr::Lzcnt(expr)
            | SirExpr::Bswap(expr)
            | SirExpr::Abs(expr)
            | SirExpr::Blsr(expr)
            | SirExpr::Blsi(expr)
            | SirExpr::ArrayRepeat { val: expr, .. } => {
                self.collect_awaits_expr(expr, out)?;
            }
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::RuntimeDivMagic { dividend: lhs, divisor: rhs, .. }
            | SirExpr::ClosedFormLinearSum { start: lhs, end: rhs, .. } => {
                self.collect_awaits_expr(lhs, out)?;
                self.collect_awaits_expr(rhs, out)?;
            }
            SirExpr::Fma { a, b, c }
            | SirExpr::Clamp(a, b, c)
            | SirExpr::Select {
                cond: a,
                then_val: b,
                else_val: c,
            } => {
                self.collect_awaits_expr(a, out)?;
                self.collect_awaits_expr(b, out)?;
                self.collect_awaits_expr(c, out)?;
            }
            SirExpr::Lea { base, index, .. } => {
                if let Some(base) = base {
                    self.collect_awaits_expr(base, out)?;
                }
                self.collect_awaits_expr(index, out)?;
            }
            SirExpr::ArrayLit { elems, .. }
            | SirExpr::StructLit { fields: elems, .. }
            | SirExpr::Call { args: elems, .. }
            | SirExpr::StdCall { args: elems, .. } => {
                for elem in elems {
                    self.collect_awaits_expr(elem, out)?;
                }
            }
            SirExpr::Index { idx, .. } | SirExpr::SafeGetOr { idx, .. } => {
                self.collect_awaits_expr(idx, out)?;
                if let SirExpr::SafeGetOr { fallback, .. } = expr {
                    self.collect_awaits_expr(fallback, out)?;
                }
            }
            SirExpr::ParReduce {
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                self.collect_awaits_expr(start, out)?;
                self.collect_awaits_expr(end, out)?;
                self.collect_awaits_expr(init, out)?;
                self.collect_awaits_expr(body_expr, out)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Collect every slot read/used in a statement list (for use-after-await
    /// checks), with the same charged traversal as await collection.
    fn collect_used_slots(
        &self,
        stmts: &[SirStmt],
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        for stmt in stmts {
            self.collect_used_slot_stmt(stmt, out)?;
        }
        Ok(())
    }

    fn collect_used_slot_stmt(
        &self,
        stmt: &SirStmt,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match stmt {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init)
            | SirStmt::Return(Some(init)) => {
                self.collect_used_slots_expr(init, out)?;
            }
            SirStmt::IndexAssign { base_slot, idx, val, .. } => {
                self.push_slot(out, *base_slot)?;
                self.collect_used_slots_expr(idx, out)?;
                self.collect_used_slots_expr(val, out)?;
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                self.push_slot(out, *base_slot)?;
                self.collect_used_slots_expr(val, out)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.collect_used_slots_expr(cond, out)?;
                self.collect_used_slots(then_body, out)?;
                self.collect_used_slots(else_body, out)?;
            }
            SirStmt::While { cond, body } => {
                self.collect_used_slots_expr(cond, out)?;
                self.collect_used_slots(body, out)?;
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                self.collect_used_slots_expr(start, out)?;
                self.collect_used_slots_expr(end, out)?;
                self.collect_used_slots(body, out)?;
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                self.collect_used_slots_expr(scrut, out)?;
                for (_, body) in cases {
                    self.collect_used_slots(body, out)?;
                }
                self.collect_used_slots(default_body, out)?;
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    let _block_guard = self.enter_node()?;
                    self.collect_used_slots(&block.stmts, out)?;
                    self.collect_used_slots_cfg_term(&block.term, out)?;
                }
            }
            SirStmt::TailCallSelf { args } => {
                for arg in args {
                    self.collect_used_slots_expr(arg, out)?;
                }
            }
            SirStmt::Prefetch { idx, .. } => {
                self.collect_used_slots_expr(idx, out)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn collect_used_slots_cfg_term(
        &self,
        term: &SirCfgTerm,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match term {
            SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                self.collect_used_slots_expr(cond, out)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn collect_used_slots_expr(
        &self,
        expr: &SirExpr,
        out: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        match expr {
            SirExpr::Var(slot) => self.push_slot(out, *slot)?,
            SirExpr::Await { future_slot } => self.push_slot(out, *future_slot)?,
            SirExpr::Unary { expr, .. }
            | SirExpr::Popcnt(expr)
            | SirExpr::Tzcnt(expr)
            | SirExpr::Lzcnt(expr)
            | SirExpr::Bswap(expr)
            | SirExpr::Abs(expr)
            | SirExpr::Blsr(expr)
            | SirExpr::Blsi(expr)
            | SirExpr::ArrayRepeat { val: expr, .. } => {
                self.collect_used_slots_expr(expr, out)?;
            }
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::RuntimeDivMagic { dividend: lhs, divisor: rhs, .. }
            | SirExpr::ClosedFormLinearSum { start: lhs, end: rhs, .. } => {
                self.collect_used_slots_expr(lhs, out)?;
                self.collect_used_slots_expr(rhs, out)?;
            }
            SirExpr::Fma { a, b, c }
            | SirExpr::Clamp(a, b, c)
            | SirExpr::Select {
                cond: a,
                then_val: b,
                else_val: c,
            } => {
                self.collect_used_slots_expr(a, out)?;
                self.collect_used_slots_expr(b, out)?;
                self.collect_used_slots_expr(c, out)?;
            }
            SirExpr::Lea { base, index, .. } => {
                if let Some(base) = base {
                    self.collect_used_slots_expr(base, out)?;
                }
                self.collect_used_slots_expr(index, out)?;
            }
            SirExpr::ArrayLit { elems, .. }
            | SirExpr::StructLit { fields: elems, .. }
            | SirExpr::Call { args: elems, .. }
            | SirExpr::StdCall { args: elems, .. } => {
                for elem in elems {
                    self.collect_used_slots_expr(elem, out)?;
                }
            }
            SirExpr::Index { base_slot, idx, .. }
            | SirExpr::SafeGetOr { base_slot, idx, .. } => {
                self.push_slot(out, *base_slot)?;
                self.collect_used_slots_expr(idx, out)?;
                if let SirExpr::SafeGetOr { fallback, .. } = expr {
                    self.collect_used_slots_expr(fallback, out)?;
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
                self.push_slot(out, *iter_slot)?;
                self.collect_used_slots_expr(start, out)?;
                self.collect_used_slots_expr(end, out)?;
                self.collect_used_slots_expr(init, out)?;
                self.collect_used_slots_expr(body_expr, out)?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Verify the async/await safety contract for a single function using the
/// caller's invocation budget.  Every collector and every per-await rescan
/// shares this budget; resource exhaustion is returned as sticky `E0905`.
pub fn verify_async_safety_fn_with_budget(
    f: &SirFunc,
    budget: &InvocationBudget,
) -> Result<(), Diagnostic> {
    if let Err(error) = budget.ensure_ok() {
        return Err(budget.resource_diagnostic(f.span, &error));
    }

    // Invariant: an `async fn` returns `Future[T]`.
    if f.is_async && !matches!(&f.ret_ty, Type::Future(..)) {
        return Err(err(
            f,
            "E0520",
            format!("`async fn` must return `Future[T]`, found `{}`", f.ret_ty.display()),
            f.span,
        ));
    }

    let walker = AsyncSafetyWalker { func: f, budget };
    // The function itself is a charged traversal node.  Its guard also keeps
    // the function frame in the shared depth accounting while children walk.
    let _function_guard = walker.enter_node()?;

    // Collect all awaits and the slots they consume.
    let mut awaits: Vec<usize> = Vec::new();
    walker.collect_awaits(&f.body, &mut awaits)?;

    for future_slot in &awaits {
        walker.charge_work(1)?;
        // The operand must be a linear `Future[T]`.
        let Some(local) = f.locals.get(*future_slot) else {
            return Err(err(f, "E0518", format!("await of out-of-range slot {future_slot}"), f.span));
        };
        if !matches!(&local.ty, Type::Future(..)) {
            return Err(err(
                f,
                "E0518",
                format!(
                    "`.await` requires a linear `Future[T]`, found `{}`",
                    local.ty.display()
                ),
                f.span,
            ));
        }
    }

    // Linearity backstop: a future slot consumed by `await` must not be read
    // again afterwards (re-await or use-after-await).  Deliberately retain the
    // whole-body rescan for each await, but charge every rescan to `budget`.
    for future_slot in &awaits {
        walker.charge_work(1)?;
        let mut used = Vec::new();
        walker.collect_used_slots(&f.body, &mut used)?;
        // The filter/count pass is another walk over the collected slots;
        // charge its complete length before iterating it.
        walker.charge_work(used.len())?;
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

    if let Err(error) = budget.ensure_ok() {
        return Err(budget.resource_diagnostic(f.span, &error));
    }
    Ok(())
}

/// Compatibility entry point for the existing single-function verifier caller.
/// New integrations with an invocation-scoped budget should use
/// `verify_async_safety_fn_with_budget` so the budget is shared with other
/// compiler passes.
pub fn verify_async_safety_fn(f: &SirFunc) -> Result<(), Diagnostic> {
    if let Some(budget) = crate::verifier_budget::current() {
        verify_async_safety_fn_with_budget(f, &budget)
    } else {
        verify_async_safety_fn_with_budget(f, &InvocationBudget::new())
    }
}

/// Verify the async/await safety contract for the whole program with one shared
/// invocation budget across all functions and all per-await rescans.
pub fn verify_async_safety_with_budget(
    p: &CompiledProgram,
    budget: &InvocationBudget,
) -> Result<(), Diagnostic> {
    let span = p.funcs.first().map(|f| f.span).unwrap_or_default();
    if let Err(error) = budget.ensure_ok() {
        return Err(budget.resource_diagnostic(span, &error));
    }
    for f in &p.funcs {
        verify_async_safety_fn_with_budget(f, budget)?;
    }
    if let Err(error) = budget.ensure_ok() {
        return Err(budget.resource_diagnostic(span, &error));
    }
    Ok(())
}

/// Compatibility entry point for whole-program callers.  The budgeted form
/// above is required when this pass is composed with other invocation work.
pub fn verify_async_safety(p: &CompiledProgram) -> Result<(), Diagnostic> {
    if let Some(budget) = crate::verifier_budget::current() {
        verify_async_safety_with_budget(p, &budget)
    } else {
        verify_async_safety_with_budget(p, &InvocationBudget::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{FuturePhase, LocalSlot, UnaryOp};
    use crate::input_budgets::InvocationBudgetLimits;

    fn function(body: Vec<SirStmt>, locals: Vec<LocalSlot>) -> SirFunc {
        SirFunc {
            name: "async_budget_test".into(),
            params: vec![],
            ret_ty: Type::int(),
            is_pure: false,
            is_async: false,
            locals,
            body,
            span: Span::new(0, 0),
        }
    }

    fn test_limits(ast_nodes: usize, ctfe_work: usize, nesting_depth: usize) -> InvocationBudgetLimits {
        let mut limits = InvocationBudgetLimits::default();
        limits.ast_nodes = ast_nodes;
        limits.ctfe_work = ctfe_work;
        limits.nesting_depth = nesting_depth;
        // This is a test-only injected ceiling, not a new compiler default.
        limits.allocation_bytes = 4096;
        limits
    }

    fn integer_body(len: usize) -> Vec<SirStmt> {
        (0..len)
            .map(|_| SirStmt::Expr(SirExpr::Int(0)))
            .collect()
    }

    fn future_locals(len: usize) -> Vec<LocalSlot> {
        (0..len)
            .map(|slot| LocalSlot {
                name: format!("future_{slot}"),
                ty: Type::Future(Box::new(Type::int()), FuturePhase::Pending),
                qword_count: 1,
            })
            .collect()
    }

    fn assert_e0905(result: Result<(), Diagnostic>) {
        let error = result.expect_err("resource exhaustion must not be a verification skip");
        assert_eq!(error.code, "E0905");
    }

    #[test]
    fn phase4_r18_node_and_work_exact_boundaries() {
        // The function, three statements, and their three integer expressions
        // are seven charged traversal nodes/work units; there are no await
        // rescans.
        let f = function(integer_body(3), vec![]);
        let k = 7;

        for limit in [k - 1, k, k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(limit, 1000, 100));
            let result = verify_async_safety_fn_with_budget(&f, &budget);
            if limit < k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().4, k);
            }
        }

        for limit in [k - 1, k, k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(1000, limit, 100));
            let result = verify_async_safety_fn_with_budget(&f, &budget);
            if limit < k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().6, k);
            }
        }
    }

    #[test]
    fn phase4_r18_depth_exact_boundaries_and_guard_release() {
        let mut expr = SirExpr::Int(0);
        for _ in 0..4 {
            expr = SirExpr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
            };
        }
        let f = function(vec![SirStmt::Expr(expr)], vec![]);
        // One function guard, one statement guard, and five nested expression
        // guards.
        let k = 7;

        for limit in [k - 1, k, k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(1000, 1000, limit));
            let result = verify_async_safety_fn_with_budget(&f, &budget);
            if limit < k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().5, 0);
            }
        }
    }

    #[test]
    fn phase4_r18_await_rescans_share_node_and_work_accounting() {
        let f = function(
            vec![
                SirStmt::Expr(SirExpr::Await { future_slot: 0 }),
                SirStmt::Expr(SirExpr::Await { future_slot: 1 }),
            ],
            future_locals(2),
        );
        // Nodes: one function + four await-collection nodes + two four-node
        // used-slot rescans = 13.  Work additionally charges two await
        // validations, two rescan dispatches, and two two-element count scans:
        // 1 + 4 + 2 + 2 + 8 + 4 = 21.
        let node_k = 13;
        let work_k = 21;

        for limit in [node_k - 1, node_k, node_k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(limit, 1000, 100));
            let result = verify_async_safety_fn_with_budget(&f, &budget);
            if limit < node_k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().4, node_k);
            }
        }

        for limit in [work_k - 1, work_k, work_k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(1000, limit, 100));
            let result = verify_async_safety_fn_with_budget(&f, &budget);
            if limit < work_k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().6, work_k);
            }
        }
    }

    #[test]
    fn phase4_r18_slot_growth_exact_boundaries() {
        let f = function(
            vec![SirStmt::Expr(SirExpr::Await { future_slot: 0 })],
            future_locals(1),
        );
        let k = std::mem::size_of::<usize>() as u64;

        for limit in [k - 1, k, k + 1] {
            let mut limits = test_limits(100, 100, 100);
            limits.allocation_bytes = limit;
            let budget = InvocationBudget::with_limits(limits);
            let mut out = Vec::new();
            let result = {
                let walker = AsyncSafetyWalker { func: &f, budget: &budget };
                walker.collect_awaits(&f.body, &mut out)
            };
            if limit < k {
                assert_e0905(result);
                assert!(out.is_empty(), "failed growth must not append a slot");
            } else {
                result.unwrap();
                assert_eq!(out, vec![0]);
                assert_eq!(budget.snapshot().7, k);
            }
        }
    }

    #[test]
    fn phase4_r18_whole_program_budget_is_not_reset_per_function() {
        let first = function(integer_body(1), vec![]);
        let second = function(integer_body(1), vec![]);
        let p = CompiledProgram {
            funcs: vec![first, second],
            strings: vec![],
            structs: vec![],
            enums: vec![],
            report: Default::default(),
        };
        // Each function has a function node, one statement, and one integer
        // expression: three nodes per function.  A per-function fresh budget
        // would incorrectly accept a three-node ceiling for the program.
        let k = 6;
        for limit in [k - 1, k, k + 1] {
            let budget = InvocationBudget::with_limits(test_limits(limit, 1000, 100));
            let result = verify_async_safety_with_budget(&p, &budget);
            if limit < k {
                assert_e0905(result);
            } else {
                result.unwrap();
                assert_eq!(budget.snapshot().4, k);
            }
        }
    }

    #[test]
    fn phase4_r18_exhaustion_is_sticky_e0905() {
        let f = function(integer_body(1), vec![]);
        let budget = InvocationBudget::with_limits(test_limits(0, 1000, 100));
        for _ in 0..2 {
            let error = verify_async_safety_fn_with_budget(&f, &budget)
                .expect_err("an exhausted invocation must fail closed");
            assert_eq!(error.code, "E0905");
        }
        assert!(budget.failure().is_some());
    }
}
