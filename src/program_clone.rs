//! Budgeted deep-clone accounting for owned compiler programs.
//!
//! The measurement in this module is deliberately separate from the derived
//! `Clone` implementation.  A budgeted caller gets a read-only pre-clone walk,
//! a single checked allocation charge, and only then the ordinary value clone.
//! The legacy `Clone` implementation remains the compatibility path.

use std::mem::size_of;

use crate::ast::{
    CompiledProgram, EnumDef, LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    StructDef, SuperoptReport, Type,
};
use crate::input_budgets::{BudgetError, InvocationBudget, NestingGuard};

/// A read-only walk which computes a conservative owned-allocation bound.
///
/// Vec and String capacities are used because they bound the allocations made
/// by the standard derived Clone implementations without relying on their
/// current capacity choice.  Inline fields are counted only when their owner
/// is itself heap allocated (a Vec slot or a Box payload).  Thus the root
/// CompiledProgram and inline struct fields are not charged a second time.
/// Allocator metadata and padding are outside this logical budget unit.
struct CloneWalk<'a> {
    budget: &'a InvocationBudget,
    bytes: usize,
}

impl<'a> CloneWalk<'a> {
    fn new(budget: &'a InvocationBudget) -> Self {
        Self { budget, bytes: 0 }
    }

    fn add(&mut self, amount: usize) -> Result<(), BudgetError> {
        self.bytes = self.bytes.checked_add(amount).ok_or_else(|| {
            BudgetError::overflow("compiled-program clone byte-size overflow")
        })?;
        Ok(())
    }

    fn add_slots<T>(&mut self, values: &Vec<T>) -> Result<(), BudgetError> {
        let bytes = values.capacity().checked_mul(size_of::<T>()).ok_or_else(|| {
            BudgetError::overflow("compiled-program clone vector-size overflow")
        })?;
        self.add(bytes)
    }

    /// Charge one real traversal node and hold the nesting guard for all of
    /// its children.  No temporary worklist is allocated by this walk.
    fn node(&self) -> Result<NestingGuard, BudgetError> {
        let guard = self.budget.enter_nesting()?;
        self.budget.charge_ast_node()?;
        self.budget.charge_ctfe_work(1)?;
        Ok(guard)
    }

    fn string(&mut self, value: &String) -> Result<(), BudgetError> {
        self.add(value.capacity())
    }

    fn boxed_type(&mut self, value: &Box<Type>) -> Result<(), BudgetError> {
        self.add(size_of::<Type>())?;
        self.ty(value)
    }

    fn boxed_expr(&mut self, value: &Box<SirExpr>) -> Result<(), BudgetError> {
        self.add(size_of::<SirExpr>())?;
        self.expr(value)
    }

    fn optional_boxed_expr(
        &mut self,
        value: &Option<Box<SirExpr>>,
    ) -> Result<(), BudgetError> {
        if let Some(value) = value {
            self.boxed_expr(value)?;
        }
        Ok(())
    }

    fn ty(&mut self, ty: &Type) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        match ty {
            Type::DeviceCap(name)
            | Type::IrqCap(name)
            | Type::Sret(name)
            | Type::Struct(name)
            | Type::Enum(name) => self.string(name)?,
            Type::Chan(inner, _)
            | Type::Future(inner, _)
            | Type::Ref(inner)
            | Type::Array(inner, _) => self.boxed_type(inner)?,
            Type::AbiWord { view, .. } => self.boxed_type(view)?,
            Type::Slice { elem, .. } => self.boxed_type(elem)?,
            _ => {}
        }
        Ok(())
    }

    fn expr(&mut self, expr: &SirExpr) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        use SirExpr::*;
        match expr {
            Binary { lhs, rhs, .. } | FloatBin { lhs, rhs, .. } => {
                self.boxed_expr(lhs)?;
                self.boxed_expr(rhs)?;
            }
            Fma { a, b, c } | Clamp(a, b, c) | Select {
                cond: a,
                then_val: b,
                else_val: c,
            } => {
                self.boxed_expr(a)?;
                self.boxed_expr(b)?;
                self.boxed_expr(c)?;
            }
            RuntimeDivMagic { dividend, divisor, .. } => {
                self.boxed_expr(dividend)?;
                self.boxed_expr(divisor)?;
            }
            Unary { expr, .. }
            | Popcnt(expr)
            | Tzcnt(expr)
            | Lzcnt(expr)
            | Bswap(expr)
            | Abs(expr)
            | Blsr(expr)
            | Blsi(expr) => self.boxed_expr(expr)?,
            Rotl(a, b) | Rotr(a, b) | Min(a, b) | Max(a, b) | AndNot(a, b) => {
                self.boxed_expr(a)?;
                self.boxed_expr(b)?;
            }
            ClosedFormLinearSum { start, end, .. } => {
                self.boxed_expr(start)?;
                self.boxed_expr(end)?;
            }
            ClosedFormSquareSum { end } | ClosedFormXorZeroToN { end } => {
                self.boxed_expr(end)?;
            }
            Lea { base, index, .. } => {
                self.optional_boxed_expr(base)?;
                self.boxed_expr(index)?;
            }
            ArrayLit { elems, .. } | StructLit { fields: elems, .. } => {
                self.add_slots(elems)?;
                for elem in elems {
                    self.expr(elem)?;
                }
            }
            ArrayRepeat { val, .. } | Index { idx: val, .. } => self.boxed_expr(val)?,
            SafeGetOr { idx, fallback, .. } => {
                self.boxed_expr(idx)?;
                self.boxed_expr(fallback)?;
            }
            Call { func_name, args } => {
                self.string(func_name)?;
                self.add_slots(args)?;
                for arg in args {
                    self.expr(arg)?;
                }
            }
            StdCall { args, .. } => {
                self.add_slots(args)?;
                for arg in args {
                    self.expr(arg)?;
                }
            }
            ParReduce {
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                self.boxed_expr(start)?;
                self.boxed_expr(end)?;
                self.boxed_expr(init)?;
                self.boxed_expr(body_expr)?;
            }
            Int(_)
            | FloatBits(_)
            | Bool(_)
            | StrId(_)
            | Var(_)
            | FieldLoad { .. }
            | Await { .. } => {}
        }
        Ok(())
    }

    fn stmts(&mut self, values: &Vec<SirStmt>) -> Result<(), BudgetError> {
        self.add_slots(values)?;
        for value in values {
            self.stmt(value)?;
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &SirStmt) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        use SirStmt::*;
        match stmt {
            Let { init, .. }
            | Assign { val: init, .. }
            | FieldAssign { val: init, .. }
            | Expr(init)
            | Return(Some(init)) => self.expr(init)?,
            IndexAssign { idx, val, .. } => {
                self.expr(idx)?;
                self.expr(val)?;
            }
            If {
                cond,
                then_body,
                else_body,
            } => {
                self.expr(cond)?;
                self.stmts(then_body)?;
                self.stmts(else_body)?;
            }
            While { cond, body } => {
                self.expr(cond)?;
                self.stmts(body)?;
            }
            ForRange {
                start, end, body, ..
            } => {
                self.expr(start)?;
                self.expr(end)?;
                self.stmts(body)?;
            }
            Switch {
                scrut,
                cases,
                default_body,
            } => {
                self.expr(scrut)?;
                self.add_slots(cases)?;
                for (values, body) in cases {
                    self.add_slots(values)?;
                    self.stmts(body)?;
                }
                self.stmts(default_body)?;
            }
            Prefetch { idx, .. } => self.expr(idx)?,
            TailCallSelf { args } => {
                self.add_slots(args)?;
                for arg in args {
                    self.expr(arg)?;
                }
            }
            CfgGraph { blocks, .. } => {
                self.add_slots(blocks)?;
                for block in blocks {
                    self.block(block)?;
                }
            }
            Return(None) | SimdVecLoop { .. } | Break | Continue => {}
        }
        Ok(())
    }

    fn block(&mut self, block: &SirCfgBlock) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        self.stmts(&block.stmts)?;
        self.term(&block.term)
    }

    fn term(&mut self, term: &SirCfgTerm) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        match term {
            SirCfgTerm::Branch { cond, .. } => self.expr(cond)?,
            SirCfgTerm::Return(Some(cond)) => self.expr(cond)?,
            SirCfgTerm::Jump(_) | SirCfgTerm::Return(None) | SirCfgTerm::ExitCfg => {}
        }
        Ok(())
    }

    fn local(&mut self, local: &LocalSlot) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        self.string(&local.name)?;
        self.ty(&local.ty)
    }

    fn func(&mut self, func: &SirFunc) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        self.string(&func.name)?;
        self.add_slots(&func.params)?;
        for (name, ty, _) in &func.params {
            self.string(name)?;
            self.ty(ty)?;
        }
        self.ty(&func.ret_ty)?;
        self.add_slots(&func.locals)?;
        for local in &func.locals {
            self.local(local)?;
        }
        self.stmts(&func.body)
    }

    fn structure(&mut self, structure: &StructDef) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        self.string(&structure.name)?;
        self.add_slots(&structure.fields)?;
        for (name, ty) in &structure.fields {
            self.string(name)?;
            self.ty(ty)?;
        }
        Ok(())
    }

    fn enumeration(&mut self, enumeration: &EnumDef) -> Result<(), BudgetError> {
        let _guard = self.node()?;
        self.string(&enumeration.name)?;
        self.add_slots(&enumeration.variants)?;
        for (name, _) in &enumeration.variants {
            self.string(name)?;
        }
        Ok(())
    }

    fn report(&mut self, report: &SuperoptReport) -> Result<(), BudgetError> {
        self.add_slots(&report.notes)?;
        for note in &report.notes {
            let _guard = self.node()?;
            self.string(note)?;
        }
        Ok(())
    }

    fn program(&mut self, program: &CompiledProgram) -> Result<(), BudgetError> {
        self.add_slots(&program.funcs)?;
        for func in &program.funcs {
            self.func(func)?;
        }
        self.add_slots(&program.strings)?;
        for text in &program.strings {
            self.string(text)?;
        }
        self.add_slots(&program.structs)?;
        for structure in &program.structs {
            self.structure(structure)?;
        }
        self.add_slots(&program.enums)?;
        for enumeration in &program.enums {
            self.enumeration(enumeration)?;
        }
        self.report(&program.report)
    }
}

/// Measure the owned deep-clone bound and charge the traversal axes.
///
/// This method does not charge `allocation_bytes`; use
/// [`CompiledProgram::clone_with_budget`] for the complete operation.  The
/// returned value is a conservative logical upper bound, not a measurement of
/// physical allocator padding or process RSS.
pub(crate) fn checked_allocation_size(
    program: &CompiledProgram,
    budget: &InvocationBudget,
) -> Result<usize, BudgetError> {
    let result: Result<usize, BudgetError> = (|| {
        budget.ensure_ok()?;
        let mut walk = CloneWalk::new(budget);
        walk.program(program)?;
        Ok(walk.bytes)
    })();
    if let Err(error) = &result {
        budget.record_failure(error.clone());
    }
    result
}

/// Clone a program only after its complete pre-clone walk and allocation charge.
///
/// The ordinary derived clone is intentional: it preserves the exact legacy
/// value semantics and is never used as an implicit budget-free fallback in a
/// budgeted caller.  The allocation charge is logical and excludes allocator
/// padding/metadata; as with ordinary Rust allocation, a physical OOM is not
/// converted into a `BudgetError` by `Box::new` or the standard Vec/String
/// clone implementations.
pub(crate) fn clone_with_budget(
    program: &CompiledProgram,
    budget: &InvocationBudget,
) -> Result<CompiledProgram, BudgetError> {
    let result: Result<CompiledProgram, BudgetError> = (|| {
        let size = checked_allocation_size(program, budget)?;
        budget.charge_allocation_bytes(size)?;
        budget.ensure_ok()?;
        Ok(program.clone())
    })();
    if let Err(error) = &result {
        budget.record_failure(error.clone());
    }
    result
}

impl CompiledProgram {
    /// Return the conservative owned deep-clone size and charge its walk.
    ///
    /// The existing `ast_nodes` and `ctfe_work` axes pay for the actual
    /// read-only traversal.  `allocation_bytes` is charged once by
    /// `clone_with_budget`, after this measurement and before cloning.
    pub fn checked_clone_allocation_size(
        &self,
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        checked_allocation_size(self, budget)
    }

    /// Pre-measure and charge a deep clone using the invocation's shared budget.
    ///
    /// This is additive to other operations: in particular, it does not consume
    /// or reuse Phase B's `snapshot_bytes` reservation.  A failed walk or charge
    /// leaves the source untouched and poisons the invocation budget.
    pub fn clone_with_budget(
        &self,
        budget: &InvocationBudget,
    ) -> Result<CompiledProgram, BudgetError> {
        clone_with_budget(self, budget)
    }
}
