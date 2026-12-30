use std::collections::{HashMap, HashSet};

use crate::ast::{
    CompiledProgram, LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport,
    Type,
};

use crate::diag::Diagnostic;
use crate::input_budgets::{BudgetError, InvocationBudget, NestingGuard};
use crate::span::Span;
use std::hash::Hash;

/// Shared accounting for the whole-program module.  `None` is the legacy,
/// infallible compatibility path; budgeted entry points always supply the
/// invocation's one budget.  In particular, no helper constructs a fresh
/// budget for a nested scan.
#[derive(Clone, Copy)]
struct WpAccounting<'a> {
    budget: Option<&'a InvocationBudget>,
    span: Span,
}

impl<'a> WpAccounting<'a> {
    fn new(budget: Option<&'a InvocationBudget>, span: Span) -> Self {
        Self { budget, span }
    }

    fn resource(&self, error: BudgetError) -> Diagnostic {
        match self.budget {
            Some(budget) => budget.resource_diagnostic(self.span, &error),
            None => unreachable!("legacy whole-program accounting cannot fail: {error:?}"),
        }
    }

    /// Charge a visited SIR node and its traversal work before recursion.
    /// The guard is held for the complete child walk, including error
    /// unwinding, so nesting cannot be bypassed by a speculative collector.
    fn enter_node(&self) -> Result<Option<NestingGuard>, BudgetError> {
        match self.budget {
            Some(budget) => {
                budget.charge_ast_node()?;
                budget.charge_ctfe_work(1)?;
                budget.enter_nesting().map(Some)
            }
            None => Ok(None),
        }
    }

    fn checked_qword_size(&self, ty: &Type) -> Result<usize, BudgetError> {
        match self.budget {
            Some(budget) => ty.qword_size_with_budget(&[], budget),
            None => Ok(ty.qword_size(&[])),
        }
    }

    fn work(&self, amount: usize) -> Result<(), BudgetError> {
        match self.budget {
            Some(budget) => budget.charge_ctfe_work(amount),
            None => Ok(()),
        }
    }

    fn allocation_bytes(&self, amount: usize) -> Result<(), BudgetError> {
        match self.budget {
            Some(budget) => budget.charge_allocation_bytes(amount),
            None => Ok(()),
        }
    }

    fn allocation<T>(&self, elements: usize) -> Result<(), BudgetError> {
        match self.budget {
            Some(budget) => budget.charge_allocation(elements, std::mem::size_of::<T>()),
            None => Ok(()),
        }
    }

    /// Reserve vector growth after charging the exact additional slots.  The
    /// fallible reservation also turns an actual allocator failure into the
    /// same sticky resource error instead of a partial successful result.
    fn reserve_vec<T>(&self, values: &mut Vec<T>, additional: usize) -> Result<(), BudgetError> {
        let needed = values
            .len()
            .checked_add(additional)
            .ok_or_else(|| BudgetError::overflow("whole-program vector length overflow"))?;
        let grow = needed.saturating_sub(values.capacity());
        self.allocation::<T>(grow)?;
        match self.budget {
            Some(_) if grow > 0 => values
                .try_reserve_exact(additional)
                .map_err(|_| BudgetError::allocation_failed("cannot grow whole-program vector"))?,
            Some(_) => {}
            None => values.reserve(additional),
        }
        Ok(())
    }

    fn reserve_set<T: Eq + Hash>(
        &self,
        values: &mut HashSet<T>,
        additional: usize,
    ) -> Result<(), BudgetError> {
        let needed = values
            .len()
            .checked_add(additional)
            .ok_or_else(|| BudgetError::overflow("whole-program set length overflow"))?;
        let grow = needed.saturating_sub(values.capacity());
        self.allocation::<T>(grow)?;
        match self.budget {
            Some(_) if grow > 0 => values
                .try_reserve(additional)
                .map_err(|_| BudgetError::allocation_failed("cannot grow whole-program set"))?,
            Some(_) => {}
            None => values.reserve(additional),
        }
        Ok(())
    }

    fn reserve_map<K: Eq + Hash, V>(
        &self,
        values: &mut HashMap<K, V>,
        additional: usize,
    ) -> Result<(), BudgetError> {
        let needed = values
            .len()
            .checked_add(additional)
            .ok_or_else(|| BudgetError::overflow("whole-program map length overflow"))?;
        let grow = needed.saturating_sub(values.capacity());
        self.allocation::<(K, V)>(grow)?;
        match self.budget {
            Some(_) if grow > 0 => values
                .try_reserve(additional)
                .map_err(|_| BudgetError::allocation_failed("cannot grow whole-program map"))?,
            Some(_) => {}
            None => values.reserve(additional),
        }
        Ok(())
    }
}

fn wp_add(lhs: usize, rhs: usize) -> Result<usize, BudgetError> {
    lhs.checked_add(rhs)
        .ok_or_else(|| BudgetError::overflow("whole-program byte/work count overflow"))
}

fn wp_mul(lhs: usize, rhs: usize) -> Result<usize, BudgetError> {
    lhs.checked_mul(rhs)
        .ok_or_else(|| BudgetError::overflow("whole-program byte/work count overflow"))
}

fn wp_box<T>(ac: &mut WpAccounting<'_>, value: T) -> Result<Box<T>, BudgetError> {
    ac.allocation::<T>(1)?;
    Ok(Box::new(value))
}

fn wp_push_local_named(
    ac: &mut WpAccounting<'_>,
    values: &mut Vec<LocalSlot>,
    prefix: &str,
    index: usize,
    ty: &Type,
) -> Result<(), BudgetError> {
    ac.charge_inl_name(prefix, index)?;
    // Charge before cloning the borrowed type into the new local.  The name
    // is formatted only after its allocation has been accounted for.
    ac.charge_type_clone(ty)?;
    let local = LocalSlot {
        name: format!("{prefix}{index}"),
        ty: ty.clone(),
        qword_count: 1,
    };
    ac.push_bounded(values, local)
}

/// Allocation-free debug sink used to measure ICF fingerprint strings before
/// the legacy `format!` allocates them.  It measures the exact same Debug
/// representation without creating a temporary String.
#[derive(Default)]
struct WpDebugSink {
    len: usize,
}

impl std::fmt::Write for WpDebugSink {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.len = self.len.checked_add(text.len()).ok_or(std::fmt::Error)?;
        Ok(())
    }
}

struct WpParamTys<'a>(&'a [(String, Type, usize)]);

impl std::fmt::Debug for WpParamTys<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for (_, ty, slot) in self.0 {
            list.entry(&(ty, slot));
        }
        list.finish()
    }
}

fn wp_fingerprint_len(func: &SirFunc) -> Result<usize, BudgetError> {
    use std::fmt::Write as _;
    let mut sink = WpDebugSink::default();
    write!(
        &mut sink,
        "{:?}->{:?}:{:?}",
        WpParamTys(&func.params),
        func.ret_ty,
        func.body
    )
    .map_err(|_| BudgetError::overflow("ICF fingerprint length overflow"))?;
    Ok(sink.len)
}

fn wp_tail_note_len(name: &str, count: usize) -> Result<usize, BudgetError> {
    use std::fmt::Write as _;
    let mut sink = WpDebugSink::default();
    write!(
        &mut sink,
        "Tail-Call Optimization: converted {count} tail-recursive call(s) in `{name}` to O(1)-stack loop jumps"
    )
    .map_err(|_| BudgetError::overflow("tail-call report length overflow"))?;
    Ok(sink.len)
}

fn wp_icf_note_len(count: usize) -> Result<usize, BudgetError> {
    use std::fmt::Write as _;
    let mut sink = WpDebugSink::default();
    write!(
        &mut sink,
        "Identical Code Folding (ICF): deduplicated {count} structurally identical function(s)"
    )
    .map_err(|_| BudgetError::overflow("ICF report length overflow"))?;
    Ok(sink.len)
}

/// Read-only whole-program analysis.  It charges the preflight itself and
/// records conservative upper bounds for the legacy recursive helpers.  The
/// legacy phase bodies remain available for compatibility callers; the
/// budgeted wrapper reserves their complete work/output envelope before it
/// enters any of them.
#[derive(Default)]
struct WpAnalysis {
    nodes: usize,
    functions: usize,
    call_sites: usize,
    max_function_bytes: usize,
    max_params: usize,
    max_name_bytes: usize,
    function_name_bytes: usize,
    quadratic_nodes: usize,
    callgraph_nodes: usize,
    callgraph_bytes: usize,
    sret_nodes: usize,
    sret_bytes: usize,
    normalization_bytes: usize,
    fingerprint_bytes: usize,
    param_vec_bytes: usize,
    report_note_bytes: usize,
    snapshot_bytes: usize,
}

/// Phase partitions of the R24.1 conservative envelope.  The partition does
/// not introduce a new allowance: the four work/allocation pairs preserve the
/// R24.1 checked upper bound.  Keeping the partition explicit lets the
/// transaction charge a phase before that phase mutates its candidate, while
/// shared scans and registries remain covered by the common reservation.
struct WpPhaseCharges {
    common_work: usize,
    tail_work: usize,
    icf_work: usize,
    sret_work: usize,
    common_allocation: usize,
    tail_allocation: usize,
    icf_allocation: usize,
    sret_allocation: usize,
}

impl WpAccounting<'_> {
    fn charge_nodes(&self, amount: usize) -> Result<(), BudgetError> {
        match self.budget {
            Some(budget) => budget.charge_ast_nodes(amount),
            None => Ok(()),
        }
    }

    fn analyze_type(&self, ty: &Type, analysis: &mut WpAnalysis) -> Result<usize, BudgetError> {
        let _guard = self.enter_node()?;
        analysis.nodes = wp_add(analysis.nodes, 1)?;
        let mut bytes = std::mem::size_of::<Type>();
        match ty {
            Type::DeviceCap(name)
            | Type::IrqCap(name)
            | Type::Sret(name)
            | Type::Struct(name)
            | Type::Enum(name) => bytes = wp_add(bytes, name.len())?,
            Type::Chan(inner, _)
            | Type::Future(inner, _)
            | Type::Ref(inner)
            | Type::Array(inner, _)
            | Type::AbiWord { view: inner, .. } => {
                bytes = wp_add(bytes, self.analyze_type(inner, analysis)?)?;
            }
            Type::Slice { elem, .. } => {
                bytes = wp_add(bytes, self.analyze_type(elem, analysis)?)?;
            }
            _ => {}
        }
        Ok(bytes)
    }

    fn analyze_expr(
        &self,
        expr: &SirExpr,
        analysis: &mut WpAnalysis,
    ) -> Result<usize, BudgetError> {
        let _guard = self.enter_node()?;
        analysis.nodes = wp_add(analysis.nodes, 1)?;
        let mut bytes = std::mem::size_of::<SirExpr>();
        match expr {
            SirExpr::Call { func_name, args } => {
                analysis.call_sites = wp_add(analysis.call_sites, 1)?;
                bytes = wp_add(bytes, func_name.len())?;
                bytes = wp_add(bytes, wp_mul(args.len(), std::mem::size_of::<SirExpr>())?)?;
            }
            SirExpr::StdCall { args, .. }
            | SirExpr::ArrayLit { elems: args, .. }
            | SirExpr::StructLit { fields: args, .. } => {
                bytes = wp_add(bytes, wp_mul(args.len(), std::mem::size_of::<SirExpr>())?)?;
            }
            _ => {}
        }
        for child in crate::sir_verify::expr_children(expr) {
            bytes = wp_add(bytes, self.analyze_expr(child, analysis)?)?;
        }
        Ok(bytes)
    }

    fn analyze_stmts(
        &self,
        stmts: &[SirStmt],
        analysis: &mut WpAnalysis,
    ) -> Result<usize, BudgetError> {
        // This list's vector slots are part of a deep clone and are also a
        // conservative reservation for the legacy rebuilding passes.
        let mut bytes = wp_mul(stmts.len(), std::mem::size_of::<SirStmt>())?;
        for stmt in stmts {
            let _guard = self.enter_node()?;
            analysis.nodes = wp_add(analysis.nodes, 1)?;
            bytes = wp_add(bytes, std::mem::size_of::<SirStmt>())?;
            match stmt {
                SirStmt::Let { init, .. }
                | SirStmt::Assign { val: init, .. }
                | SirStmt::Expr(init)
                | SirStmt::FieldAssign { val: init, .. }
                | SirStmt::Return(Some(init))
                | SirStmt::Prefetch { idx: init, .. } => {
                    bytes = wp_add(bytes, self.analyze_expr(init, analysis)?)?;
                }
                SirStmt::IndexAssign { idx, val, .. } => {
                    bytes = wp_add(bytes, self.analyze_expr(idx, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_expr(val, analysis)?)?;
                }
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    bytes = wp_add(bytes, self.analyze_expr(cond, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_stmts(then_body, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_stmts(else_body, analysis)?)?;
                }
                SirStmt::While { cond, body } => {
                    bytes = wp_add(bytes, self.analyze_expr(cond, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_stmts(body, analysis)?)?;
                }
                SirStmt::ForRange {
                    start, end, body, ..
                } => {
                    bytes = wp_add(bytes, self.analyze_expr(start, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_expr(end, analysis)?)?;
                    bytes = wp_add(bytes, self.analyze_stmts(body, analysis)?)?;
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    bytes = wp_add(bytes, self.analyze_expr(scrut, analysis)?)?;
                    bytes = wp_add(
                        bytes,
                        wp_mul(cases.len(), std::mem::size_of::<(Vec<i64>, Vec<SirStmt>)>())?,
                    )?;
                    for (values, body) in cases {
                        bytes = wp_add(bytes, wp_mul(values.len(), std::mem::size_of::<i64>())?)?;
                        bytes = wp_add(bytes, self.analyze_stmts(body, analysis)?)?;
                    }
                    bytes = wp_add(bytes, self.analyze_stmts(default_body, analysis)?)?;
                }
                SirStmt::TailCallSelf { args } => {
                    bytes = wp_add(bytes, wp_mul(args.len(), std::mem::size_of::<SirExpr>())?)?;
                    for arg in args {
                        bytes = wp_add(bytes, self.analyze_expr(arg, analysis)?)?;
                    }
                }
                SirStmt::CfgGraph { blocks, .. } => {
                    bytes = wp_add(
                        bytes,
                        wp_mul(blocks.len(), std::mem::size_of::<SirCfgBlock>())?,
                    )?;
                    for block in blocks {
                        let _block_guard = self.enter_node()?;
                        analysis.nodes = wp_add(analysis.nodes, 1)?;
                        bytes = wp_add(bytes, std::mem::size_of::<SirCfgBlock>())?;
                        bytes = wp_add(bytes, self.analyze_stmts(&block.stmts, analysis)?)?;
                        let _term_guard = self.enter_node()?;
                        analysis.nodes = wp_add(analysis.nodes, 1)?;
                        bytes = wp_add(bytes, std::mem::size_of::<SirCfgTerm>())?;
                        match &block.term {
                            SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                                bytes = wp_add(bytes, self.analyze_expr(cond, analysis)?)?;
                            }
                            _ => {}
                        }
                    }
                }
                SirStmt::SimdVecLoop { .. }
                | SirStmt::Return(None)
                | SirStmt::Break
                | SirStmt::Continue => {}
            }
        }
        Ok(bytes)
    }

    fn analyze_function(
        &self,
        func: &SirFunc,
        analysis: &mut WpAnalysis,
    ) -> Result<usize, BudgetError> {
        let _guard = self.enter_node()?;
        analysis.nodes = wp_add(analysis.nodes, 1)?;
        analysis.functions = wp_add(analysis.functions, 1)?;
        analysis.function_name_bytes = wp_add(analysis.function_name_bytes, func.name.len())?;
        analysis.max_name_bytes = analysis.max_name_bytes.max(func.name.len());
        analysis.max_params = analysis.max_params.max(func.params.len());

        let mut bytes = std::mem::size_of::<SirFunc>();
        bytes = wp_add(bytes, func.name.len())?;
        bytes = wp_add(
            bytes,
            wp_mul(
                func.params.len(),
                std::mem::size_of::<(String, Type, usize)>(),
            )?,
        )?;
        bytes = wp_add(
            bytes,
            wp_mul(func.locals.len(), std::mem::size_of::<LocalSlot>())?,
        )?;
        bytes = wp_add(bytes, self.analyze_type(&func.ret_ty, analysis)?)?;
        for (name, ty, _) in &func.params {
            bytes = wp_add(bytes, name.len())?;
            bytes = wp_add(bytes, self.analyze_type(ty, analysis)?)?;
        }
        for local in &func.locals {
            bytes = wp_add(bytes, local.name.len())?;
            bytes = wp_add(bytes, self.analyze_type(&local.ty, analysis)?)?;
        }

        let body_nodes_start = analysis.nodes;
        bytes = wp_add(bytes, self.analyze_stmts(&func.body, analysis)?)?;
        let function_nodes = analysis.nodes - body_nodes_start;
        analysis.max_function_bytes = analysis.max_function_bytes.max(bytes);
        analysis.quadratic_nodes = wp_add(
            analysis.quadratic_nodes,
            wp_mul(function_nodes, function_nodes)?,
        )?;

        // These are necessary conditions, not replacements for the legacy
        // cost/normalization guards.  They let the reservation exclude many
        // functions which cannot possibly enter the corresponding registry.
        if func.body.len() <= 6 {
            analysis.callgraph_nodes = analysis.callgraph_nodes.max(function_nodes);
            analysis.callgraph_bytes = analysis.callgraph_bytes.max(bytes);
        }
        let sret_candidate = func.body.len() <= 28
            && func
                .params
                .last()
                .is_some_and(|(name, _, _)| name == "__sret");
        if sret_candidate {
            analysis.sret_nodes = analysis.sret_nodes.max(function_nodes);
            analysis.sret_bytes = analysis.sret_bytes.max(bytes);
            // Normalization can rescan and clone a suffix once per statement;
            // retain an explicit quadratic allocation upper bound as well as
            // the work bound below.
            analysis.normalization_bytes =
                wp_add(analysis.normalization_bytes, wp_mul(bytes, function_nodes)?)?;
        }

        analysis.report_note_bytes = wp_add(
            analysis.report_note_bytes,
            wp_tail_note_len(&func.name, function_nodes)?,
        )?;
        analysis.fingerprint_bytes = wp_add(analysis.fingerprint_bytes, wp_fingerprint_len(func)?)?;
        analysis.param_vec_bytes = wp_add(
            analysis.param_vec_bytes,
            wp_mul(func.params.len(), std::mem::size_of::<(&Type, &usize)>())?,
        )?;
        Ok(bytes)
    }

    fn analyze_report(
        &self,
        report: &SuperoptReport,
        analysis: &mut WpAnalysis,
    ) -> Result<usize, BudgetError> {
        let mut bytes = wp_mul(report.notes.len(), std::mem::size_of::<String>())?;
        for note in &report.notes {
            self.work(1)?;
            bytes = wp_add(bytes, note.len())?;
        }
        analysis.nodes = wp_add(analysis.nodes, report.notes.len())?;
        Ok(bytes)
    }

    fn analyze_program(
        &self,
        prog: &CompiledProgram,
        report: &SuperoptReport,
    ) -> Result<WpAnalysis, BudgetError> {
        let mut analysis = WpAnalysis::default();
        let mut bytes = wp_mul(prog.funcs.len(), std::mem::size_of::<SirFunc>())?;
        for func in &prog.funcs {
            bytes = wp_add(bytes, self.analyze_function(func, &mut analysis)?)?;
        }
        bytes = wp_add(
            bytes,
            wp_mul(prog.strings.len(), std::mem::size_of::<String>())?,
        )?;
        for text in &prog.strings {
            bytes = wp_add(bytes, text.len())?;
        }
        bytes = wp_add(
            bytes,
            wp_mul(
                prog.structs.len(),
                std::mem::size_of::<crate::ast::StructDef>(),
            )?,
        )?;
        for structure in &prog.structs {
            bytes = wp_add(bytes, structure.name.len())?;
            bytes = wp_add(
                bytes,
                wp_mul(
                    structure.fields.len(),
                    std::mem::size_of::<(String, Type)>(),
                )?,
            )?;
            for (name, ty) in &structure.fields {
                bytes = wp_add(bytes, name.len())?;
                bytes = wp_add(bytes, self.analyze_type(ty, &mut analysis)?)?;
            }
        }
        bytes = wp_add(
            bytes,
            wp_mul(prog.enums.len(), std::mem::size_of::<crate::ast::EnumDef>())?,
        )?;
        for enumeration in &prog.enums {
            bytes = wp_add(bytes, enumeration.name.len())?;
            bytes = wp_add(
                bytes,
                wp_mul(
                    enumeration.variants.len(),
                    std::mem::size_of::<(String, i64)>(),
                )?,
            )?;
            for (name, _) in &enumeration.variants {
                bytes = wp_add(bytes, name.len())?;
            }
        }
        // `prog.clone()` owns both its embedded report and the separately
        // supplied report is cloned by the transaction as well.
        bytes = wp_add(bytes, self.analyze_report(&prog.report, &mut analysis)?)?;
        bytes = wp_add(bytes, self.analyze_report(report, &mut analysis)?)?;
        analysis.report_note_bytes = wp_add(
            analysis.report_note_bytes,
            wp_icf_note_len(analysis.functions)?,
        )?;
        analysis.snapshot_bytes = bytes;
        Ok(analysis)
    }

    /// Compute the checked phase partitions without charging or allocating.
    /// The work partition is two full traversals for the common/tail-self
    /// checks, two for tail rewriting, four for ICF self-call/fingerprint/
    /// rewrite scans, and the existing SRET amplification bound.  Quadratic
    /// work stays in the common reservation because it covers repeated cost
    /// and normalization scans in more than one phase.
    fn phase_charges(&self, analysis: &WpAnalysis) -> Result<WpPhaseCharges, BudgetError> {
        let tail_work = wp_mul(analysis.nodes, 2)?;
        let icf_work = wp_mul(analysis.nodes, 4)?;
        let common_work = wp_add(wp_mul(analysis.nodes, 2)?, analysis.quadratic_nodes)?;

        // A SRET body has at most 28 statements.  The first round can expose
        // at most that many new call sites per expansion in round two.
        let sret_expansions = if analysis.sret_nodes == 0 {
            0
        } else {
            wp_mul(analysis.call_sites, 29)?
        };
        let sret_work = if sret_expansions == 0 {
            0
        } else {
            wp_mul(
                wp_mul(sret_expansions, analysis.sret_nodes)?,
                wp_add(analysis.max_params, 1)?,
            )?
        };

        let callgraph_alloc = if analysis.callgraph_nodes == 0 {
            0
        } else {
            let per_expansion = wp_add(
                wp_add(
                    wp_mul(analysis.max_function_bytes, 8)?,
                    analysis.callgraph_bytes,
                )?,
                wp_mul(analysis.callgraph_nodes, analysis.max_function_bytes)?,
            )?;
            wp_mul(analysis.call_sites, per_expansion)?
        };
        let sret_alloc = if sret_expansions == 0 {
            0
        } else {
            let per_expansion = wp_add(
                wp_add(analysis.max_function_bytes, analysis.sret_bytes)?,
                wp_mul(analysis.max_params, analysis.max_function_bytes)?,
            )?;
            wp_mul(sret_expansions, per_expansion)?
        };
        // The common reservation covers registries shared by the legacy
        // phases, including geometric map growth and old/new SRET registry
        // values.  ICF and SRET add only their phase-owned amplification and
        // normalization envelopes below.
        let registries = wp_add(
            wp_mul(analysis.callgraph_bytes, wp_mul(analysis.functions, 4)?)?,
            wp_mul(analysis.sret_bytes, wp_mul(analysis.functions, 3)?)?,
        )?;
        let icf_maps = wp_mul(
            analysis.functions,
            wp_mul(4, std::mem::size_of::<(String, String)>())?,
        )?;
        let icf_names = wp_mul(analysis.function_name_bytes, 3)?;
        let callee_scans = wp_mul(
            analysis.call_sites,
            wp_mul(
                6,
                wp_add(analysis.max_name_bytes, std::mem::size_of::<String>())?,
            )?,
        )?;
        let param_slots = wp_mul(
            wp_mul(analysis.functions, 2)?,
            wp_add(
                std::mem::size_of::<(String, Vec<usize>)>(),
                wp_add(
                    wp_mul(analysis.max_params, std::mem::size_of::<usize>())?,
                    analysis.max_name_bytes,
                )?,
            )?,
        )?;
        let fingerprints = wp_add(analysis.fingerprint_bytes, analysis.param_vec_bytes)?;
        let names = wp_add(
            wp_mul(analysis.call_sites, analysis.max_name_bytes)?,
            // Fixed phase temporaries and registry keys can each own a
            // function name even when no call is ultimately inlined.
            wp_mul(analysis.function_name_bytes, 8)?,
        )?;

        let common_allocation = [
            callgraph_alloc,
            registries,
            callee_scans,
            param_slots,
            names,
            analysis.report_note_bytes,
        ]
        .into_iter()
        .try_fold(0usize, wp_add)?;
        // Tail rewriting rebuilds each statement/vector list.  One complete
        // deep-program reservation bounds those slots; expressions are moved,
        // not cloned, and amplified SRET values are charged separately.
        let tail_allocation = analysis.snapshot_bytes;
        let icf_allocation = [icf_maps, icf_names, fingerprints]
            .into_iter()
            .try_fold(0usize, wp_add)?;
        let sret_allocation = [sret_alloc, analysis.normalization_bytes]
            .into_iter()
            .try_fold(0usize, wp_add)?;

        Ok(WpPhaseCharges {
            common_work,
            tail_work,
            icf_work,
            sret_work,
            common_allocation,
            tail_allocation,
            icf_allocation,
            sret_allocation,
        })
    }

    fn charge_common_whole_program(&self, charges: &WpPhaseCharges) -> Result<(), BudgetError> {
        self.charge_nodes(charges.common_work)?;
        self.work(charges.common_work)?;
        self.allocation_bytes(charges.common_allocation)
    }

    fn charge_tail_call(&self, charges: &WpPhaseCharges) -> Result<(), BudgetError> {
        self.charge_nodes(charges.tail_work)?;
        self.work(charges.tail_work)?;
        self.allocation_bytes(charges.tail_allocation)
    }

    fn charge_icf(&self, charges: &WpPhaseCharges) -> Result<(), BudgetError> {
        self.charge_nodes(charges.icf_work)?;
        self.work(charges.icf_work)?;
        self.allocation_bytes(charges.icf_allocation)
    }

    fn charge_sret(&self, charges: &WpPhaseCharges) -> Result<(), BudgetError> {
        self.charge_nodes(charges.sret_work)?;
        self.work(charges.sret_work)?;
        self.allocation_bytes(charges.sret_allocation)
    }
}

/// Measured size of one current SIR term or replay window.  `bytes` is the
/// owned deep size (including vector slots and strings), while the maxima are
/// retained for substitution's repeated deep clones.  Work always uses node
/// and text counts; deep bytes are used only for allocation accounting.
#[derive(Clone, Copy, Default)]
struct WpBoundInput {
    nodes: usize,
    bytes: usize,
    depth: usize,
    max_expr_bytes: usize,
    max_expr_nodes: usize,
    text_bytes: usize,
}

impl WpBoundInput {
    fn add(self, other: Self) -> Result<Self, BudgetError> {
        Ok(Self {
            nodes: wp_add(self.nodes, other.nodes)?,
            bytes: wp_add(self.bytes, other.bytes)?,
            depth: self.depth.max(other.depth),
            max_expr_bytes: self.max_expr_bytes.max(other.max_expr_bytes),
            max_expr_nodes: self.max_expr_nodes.max(other.max_expr_nodes),
            text_bytes: wp_add(self.text_bytes, other.text_bytes)?,
        })
    }
}

impl WpAccounting<'_> {
    fn ensure_ok(&self) -> Result<(), BudgetError> {
        match self.budget {
            Some(budget) => budget.ensure_ok(),
            None => Ok(()),
        }
    }

    /// Allocation-free measurement walks.  Each visited node takes a real
    /// nesting guard and pays the same node/work charge as other traversals.
    fn bound_type(&self, ty: &Type, depth: usize) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let _guard = self.enter_node()?;
        let mut out = WpBoundInput {
            nodes: 1,
            bytes: std::mem::size_of::<Type>(),
            depth,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: 0,
        };
        match ty {
            Type::DeviceCap(name)
            | Type::IrqCap(name)
            | Type::Sret(name)
            | Type::Struct(name)
            | Type::Enum(name) => {
                out.bytes = wp_add(out.bytes, name.len())?;
                out.text_bytes = wp_add(out.text_bytes, name.len())?;
            }
            Type::Chan(inner, _)
            | Type::Future(inner, _)
            | Type::Ref(inner)
            | Type::Array(inner, _)
            | Type::AbiWord { view: inner, .. } => {
                out = out.add(self.bound_type(inner, depth + 1)?)?;
            }
            Type::Slice { elem, .. } => {
                out = out.add(self.bound_type(elem, depth + 1)?)?;
            }
            _ => {}
        }
        Ok(out)
    }

    fn bound_expr(&self, expr: &SirExpr, depth: usize) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let _guard = self.enter_node()?;
        let mut own_bytes = std::mem::size_of::<SirExpr>();
        match expr {
            SirExpr::Call { func_name, args } => {
                own_bytes = wp_add(own_bytes, func_name.len())?;
                own_bytes = wp_add(
                    own_bytes,
                    wp_mul(args.len(), std::mem::size_of::<SirExpr>())?,
                )?;
            }
            SirExpr::StdCall { args, .. }
            | SirExpr::ArrayLit { elems: args, .. }
            | SirExpr::StructLit { fields: args, .. } => {
                own_bytes = wp_add(
                    own_bytes,
                    wp_mul(args.len(), std::mem::size_of::<SirExpr>())?,
                )?;
            }
            _ => {}
        }
        let mut out = WpBoundInput {
            nodes: 1,
            bytes: own_bytes,
            depth,
            max_expr_bytes: own_bytes,
            max_expr_nodes: 1,
            text_bytes: 0,
        };
        if let SirExpr::Call { func_name, .. } = expr {
            out.text_bytes = wp_add(out.text_bytes, func_name.len())?;
        }
        for child in crate::sir_verify::expr_children(expr) {
            out = out.add(self.bound_expr(child, depth + 1)?)?;
        }
        // Include the complete root as a conservative clone unit.  This is
        // deliberately not a claim that the root is the largest child.
        out.max_expr_bytes = out.max_expr_bytes.max(out.bytes);
        out.max_expr_nodes = out.max_expr_nodes.max(out.nodes);
        Ok(out)
    }

    fn bound_stmt(&self, stmt: &SirStmt, depth: usize) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let _guard = self.enter_node()?;
        let mut out = WpBoundInput {
            nodes: 1,
            bytes: std::mem::size_of::<SirStmt>(),
            depth,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: 0,
        };
        match stmt {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init)
            | SirStmt::FieldAssign { val: init, .. }
            | SirStmt::Return(Some(init))
            | SirStmt::Prefetch { idx: init, .. } => {
                out = out.add(self.bound_expr(init, depth + 1)?)?;
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                out = out.add(self.bound_expr(idx, depth + 1)?)?;
                out = out.add(self.bound_expr(val, depth + 1)?)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out = out.add(self.bound_expr(cond, depth + 1)?)?;
                out = out.add(self.bound_stmts(then_body, depth + 1)?)?;
                out = out.add(self.bound_stmts(else_body, depth + 1)?)?;
            }
            SirStmt::While { cond, body } => {
                out = out.add(self.bound_expr(cond, depth + 1)?)?;
                out = out.add(self.bound_stmts(body, depth + 1)?)?;
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                out = out.add(self.bound_expr(start, depth + 1)?)?;
                out = out.add(self.bound_expr(end, depth + 1)?)?;
                out = out.add(self.bound_stmts(body, depth + 1)?)?;
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                out = out.add(self.bound_expr(scrut, depth + 1)?)?;
                out.bytes = wp_add(
                    out.bytes,
                    wp_mul(cases.len(), std::mem::size_of::<(Vec<i64>, Vec<SirStmt>)>())?,
                )?;
                for (values, body) in cases {
                    out.bytes =
                        wp_add(out.bytes, wp_mul(values.len(), std::mem::size_of::<i64>())?)?;
                    out = out.add(self.bound_stmts(body, depth + 1)?)?;
                }
                out = out.add(self.bound_stmts(default_body, depth + 1)?)?;
            }
            SirStmt::TailCallSelf { args } => {
                out.bytes = wp_add(
                    out.bytes,
                    wp_mul(args.len(), std::mem::size_of::<SirExpr>())?,
                )?;
                for arg in args {
                    out = out.add(self.bound_expr(arg, depth + 1)?)?;
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                out.bytes = wp_add(
                    out.bytes,
                    wp_mul(blocks.len(), std::mem::size_of::<SirCfgBlock>())?,
                )?;
                for block in blocks {
                    let _block_guard = self.enter_node()?;
                    out.nodes = wp_add(out.nodes, 1)?;
                    out.bytes = wp_add(out.bytes, std::mem::size_of::<SirCfgBlock>())?;
                    out = out.add(self.bound_stmts(&block.stmts, depth + 1)?)?;
                    let _term_guard = self.enter_node()?;
                    out.nodes = wp_add(out.nodes, 1)?;
                    out.bytes = wp_add(out.bytes, std::mem::size_of::<SirCfgTerm>())?;
                    if let SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) =
                        &block.term
                    {
                        out = out.add(self.bound_expr(cond, depth + 1)?)?;
                    }
                }
            }
            SirStmt::SimdVecLoop { .. }
            | SirStmt::Return(None)
            | SirStmt::Break
            | SirStmt::Continue => {}
        }
        Ok(out)
    }

    fn bound_stmts(&self, stmts: &[SirStmt], depth: usize) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let mut out = WpBoundInput {
            nodes: 0,
            bytes: wp_mul(stmts.len(), std::mem::size_of::<SirStmt>())?,
            depth,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: 0,
        };
        for stmt in stmts {
            out = out.add(self.bound_stmt(stmt, depth + 1)?)?;
        }
        Ok(out)
    }

    fn bound_func(&self, func: &SirFunc, depth: usize) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let _guard = self.enter_node()?;
        let mut out = WpBoundInput {
            nodes: 1,
            bytes: wp_add(std::mem::size_of::<SirFunc>(), func.name.len())?,
            depth,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: func.name.len(),
        };
        out.bytes = wp_add(
            out.bytes,
            wp_mul(
                func.params.len(),
                std::mem::size_of::<(String, Type, usize)>(),
            )?,
        )?;
        out.bytes = wp_add(
            out.bytes,
            wp_mul(func.locals.len(), std::mem::size_of::<LocalSlot>())?,
        )?;
        out = out.add(self.bound_type(&func.ret_ty, depth + 1)?)?;
        for (name, ty, _) in &func.params {
            out.bytes = wp_add(out.bytes, name.len())?;
            out.text_bytes = wp_add(out.text_bytes, name.len())?;
            out = out.add(self.bound_type(ty, depth + 1)?)?;
        }
        for local in &func.locals {
            out.bytes = wp_add(out.bytes, local.name.len())?;
            out.text_bytes = wp_add(out.text_bytes, local.name.len())?;
            out = out.add(self.bound_type(&local.ty, depth + 1)?)?;
        }
        out = out.add(self.bound_stmts(&func.body, depth + 1)?)?;
        Ok(out)
    }

    fn bound_roots(
        &self,
        roots: &[(WpRoot, SirExpr)],
        depth: usize,
    ) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let mut out = WpBoundInput {
            nodes: 0,
            bytes: wp_mul(roots.len(), std::mem::size_of::<(WpRoot, SirExpr)>())?,
            depth,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: 0,
        };
        for (_, root) in roots {
            out = out.add(self.bound_expr(root, depth + 1)?)?;
        }
        Ok(out)
    }

    fn bound_template(
        &self,
        template: &WpTemplate,
        depth: usize,
    ) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        let WpTemplate::IfCond {
            then_body,
            else_body,
        } = template
        else {
            return Ok(WpBoundInput {
                depth,
                ..WpBoundInput::default()
            });
        };
        self.bound_stmts(then_body, depth + 1)?
            .add(self.bound_stmts(else_body, depth + 1)?)
    }

    fn bound_path(&self, path: &[WpStep]) -> Result<WpBoundInput, BudgetError> {
        if self.budget.is_none() {
            return Ok(WpBoundInput::default());
        }
        self.work(path.len())?;
        Ok(WpBoundInput {
            nodes: path.len(),
            bytes: wp_mul(path.len(), std::mem::size_of::<WpStep>())?,
            depth: wp_add(path.len(), 1)?,
            max_expr_bytes: 0,
            max_expr_nodes: 0,
            text_bytes: 0,
        })
    }

    /// Check the measured recursive depth before entering a frozen legacy
    /// helper.  Measurement guards have unwound, so include active callers.
    fn check_bound_depth(&self, depth: usize) -> Result<(), BudgetError> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        let needed = wp_add(budget.snapshot().5, depth)?;
        if needed > budget.limits().nesting_depth {
            let error = BudgetError::new(
                crate::input_budgets::BudgetErrorKind::NestingDepth,
                format!(
                    "whole-program measured depth {needed} exceeds the {} limit",
                    budget.limits().nesting_depth
                ),
            );
            budget.record_failure(error.clone());
            return Err(error);
        }
        Ok(())
    }

    fn charge_bound(
        &self,
        input: WpBoundInput,
        work_passes: usize,
        allocation_passes: usize,
    ) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        self.check_bound_depth(input.depth)?;
        let visits = wp_mul(input.nodes, work_passes)?;
        let work = wp_add(visits, wp_mul(input.text_bytes, work_passes)?)?;
        self.charge_nodes(visits)?;
        self.work(work)?;
        self.allocation_bytes(wp_mul(input.bytes, allocation_passes)?)
    }

    fn charge_expr_clone(&self, expr: &SirExpr) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_expr(expr, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_stmts_clone(&self, stmts: &[SirStmt]) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_stmts(stmts, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_stmt_clone(&self, stmt: &SirStmt) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_stmt(stmt, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_func_clone(&self, func: &SirFunc) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_func(func, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_type_clone(&self, ty: &Type) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_type(ty, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_expr_scan(&self, expr: &SirExpr) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_expr(expr, 1)?;
        self.charge_bound(input, 1, 0)
    }

    fn charge_stmts_scan(&self, stmts: &[SirStmt]) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_stmts(stmts, 1)?;
        self.charge_bound(input, 1, 0)
    }

    fn charge_type_scan(&self, ty: &Type) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_type(ty, 1)?;
        self.charge_bound(input, 1, 0)
    }

    fn charge_roots_clone(&self, roots: &[(WpRoot, SirExpr)]) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_roots(roots, 1)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_path_clone(&self, path: &[WpStep]) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let input = self.bound_path(path)?;
        self.charge_bound(input, 1, 1)
    }

    fn charge_string_clone(&self, value: &str) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        self.work(1)?;
        self.charge_bound(
            WpBoundInput {
                nodes: 1,
                bytes: value.len(),
                depth: 1,
                max_expr_bytes: 0,
                max_expr_nodes: 0,
                text_bytes: value.len(),
            },
            1,
            1,
        )
    }

    /// Bound `subst_slots_expr`: every body node can clone a mapped argument.
    fn charge_subst_slots(
        &self,
        expr: &SirExpr,
        map: &HashMap<usize, SirExpr>,
    ) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let body = self.bound_expr(expr, 1)?;
        let mut mapped = WpBoundInput::default();
        self.work(map.len())?;
        for value in map.values() {
            mapped = mapped.add(self.bound_expr(value, 1)?)?;
        }
        mapped.nodes = wp_add(mapped.nodes, map.len())?;
        mapped.bytes = wp_add(
            mapped.bytes,
            wp_mul(map.len(), std::mem::size_of::<(usize, SirExpr)>())?,
        )?;
        let traversal = wp_mul(body.nodes, wp_add(mapped.nodes, 1)?)?;
        let cloned_work = wp_mul(body.nodes, mapped.max_expr_nodes)?;
        let visits = wp_add(traversal, cloned_work)?;
        self.charge_nodes(visits)?;
        self.work(visits)?;
        let bytes = wp_add(body.bytes, wp_mul(body.nodes, mapped.max_expr_bytes)?)?;
        self.allocation_bytes(bytes)?;
        self.check_bound_depth(wp_add(body.depth, mapped.depth)?)?;
        Ok(())
    }

    /// Bound one `wp_apply_substitution` call, including its path walk and
    /// deep clones at each level.
    fn charge_substitution(
        &self,
        root: &SirExpr,
        path: &[WpStep],
        sub: &SirExpr,
    ) -> Result<Option<SirExpr>, BudgetError> {
        if self.budget.is_none() {
            return Ok(wp_apply_substitution(root, path, sub));
        }
        let root_in = self.bound_expr(root, 1)?;
        let sub_in = self.bound_expr(sub, 1)?;
        let path_in = self.bound_path(path)?;
        let units = wp_add(path.len(), 1)?;
        let nodes = wp_mul(
            units,
            wp_add(
                wp_add(root_in.nodes, sub_in.nodes)?,
                wp_add(path_in.nodes, 1)?,
            )?,
        )?;
        self.charge_nodes(nodes)?;
        let work = wp_mul(
            units,
            wp_add(
                wp_add(wp_add(root_in.nodes, sub_in.nodes)?, path_in.nodes)?,
                wp_add(root_in.text_bytes, wp_add(sub_in.text_bytes, 1)?)?,
            )?,
        )?;
        self.work(work)?;
        self.allocation_bytes(wp_mul(units, wp_add(root_in.bytes, sub_in.bytes)?)?)?;
        self.check_bound_depth(wp_add(root_in.depth, sub_in.depth)?)?;
        Ok(wp_apply_substitution(root, path, sub))
    }

    /// Bound the root/template clones and statement slot made by `wp_rebuild`.
    fn charge_rebuild(
        &self,
        template: &WpTemplate,
        roots: &[(WpRoot, SirExpr)],
    ) -> Result<Option<SirStmt>, BudgetError> {
        if self.budget.is_none() {
            return Ok(wp_rebuild(template, roots));
        }
        let mut input = self.bound_roots(roots, 1)?;
        input = input.add(self.bound_template(template, 1)?)?;
        let nodes = wp_add(input.nodes, 1)?;
        self.charge_nodes(nodes)?;
        let work = wp_add(
            wp_add(input.nodes, input.text_bytes)?,
            wp_add(roots.len(), 1)?,
        )?;
        self.work(work)?;
        self.allocation_bytes(wp_add(input.bytes, std::mem::size_of::<SirStmt>())?)?;
        self.check_bound_depth(wp_add(input.depth, 1)?)?;
        Ok(wp_rebuild(template, roots))
    }

    fn push_bounded<T>(&self, values: &mut Vec<T>, value: T) -> Result<(), BudgetError> {
        self.reserve_vec(values, 1)?;
        values.push(value);
        Ok(())
    }

    fn extend_bounded<T>(
        &self,
        values: &mut Vec<T>,
        new_values: Vec<T>,
    ) -> Result<(), BudgetError> {
        self.reserve_vec(values, new_values.len())?;
        values.extend(new_values);
        Ok(())
    }

    fn insert_bounded<K: Eq + Hash, V>(
        &self,
        values: &mut HashMap<K, V>,
        key: K,
        value: V,
    ) -> Result<(), BudgetError> {
        if !values.contains_key(&key) {
            self.reserve_map(values, 1)?;
        }
        values.insert(key, value);
        Ok(())
    }

    fn charge_inl_name(&self, prefix: &str, index: usize) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        use std::fmt::Write as _;
        let mut sink = WpDebugSink::default();
        write!(&mut sink, "{prefix}{index}")
            .map_err(|_| BudgetError::overflow("inlining name length overflow"))?;
        self.work(1)?;
        self.allocation_bytes(sink.len)
    }
}

impl WpAccounting<'_> {
    /// Mirror the occurrence walk used by the frozen S15 checker while
    /// charging the measurement itself.
    fn inline_occurrences(
        &self,
        expr: &SirExpr,
        name: &str,
        path: usize,
    ) -> Result<(usize, usize), BudgetError> {
        if self.budget.is_none() {
            return Ok((0, 0));
        }
        let _guard = self.enter_node()?;
        let mut count = 0usize;
        let mut max_path = 0usize;
        if let SirExpr::Call { func_name, .. } = expr {
            if func_name == name {
                count = 1;
                max_path = path;
            }
        }
        for child in crate::sir_verify::expr_children(expr) {
            let (child_count, child_path) = self.inline_occurrences(child, name, path + 1)?;
            count = wp_add(count, child_count)?;
            max_path = max_path.max(child_path);
        }
        Ok((count, max_path))
    }

    fn inline_stmt_occurrences(
        &self,
        stmt: &SirStmt,
        name: &str,
        count: &mut usize,
        max_path: &mut usize,
    ) -> Result<(), BudgetError> {
        let mut visit = |expr: &SirExpr| -> Result<(), BudgetError> {
            let (found, path) = self.inline_occurrences(expr, name, 0)?;
            *count = wp_add(*count, found)?;
            *max_path = (*max_path).max(path);
            Ok(())
        };
        match stmt {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init)
            | SirStmt::Return(Some(init))
            | SirStmt::FieldAssign { val: init, .. }
            | SirStmt::Prefetch { idx: init, .. } => visit(init)?,
            SirStmt::IndexAssign { idx, val, .. } => {
                visit(idx)?;
                visit(val)?;
            }
            SirStmt::If { cond, .. } => visit(cond)?,
            _ => {}
        }
        Ok(())
    }

    /// Charge the frozen S15 inline-expansion checker at one current replay
    /// window.  Each row is derived from the witness being admitted; no
    /// registry-wide maximum or fixed pass multiplier is reused.
    fn charge_inline_checker(
        &self,
        witness: &crate::trust::StmtWitness,
    ) -> Result<(), BudgetError> {
        if self.budget.is_none() {
            return Ok(());
        }
        let before = self.bound_stmts(&witness.before, 1)?;
        let after = self.bound_stmts(&witness.after, 1)?;
        let callee = match witness.callee.as_deref() {
            Some(callee) => self.bound_func(callee, 1)?,
            None => WpBoundInput::default(),
        };
        let mut input = before.add(after)?.add(callee)?;
        input.bytes = wp_add(input.bytes, witness.rule.len())?;
        input.text_bytes = wp_add(input.text_bytes, witness.rule.len())?;
        input.nodes = wp_add(input.nodes, 1)?;

        let mut occurrences = 0usize;
        let mut max_path = 0usize;
        if let Some(callee) = witness.callee.as_deref() {
            for stmt in &witness.before {
                self.inline_stmt_occurrences(stmt, &callee.name, &mut occurrences, &mut max_path)?;
            }
        }

        let n = input.nodes.max(1);
        let b = input.bytes.max(1);
        let m = input.max_expr_bytes.max(1);
        let mn = input.max_expr_nodes.max(1);
        let c = callee.nodes.max(1);
        let o = occurrences;
        let p = max_path;
        let s = witness.after.len().saturating_sub(1);
        let l = witness.callee.as_deref().map_or(0, |f| f.body.len());
        let q = witness.callee.as_deref().map_or(0, |f| f.params.len());
        let tries = 3usize; // cf_try_superopt, cf_try_wp_expr, cf_try_wp_block
        let remaps = wp_add(wp_mul(l, 2)?, 1)?;
        let n2 = wp_mul(n, n)?;
        let text = input.text_bytes;
        let slot_bytes = wp_add(
            std::mem::size_of::<SirExpr>(),
            wp_mul(4, std::mem::size_of::<usize>())?,
        )?;
        let stmt_slot = std::mem::size_of::<SirStmt>();

        let walk_work = wp_add(
            wp_add(before.nodes, before.text_bytes)?,
            wp_mul(o, wp_add(n, wp_add(p, 1)?)?)?,
        )?;
        let walk_allocation = wp_add(
            wp_add(before.bytes, wp_mul(before.nodes, slot_bytes)?)?,
            wp_mul(o, wp_add(before.bytes, wp_mul(p, slot_bytes)?)?)?,
        )?;

        let window_passes = wp_add(
            wp_add(2, wp_mul(2, tries)?)?,
            wp_add(
                wp_mul(2, l)?,
                wp_add(wp_mul(2, p)?, wp_add(wp_mul(2, q)?, s)?)?,
            )?,
        )?;
        let snapshot_work = wp_mul(o, wp_mul(tries, c)?)?;
        let clone_work = wp_mul(o, wp_mul(remaps, wp_mul(n, mn)?)?)?;
        let nested_work = wp_mul(
            o,
            wp_mul(remaps, wp_add(wp_mul(n2, window_passes)?, text)?)?,
        )?;
        let nested_allocation = wp_mul(
            o,
            wp_mul(
                remaps,
                wp_add(
                    wp_add(b, wp_mul(n, m)?)?,
                    wp_mul(window_passes, wp_mul(n, slot_bytes)?)?,
                )?,
            )?,
        )?;
        let verify_work = wp_mul(o, wp_mul(tries, wp_mul(wp_add(p, 2)?, n)?)?)?;
        let verify_allocation = wp_mul(
            o,
            wp_mul(
                tries,
                wp_add(
                    wp_mul(wp_add(p, 1)?, b)?,
                    wp_mul(wp_mul(p, n)?, slot_bytes)?,
                )?,
            )?,
        )?;
        let rebuild_work = wp_mul(o, wp_mul(tries, wp_add(n, wp_mul(s, n)?)?)?)?;
        let rebuild_allocation = wp_mul(o, wp_mul(tries, wp_add(b, wp_mul(s, stmt_slot)?)?)?)?;
        let common_work = wp_add(wp_add(wp_mul(n, 2)?, s)?, text)?;
        let common_allocation = wp_add(wp_mul(n, slot_bytes)?, wp_mul(s, stmt_slot)?)?;

        let work = wp_add(
            walk_work,
            wp_add(
                snapshot_work,
                wp_add(
                    clone_work,
                    wp_add(
                        nested_work,
                        wp_add(verify_work, wp_add(rebuild_work, common_work)?)?,
                    )?,
                )?,
            )?,
        )?;
        let allocation = wp_add(
            walk_allocation,
            wp_add(
                nested_allocation,
                wp_add(
                    verify_allocation,
                    wp_add(rebuild_allocation, common_allocation)?,
                )?,
            )?,
        )?;
        // Nested checker interpretations can traverse the witness, callee,
        // and occurrence path together.  Sum component depths rather than
        // taking a maximum that could understate the actual stack.
        let checker_depth = wp_add(
            wp_add(before.depth, after.depth)?,
            wp_add(callee.depth, wp_add(p, 1)?)?,
        )?;
        self.check_bound_depth(checker_depth)?;
        self.charge_nodes(work)?;
        self.work(work)?;
        self.allocation_bytes(allocation)
    }
}

/// Whole-Program Optimizer (`src/whole_prog.rs`, Items #3 & #14):
/// 1. **Whole-Program Reachability & Dead Function Elimination**: prunes unreachable functions from `main`.
/// 2. **Identical Code Folding (ICF)**: merges α-equivalent pure functions into a single symbol, saving L1i footprint!
/// 3. **Self Tail-Call Optimization (`TailCallSelf`)**: lowers tail-recursive `return f(...)` (including inside `if`/`else`/`switch`)
///    into zero-stack `SirStmt::TailCallSelf { args }`, turning recursion into a tight register loop!
/// 4. **Call-Graph Cost-Guided Inlining**: inlines small/hot non-recursive functions directly into call sites,
///    exposing cross-function constants, SROA structs, and loop bodies to GVN, E-Graph, and Auto-Vectorization!
pub fn run_whole_program_opt(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    // The candidate structured-run worker is a symbolic, non-ordinary call
    // edge. Until ICF, inlining and dead-function elimination all understand
    // that edge, leave the *entire* whole-program pass untouched whenever a
    // direct reserved scope capability is present. A valid future run site
    // must carry its owner in a direct nominal local. This guard is not a
    // verifier, does not cover other optimization phases, and does not enable
    // scope operations: mandatory SIR preflight still rejects them outright.
    if prog
        .funcs
        .iter()
        .any(crate::sir_scope_confinement::has_direct_capability)
    {
        return;
    }
    // 1. Self Tail-Call Optimization (`TailCallSelf`) on every function before inlining!
    for func in &mut prog.funcs {
        let name = func.name.clone();
        let body = std::mem::take(&mut func.body);
        let (new_body, count) = rewrite_self_tail_calls(body, &name);
        func.body = new_body;
        if count > 0 {
            report.tail_calls_optimized += count;
            report.estimated_cycles_saved += (count as u64) * 32;
            report.notes.push(format!(
                "Tail-Call Optimization: converted {count} tail-recursive call(s) in `{name}` to O(1)-stack loop jumps"
            ));
        }
    }

    // 2. Identical Code Folding (ICF) for non-`main` functions with identical signature & SIR AST
    run_identical_code_folding(prog, report);

    // 3. Cost-Guided Call-Graph Inliner (single-return pure/small callees + `sret` ADT/struct callees)
    run_sret_inliner(prog, report);
    run_callgraph_inliner(prog, report);

    // 4. Dead Function Elimination (prune functions unreachable from `main` in multi-fn programs)
    if prog.funcs.len() >= 3 {
        let reachable = compute_reachable_funcs(&prog.funcs, "main");
        let before = prog.funcs.len();
        prog.funcs
            .retain(|f| f.name == "main" || reachable.contains(&f.name));
        let pruned = before.saturating_sub(prog.funcs.len());
        if pruned > 0 {
            report.dead_funcs_pruned += pruned;
        }
    }
}

/// Transactional budgeted whole-program optimization.
///
/// The input program and report are cloned only after their complete owned
/// graph has been measured and charged.  All transformations run on that
/// candidate; a resource error returns the stable `E0905` diagnostic and leaves
/// both caller objects untouched.  Charges are never refunded, including when
/// an S15 witness denial causes a speculative rewrite to be rolled back.
/// The legacy entry point above remains the compatibility path for callers
/// which have not yet composed an invocation budget.  The deferred residuals
/// are intentionally unchanged by R24.1--R24.3:
///
/// * `tiers.rs:503` still calls the legacy `run_whole_program_opt` (R24.4 is
///   gated on the separate tiers-seam decision);
/// * `codegen_aarch64.rs:244`, `codegen_riscv64.rs:308`, and
///   `sir_verify.rs:540` still use the legacy reachability/emit entry points;
/// * exact accounting inside the `trust.rs` S15 checker remains A4 debt.  The
///   budgeted transaction reserves a conservative upper bound for those scans,
///   rather than changing the frozen checker implementation.
pub fn run_whole_program_opt_with_budget(
    prog: &mut CompiledProgram,
    report: &mut SuperoptReport,
    budget: &InvocationBudget,
) -> Result<(), Diagnostic> {
    let mut ac = WpAccounting::new(Some(budget), wp_funcs_span(&prog.funcs));
    let analysis = ac
        .analyze_program(prog, report)
        .map_err(|error| ac.resource(error))?;

    // Keep the existing reserved-scope fail-closed guard.  The analysis above
    // has already charged the metadata/type/body preflight, so this early
    // return cannot hide an unbounded scan or publish a partial optimization.
    if prog
        .funcs
        .iter()
        .any(crate::sir_scope_confinement::has_direct_capability)
    {
        budget.ensure_ok().map_err(|error| ac.resource(error))?;
        return Ok(());
    }

    // The snapshot is charged before either transaction clone.  The common
    // envelope is also reserved before cloning; tail, ICF, and SRET charges
    // below are deliberately at their phase boundaries so a later resource
    // error can roll back mutations already performed on the candidate.
    let phase_charges = ac
        .phase_charges(&analysis)
        .map_err(|error| ac.resource(error))?;
    ac.allocation_bytes(analysis.snapshot_bytes)
        .map_err(|error| ac.resource(error))?;
    ac.charge_common_whole_program(&phase_charges)
        .map_err(|error| ac.resource(error))?;
    let mut candidate = prog.clone();
    let mut candidate_report = report.clone();
    let note_capacity = wp_add(analysis.functions, 1).map_err(|error| ac.resource(error))?;
    ac.reserve_vec(&mut candidate_report.notes, note_capacity)
        .map_err(|error| ac.resource(error))?;

    // 1. Self Tail-Call Optimization.  Charge the recursive walk and the
    // rebuilding-vector upper bound before taking or replacing any body.
    ac.charge_tail_call(&phase_charges)
        .map_err(|error| ac.resource(error))?;
    for func in &mut candidate.funcs {
        let name = func.name.clone();
        let body = std::mem::take(&mut func.body);
        let (new_body, count) = rewrite_self_tail_calls(body, &name);
        func.body = new_body;
        if count > 0 {
            candidate_report.tail_calls_optimized += count;
            candidate_report.estimated_cycles_saved += (count as u64) * 32;
            candidate_report.notes.push(format!(
                "Tail-Call Optimization: converted {count} tail-recursive call(s) in `{name}` to O(1)-stack loop jumps"
            ));
        }
    }

    // 2. ICF maps, fingerprints, cloned names, and rewrite targets are
    // reserved before the first ICF mutation.  The legacy helper is retained
    // so successful budgeted and compatibility paths have identical output.
    ac.charge_icf(&phase_charges)
        .map_err(|error| ac.resource(error))?;
    run_identical_code_folding(&mut candidate, &mut candidate_report);

    // 3. SRET owns the two-round normalization/amplification envelope.  Its
    // charge precedes registry construction and every candidate mutation.
    ac.charge_sret(&phase_charges)
        .map_err(|error| ac.resource(error))?;
    run_sret_inliner(&mut candidate, &mut candidate_report);

    // Registry construction, substitution/replay, and frozen S15 admission
    // are charged at their actual budgeted operations below.
    run_callgraph_inliner_budgeted(&mut candidate, &mut candidate_report, &mut ac)
        .map_err(|error| ac.resource(error))?;

    // 4. Dead Function Elimination uses the budgeted collector directly, so
    // this repeated reachability scan is charged rather than hidden in the
    // legacy compatibility wrapper.
    if candidate.funcs.len() >= 3 {
        let reachable = compute_reachable_funcs_budgeted(&candidate.funcs, "main", &mut ac)
            .map_err(|error| ac.resource(error))?;
        let before = candidate.funcs.len();
        candidate
            .funcs
            .retain(|f| f.name == "main" || reachable.contains(&f.name));
        let pruned = before.saturating_sub(candidate.funcs.len());
        if pruned > 0 {
            candidate_report.dead_funcs_pruned += pruned;
        }
    }

    // A sticky failure from any nested charge is fail-closed even if a legacy
    // helper happened to return an ordinary optimization rejection.
    budget.ensure_ok().map_err(|error| ac.resource(error))?;
    *prog = candidate;
    *report = candidate_report;
    Ok(())
}

fn rewrite_self_tail_calls(stmts: Vec<SirStmt>, fname: &str) -> (Vec<SirStmt>, usize) {
    let mut total = 0;
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Return(Some(SirExpr::Call { func_name, args })) if func_name == fname => {
                total += 1;
                out.push(SirStmt::TailCallSelf { args });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let (tb, c1) = rewrite_self_tail_calls(then_body, fname);
                let (eb, c2) = rewrite_self_tail_calls(else_body, fname);
                total += c1 + c2;
                out.push(SirStmt::If {
                    cond,
                    then_body: tb,
                    else_body: eb,
                });
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let mut new_cases = Vec::with_capacity(cases.len());
                for (vals, cb) in cases {
                    let (ncb, cc) = rewrite_self_tail_calls(cb, fname);
                    total += cc;
                    new_cases.push((vals, ncb));
                }
                let (ndb, dc) = rewrite_self_tail_calls(default_body, fname);
                total += dc;
                out.push(SirStmt::Switch {
                    scrut,
                    cases: new_cases,
                    default_body: ndb,
                });
            }
            other => out.push(other),
        }
    }
    (out, total)
}

fn run_identical_code_folding(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    let mut canonical_by_sig: HashMap<String, String> = HashMap::new();
    let mut redirect: HashMap<String, String> = HashMap::new();

    for f in &prog.funcs {
        if f.name == "main" {
            continue;
        }
        // Only fold functions that don't self-call by name (already TCO'd or non-recursive)
        if stmts_call_func(&f.body, &f.name) {
            continue;
        }
        let param_tys: Vec<_> = f.params.iter().map(|(_, ty, s)| (ty, s)).collect();
        let fingerprint = format!("{:?}->{:?}:{:?}", param_tys, f.ret_ty, f.body);
        if let Some(canon) = canonical_by_sig.get(&fingerprint) {
            redirect.insert(f.name.clone(), canon.clone());
        } else {
            canonical_by_sig.insert(fingerprint, f.name.clone());
        }
    }

    if redirect.is_empty() {
        return;
    }

    for f in &mut prog.funcs {
        rewrite_call_targets(&mut f.body, &redirect);
    }
    report.icf_merged_funcs += redirect.len();
    report.notes.push(format!(
        "Identical Code Folding (ICF): deduplicated {} structurally identical function(s)",
        redirect.len()
    ));
}

fn run_callgraph_inliner(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    // Identify inlineable expression-bodied or short pure single-return functions:
    // Case A: `fn foo(p0, p1, ...) -> T { return <expr>; }` (zero local allocations beyond params!)
    let mut expr_callees: HashMap<String, (Vec<(usize, Type)>, SirExpr)> = HashMap::new();
    // Case B: `fn foo(p0, ...) -> T { let ...; ...; return <expr>; }` (up to 6 simple `Let` bindings + `Return`)
    let mut block_callees: HashMap<
        String,
        (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr),
    > = HashMap::new();
    // SirFunc snapshots per registered callee (S15/C7): the
    // inline_expansion checker re-derives callee form from the
    // snapshot, never from these decomposed registries.
    let mut callee_snaps: HashMap<String, SirFunc> = HashMap::new();

    for f in &prog.funcs {
        if crate::sir_verify::has_shared_addresses(f) {
            continue;
        }
        // Async functions return `Future[T]`; inlining their value-body would
        // drop the `Future` wrapper and break the call-site type. Phase-1 keeps
        // async calls as real calls (the comptime-async fold handles them).
        if f.is_async {
            continue;
        }
        if f.name == "main" || stmts_call_func(&f.body, &f.name) || has_tail_self(&f.body) {
            continue;
        }
        // Skip functions taking array/struct parameters so stack layout aliasing stays simple
        if f.params.iter().any(|(_, ty, _)| ty.qword_size(&[]) > 1) {
            continue;
        }

        let mut cmov_synthesized_in_inliner = 0usize;
        let mut extract_terminal_ret_expr = |st: &SirStmt| -> Option<SirExpr> {
            match st {
                SirStmt::Return(Some(ret_e)) => Some(ret_e.clone()),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } if matches!(
                    f.ret_ty,
                    crate::ast::Type::Int(_)
                        | crate::ast::Type::BitInt { .. }
                        | crate::ast::Type::Bool
                        | crate::ast::Type::Enum(_)
                ) && then_body.len() == 1
                    && else_body.len() == 1 =>
                {
                    if let (SirStmt::Return(Some(t)), SirStmt::Return(Some(e))) =
                        (&then_body[0], &else_body[0])
                    {
                        if is_speculatable_select_arm(t) && is_speculatable_select_arm(e) {
                            cmov_synthesized_in_inliner += 1;
                            return Some(SirExpr::Select {
                                cond: Box::new(cond.clone()),
                                then_val: Box::new(t.clone()),
                                else_val: Box::new(e.clone()),
                            });
                        }
                    }
                    None
                }
                _ => None,
            }
        };

        if f.body.len() == 1 {
            if let Some(ret_e) = extract_terminal_ret_expr(&f.body[0]) {
                if expr_cost_nodes(&ret_e) <= 28 {
                    report.branchless_selects += cmov_synthesized_in_inliner;
                    expr_callees.insert(
                        f.name.clone(),
                        (
                            f.params.iter().map(|(_, ty, s)| (*s, ty.clone())).collect(),
                            ret_e,
                        ),
                    );
                    callee_snaps.insert(f.name.clone(), f.clone());
                    continue;
                }
            }
        }

        if (2..=6).contains(&f.body.len()) {
            let mut lets = Vec::new();
            let mut ok = true;
            for st in &f.body[..f.body.len() - 1] {
                if let SirStmt::Let { slot, init } = st {
                    if f.locals[*slot].qword_count == 1 && expr_cost_nodes(init) <= 18 {
                        lets.push((*slot, init.clone()));
                    } else {
                        ok = false;
                        break;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(ret_e) = f.body.last().and_then(&mut extract_terminal_ret_expr) {
                    if expr_cost_nodes(&ret_e) <= 24 {
                        report.branchless_selects += cmov_synthesized_in_inliner;
                        let local_defs: Vec<(usize, LocalSlot)> = f
                            .locals
                            .iter()
                            .enumerate()
                            .map(|(i, l)| (i, l.clone()))
                            .collect();
                        block_callees.insert(f.name.clone(), (local_defs, lets, ret_e));
                        callee_snaps.insert(f.name.clone(), f.clone());
                    }
                }
            }
        }
    }

    if expr_callees.is_empty() && block_callees.is_empty() {
        return;
    }

    // Map `func_name -> param_slots` for block callees too
    let func_param_slots: HashMap<String, Vec<usize>> = prog
        .funcs
        .iter()
        .map(|f| {
            (
                f.name.clone(),
                f.params.iter().map(|(_, _, s)| *s).collect(),
            )
        })
        .collect();

    for f in &mut prog.funcs {
        let fname = f.name.clone();
        let func_view = crate::trust::locals_only_view(f);
        let body = std::mem::take(&mut f.body);
        let mut inlined_here = 0usize;
        f.body = inline_in_stmts(
            body,
            &fname,
            &mut f.locals,
            &expr_callees,
            &block_callees,
            &func_param_slots,
            &callee_snaps,
            report,
            &func_view,
            &mut inlined_here,
        );
        if inlined_here > 0 {
            report.whole_prog_inlined += inlined_here;
            report.estimated_cycles_saved += (inlined_here as u64) * 18;
        }
    }
}

/// Which root of the enclosing statement an expansion event
/// belongs to (S15/C7 gating; IndexAssign carries two roots).
#[derive(Clone, Copy, PartialEq, Eq)]
enum WpRoot {
    Main,
    Idx,
    Val,
}

#[derive(Clone, Copy)]
enum WpStep {
    L,
    R,
    Unary,
    CallArg(usize),
    StdCallArg(usize),
}

/// One recorded whole_prog inline expansion. Phase 2
/// (`wp_gate_events`) replays events in recording order and
/// rebuilds the enclosing-statement witness per event; the
/// checker re-derives the occurrence from the window itself.
struct WpEvent {
    root: WpRoot,
    path: Vec<WpStep>,
    callee: SirFunc,
    seg_start: usize,
    seg_end: usize,
    locals_base: usize,
    substituted: SirExpr,
}

enum WpTemplate {
    Let {
        slot: usize,
    },
    Assign {
        slot: usize,
    },
    Return,
    Expr,
    IfCond {
        then_body: Vec<SirStmt>,
        else_body: Vec<SirStmt>,
    },
    IndexAssign {
        base_slot: usize,
    },
}

fn wp_rebuild(template: &WpTemplate, roots: &[(WpRoot, SirExpr)]) -> Option<SirStmt> {
    let get = |r: WpRoot| roots.iter().find(|(x, _)| *x == r).map(|(_, e)| e.clone());
    match template {
        WpTemplate::Let { slot } => Some(SirStmt::Let {
            slot: *slot,
            init: get(WpRoot::Main)?,
        }),
        WpTemplate::Assign { slot } => Some(SirStmt::Assign {
            slot: *slot,
            val: get(WpRoot::Main)?,
        }),
        WpTemplate::Return => Some(SirStmt::Return(Some(get(WpRoot::Main)?))),
        WpTemplate::Expr => Some(SirStmt::Expr(get(WpRoot::Main)?)),
        WpTemplate::IfCond {
            then_body,
            else_body,
        } => Some(SirStmt::If {
            cond: get(WpRoot::Main)?,
            then_body: then_body.clone(),
            else_body: else_body.clone(),
        }),
        WpTemplate::IndexAssign { base_slot } => Some(SirStmt::IndexAssign {
            base_slot: *base_slot,
            idx: get(WpRoot::Idx)?,
            val: get(WpRoot::Val)?,
        }),
    }
}

fn wp_apply_substitution(root: &SirExpr, path: &[WpStep], sub: &SirExpr) -> Option<SirExpr> {
    if path.is_empty() {
        return Some(sub.clone());
    }
    match (root, path[0]) {
        (
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                lhs_iv,
                rhs_iv,
            },
            WpStep::L,
        ) => Some(SirExpr::Binary {
            op: *op,
            lhs: Box::new(wp_apply_substitution(lhs, &path[1..], sub)?),
            rhs: rhs.clone(),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                lhs_iv,
                rhs_iv,
            },
            WpStep::R,
        ) => Some(SirExpr::Binary {
            op: *op,
            lhs: lhs.clone(),
            rhs: Box::new(wp_apply_substitution(rhs, &path[1..], sub)?),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        }),
        (
            SirExpr::FloatBin {
                op,
                lhs,
                rhs,
                fast_math,
            },
            WpStep::L,
        ) => Some(SirExpr::FloatBin {
            op: *op,
            lhs: Box::new(wp_apply_substitution(lhs, &path[1..], sub)?),
            rhs: rhs.clone(),
            fast_math: *fast_math,
        }),
        (
            SirExpr::FloatBin {
                op,
                lhs,
                rhs,
                fast_math,
            },
            WpStep::R,
        ) => Some(SirExpr::FloatBin {
            op: *op,
            lhs: lhs.clone(),
            rhs: Box::new(wp_apply_substitution(rhs, &path[1..], sub)?),
            fast_math: *fast_math,
        }),
        (SirExpr::Unary { op, expr }, WpStep::Unary) => Some(SirExpr::Unary {
            op: *op,
            expr: Box::new(wp_apply_substitution(expr, &path[1..], sub)?),
        }),
        (SirExpr::Call { func_name, args }, WpStep::CallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = wp_apply_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::Call {
                func_name: func_name.clone(),
                args,
            })
        }
        (SirExpr::StdCall { func, args }, WpStep::StdCallArg(i)) => {
            let mut args = args.clone();
            *args.get_mut(i)? = wp_apply_substitution(&args[i].clone(), &path[1..], sub)?;
            Some(SirExpr::StdCall { func: *func, args })
        }
        _ => None,
    }
}

/// Phase 2 for whole_prog inlining: replay recorded events in
/// order, gating each through the `inline_expansion` witness
/// (common policy gate, slice 3: Certified fail-closed, Legacy
/// admit-with-record). First reject rolls the statement back to
/// the last admitted event.
#[allow(clippy::too_many_arguments)]
fn wp_path_clone(ac: &mut WpAccounting<'_>, path: &[WpStep]) -> Result<Vec<WpStep>, BudgetError> {
    ac.charge_path_clone(path)?;
    Ok(path.to_vec())
}

fn wp_roots_clone(
    ac: &mut WpAccounting<'_>,
    roots: &[(WpRoot, SirExpr)],
) -> Result<Vec<(WpRoot, SirExpr)>, BudgetError> {
    ac.charge_roots_clone(roots)?;
    Ok(roots.to_vec())
}

fn wp_stmts_clone(
    ac: &mut WpAccounting<'_>,
    stmts: &[SirStmt],
) -> Result<Vec<SirStmt>, BudgetError> {
    ac.charge_stmts_clone(stmts)?;
    Ok(stmts.to_vec())
}

fn wp_stmt_clone(ac: &mut WpAccounting<'_>, stmt: &SirStmt) -> Result<SirStmt, BudgetError> {
    ac.charge_stmt_clone(stmt)?;
    Ok(stmt.clone())
}

fn wp_subst_slots(
    ac: &mut WpAccounting<'_>,
    expr: SirExpr,
    map: &HashMap<usize, SirExpr>,
) -> Result<SirExpr, BudgetError> {
    ac.charge_subst_slots(&expr, map)?;
    Ok(subst_slots_expr(expr, map))
}

fn wp_string_clone(ac: &mut WpAccounting<'_>, value: &str) -> Result<String, BudgetError> {
    ac.charge_string_clone(value)?;
    Ok(value.to_string())
}

fn wp_type_clone(ac: &mut WpAccounting<'_>, ty: &Type) -> Result<Type, BudgetError> {
    ac.charge_type_clone(ty)?;
    Ok(ty.clone())
}

fn wp_expr_clone(ac: &mut WpAccounting<'_>, expr: &SirExpr) -> Result<SirExpr, BudgetError> {
    ac.charge_expr_clone(expr)?;
    Ok(expr.clone())
}

fn wp_func_clone(ac: &mut WpAccounting<'_>, func: &SirFunc) -> Result<SirFunc, BudgetError> {
    ac.charge_func_clone(func)?;
    Ok(func.clone())
}

fn wp_locals_only_view(ac: &mut WpAccounting<'_>, func: &SirFunc) -> Result<SirFunc, BudgetError> {
    let name = wp_string_clone(ac, &func.name)?;
    let ret_ty = wp_type_clone(ac, &func.ret_ty)?;
    let mut locals = Vec::new();
    ac.reserve_vec(&mut locals, func.locals.len())?;
    for local in &func.locals {
        let name = wp_string_clone(ac, &local.name)?;
        let ty = wp_type_clone(ac, &local.ty)?;
        ac.push_bounded(
            &mut locals,
            LocalSlot {
                name,
                ty,
                qword_count: local.qword_count,
            },
        )?;
    }
    Ok(SirFunc {
        name,
        params: Vec::new(),
        ret_ty,
        is_pure: func.is_pure,
        is_async: false,
        locals,
        body: Vec::new(),
        span: func.span,
    })
}

fn wp_has_shared_addresses(ac: &mut WpAccounting<'_>, func: &SirFunc) -> Result<bool, BudgetError> {
    // `shared_address_slots` uses two iterative reference vectors in addition
    // to its hash set.  The deep-function envelope covers those temporaries;
    // charge two passes because both work lists can be live at once.
    let input = ac.bound_func(func, 1)?;
    ac.charge_bound(input, 1, 2)?;
    // Valid SIR has at most one distinct slot per local, but the legacy scan
    // also accepts externally constructed SIR.  Bound its set by the visited
    // node count as well, with geometric growth included.
    let slots = wp_mul(wp_add(input.nodes, wp_add(func.locals.len(), 1)?)?, 2)?;
    ac.allocation::<usize>(slots)?;
    Ok(crate::sir_verify::has_shared_addresses(func))
}

fn wp_stmts_call_func(
    stmts: &[SirStmt],
    target: &str,
    ac: &mut WpAccounting<'_>,
) -> Result<bool, BudgetError> {
    let mut callees = HashSet::new();
    collect_callees_stmts_for_accounting(stmts, &mut callees, ac)?;
    ac.work(target.len())?;
    Ok(callees.contains(target))
}

fn wp_extract_terminal_ret_expr(
    ac: &mut WpAccounting<'_>,
    func: &SirFunc,
    stmt: &SirStmt,
    cmov_synthesized_in_inliner: &mut usize,
) -> Result<Option<SirExpr>, BudgetError> {
    match stmt {
        SirStmt::Return(Some(ret_e)) => Ok(Some(wp_expr_clone(ac, ret_e)?)),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } if matches!(
            func.ret_ty,
            crate::ast::Type::Int(_)
                | crate::ast::Type::BitInt { .. }
                | crate::ast::Type::Bool
                | crate::ast::Type::Enum(_)
        ) && then_body.len() == 1
            && else_body.len() == 1 =>
        {
            if let (SirStmt::Return(Some(t)), SirStmt::Return(Some(e))) =
                (&then_body[0], &else_body[0])
            {
                ac.charge_expr_scan(t)?;
                let t_speculatable = is_speculatable_select_arm(t);
                let e_speculatable = if t_speculatable {
                    ac.charge_expr_scan(e)?;
                    is_speculatable_select_arm(e)
                } else {
                    false
                };
                if t_speculatable && e_speculatable {
                    *cmov_synthesized_in_inliner += 1;
                    let cond = wp_expr_clone(ac, cond)?;
                    let t = wp_expr_clone(ac, t)?;
                    let e = wp_expr_clone(ac, e)?;
                    let cond = wp_box(ac, cond)?;
                    let t = wp_box(ac, t)?;
                    let e = wp_box(ac, e)?;
                    return Ok(Some(SirExpr::Select {
                        cond,
                        then_val: t,
                        else_val: e,
                    }));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn run_callgraph_inliner_budgeted(
    prog: &mut CompiledProgram,
    report: &mut SuperoptReport,
    ac: &mut WpAccounting<'_>,
) -> Result<(), BudgetError> {
    ac.ensure_ok()?;
    let mut expr_callees: HashMap<String, (Vec<(usize, Type)>, SirExpr)> = HashMap::new();
    let mut block_callees: HashMap<
        String,
        (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr),
    > = HashMap::new();
    let mut callee_snaps: HashMap<String, SirFunc> = HashMap::new();

    for f in &prog.funcs {
        ac.work(1)?;
        if wp_has_shared_addresses(ac, f)? {
            continue;
        }
        if f.is_async {
            continue;
        }
        ac.work(f.name.len())?;
        if f.name == "main" {
            continue;
        }
        if wp_stmts_call_func(&f.body, &f.name, ac)? {
            continue;
        }
        ac.charge_stmts_scan(&f.body)?;
        if has_tail_self(&f.body) {
            continue;
        }

        let mut skip_parameter = false;
        for (name, ty, _) in &f.params {
            ac.charge_type_scan(ty)?;
            ac.work(name.len())?;
            if ac.checked_qword_size(ty)? > 1 {
                skip_parameter = true;
                break;
            }
        }
        if skip_parameter {
            continue;
        }

        let mut cmov_synthesized_in_inliner = 0usize;
        if f.body.len() == 1 {
            let ret_e =
                wp_extract_terminal_ret_expr(ac, f, &f.body[0], &mut cmov_synthesized_in_inliner)?;
            if let Some(ret_e) = ret_e {
                ac.charge_expr_scan(&ret_e)?;
                if expr_cost_nodes(&ret_e) <= 28 {
                    report.branchless_selects += cmov_synthesized_in_inliner;
                    let mut param_types = Vec::new();
                    ac.reserve_vec(&mut param_types, f.params.len())?;
                    for (_, ty, slot) in &f.params {
                        let ty = wp_type_clone(ac, ty)?;
                        ac.push_bounded(&mut param_types, (*slot, ty))?;
                    }
                    let key = wp_string_clone(ac, &f.name)?;
                    ac.insert_bounded(&mut expr_callees, key, (param_types, ret_e))?;
                    let snapshot = wp_func_clone(ac, f)?;
                    let key = wp_string_clone(ac, &f.name)?;
                    ac.insert_bounded(&mut callee_snaps, key, snapshot)?;
                    continue;
                }
            }
        }

        if (2..=6).contains(&f.body.len()) {
            let mut lets = Vec::new();
            let mut ok = true;
            for st in &f.body[..f.body.len() - 1] {
                if let SirStmt::Let { slot, init } = st {
                    ac.charge_expr_scan(init)?;
                    if f.locals[*slot].qword_count == 1 && expr_cost_nodes(init) <= 18 {
                        let init = wp_expr_clone(ac, init)?;
                        ac.push_bounded(&mut lets, (*slot, init))?;
                    } else {
                        ok = false;
                        break;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                let ret_e = match f.body.last() {
                    Some(st) => {
                        wp_extract_terminal_ret_expr(ac, f, st, &mut cmov_synthesized_in_inliner)?
                    }
                    None => None,
                };
                if let Some(ret_e) = ret_e {
                    ac.charge_expr_scan(&ret_e)?;
                    if expr_cost_nodes(&ret_e) <= 24 {
                        report.branchless_selects += cmov_synthesized_in_inliner;
                        let mut local_defs = Vec::new();
                        ac.reserve_vec(&mut local_defs, f.locals.len())?;
                        for (i, local) in f.locals.iter().enumerate() {
                            let name = wp_string_clone(ac, &local.name)?;
                            let ty = wp_type_clone(ac, &local.ty)?;
                            let local = LocalSlot {
                                name,
                                ty,
                                qword_count: local.qword_count,
                            };
                            ac.push_bounded(&mut local_defs, (i, local))?;
                        }
                        let key = wp_string_clone(ac, &f.name)?;
                        ac.insert_bounded(&mut block_callees, key, (local_defs, lets, ret_e))?;
                        let snapshot = wp_func_clone(ac, f)?;
                        let key = wp_string_clone(ac, &f.name)?;
                        ac.insert_bounded(&mut callee_snaps, key, snapshot)?;
                    }
                }
            }
        }
    }

    if expr_callees.is_empty() && block_callees.is_empty() {
        return Ok(());
    }

    let mut func_param_slots: HashMap<String, Vec<usize>> = HashMap::new();
    for f in &prog.funcs {
        let mut slots = Vec::new();
        ac.reserve_vec(&mut slots, f.params.len())?;
        for (_, _, slot) in &f.params {
            ac.push_bounded(&mut slots, *slot)?;
        }
        let key = wp_string_clone(ac, &f.name)?;
        ac.insert_bounded(&mut func_param_slots, key, slots)?;
    }

    for f in &mut prog.funcs {
        let fname = wp_string_clone(ac, &f.name)?;
        let func_view = wp_locals_only_view(ac, f)?;
        let body = std::mem::take(&mut f.body);
        let mut inlined_here = 0usize;
        f.body = inline_in_stmts_budgeted(
            body,
            &fname,
            &mut f.locals,
            &expr_callees,
            &block_callees,
            &func_param_slots,
            &callee_snaps,
            report,
            &func_view,
            &mut inlined_here,
            ac,
        )?;
        if inlined_here > 0 {
            report.whole_prog_inlined += inlined_here;
            report.estimated_cycles_saved += (inlined_here as u64) * 18;
        }
    }
    ac.ensure_ok()?;
    Ok(())
}

fn admit_inline_expansion_budgeted(
    witness: &crate::trust::StmtWitness,
    func_ctx: &SirFunc,
    report: &mut SuperoptReport,
    ac: &mut WpAccounting<'_>,
) -> Result<bool, BudgetError> {
    // The frozen checker is infallible, so its complete conservative
    // reservation is made before admission can publish a counter.  Exact
    // internal trust-rescan accounting remains the documented A4 debt.
    ac.charge_inline_checker(witness)?;
    Ok(crate::trust::admit_inline_expansion(
        witness, func_ctx, report,
    ))
}

#[allow(clippy::too_many_arguments)]
fn wp_gate_events_budgeted(
    template: &WpTemplate,
    mut cur_roots: Vec<(WpRoot, SirExpr)>,
    prelude: &[SirStmt],
    events: &[WpEvent],
    caller_locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
    ac: &mut WpAccounting<'_>,
) -> Result<Vec<SirStmt>, BudgetError> {
    let mut prefix: Vec<SirStmt> = Vec::new();
    for ev in events {
        let cur_root = match cur_roots.iter().find(|(r, _)| *r == ev.root) {
            Some((_, expr)) => wp_expr_clone(ac, expr)?,
            None => {
                caller_locals.truncate(ev.locals_base);
                break;
            }
        };
        let after_root = match ac.charge_substitution(&cur_root, &ev.path, &ev.substituted)? {
            Some(expr) => expr,
            None => {
                caller_locals.truncate(ev.locals_base);
                break;
            }
        };
        let before_stmt = match ac.charge_rebuild(template, &cur_roots)? {
            Some(stmt) => stmt,
            None => {
                caller_locals.truncate(ev.locals_base);
                break;
            }
        };
        let mut next_roots = wp_roots_clone(ac, &cur_roots)?;
        next_roots
            .iter_mut()
            .find(|(r, _)| *r == ev.root)
            .unwrap()
            .1 = after_root;
        let after_stmt = match ac.charge_rebuild(template, &next_roots)? {
            Some(stmt) => stmt,
            None => {
                caller_locals.truncate(ev.locals_base);
                break;
            }
        };
        let segment = &prelude[ev.seg_start..ev.seg_end];
        let mut after = wp_stmts_clone(ac, segment)?;
        ac.push_bounded(&mut after, after_stmt)?;

        ac.charge_string_clone("inline_expansion")?;
        let mut before = Vec::new();
        ac.push_bounded(&mut before, before_stmt)?;
        let callee = wp_func_clone(ac, &ev.callee)?;
        ac.allocation::<SirFunc>(1)?;
        let witness = crate::trust::StmtWitness {
            rule: "inline_expansion".to_string(),
            before,
            after,
            callee: Some(Box::new(callee)),
        };
        if admit_inline_expansion_budgeted(&witness, func_ctx, report, ac)? {
            *count += 1;
            for stmt in segment {
                let stmt = wp_stmt_clone(ac, stmt)?;
                ac.push_bounded(&mut prefix, stmt)?;
            }
            cur_roots = next_roots;
        } else {
            caller_locals.truncate(ev.locals_base);
            break;
        }
    }
    let final_stmt = ac
        .charge_rebuild(template, &cur_roots)?
        .expect("wp_gate_events: template roots always present by construction");
    ac.push_bounded(&mut prefix, final_stmt)?;
    Ok(prefix)
}

#[allow(clippy::too_many_arguments)]
fn inline_in_stmts_budgeted(
    stmts: Vec<SirStmt>,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize, Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
    ac: &mut WpAccounting<'_>,
) -> Result<Vec<SirStmt>, BudgetError> {
    let output_capacity = stmts.len();
    let mut out = Vec::new();
    ac.reserve_vec(&mut out, output_capacity)?;
    ac.ensure_ok()?;
    for stmt in stmts {
        let _stmt_guard = ac.enter_node()?;
        match stmt {
            SirStmt::Let { slot, init } => {
                let orig = wp_expr_clone(ac, &init)?;
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    init,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::Let { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::Assign { slot, val } => {
                let orig = wp_expr_clone(ac, &val)?;
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::Assign { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                let orig_idx = wp_expr_clone(ac, &idx)?;
                let orig_val = wp_expr_clone(ac, &val)?;
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    idx,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Idx,
                    ac,
                )?;
                let _ = inline_in_expr_budgeted(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Val,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::IndexAssign { base_slot },
                    vec![(WpRoot::Idx, orig_idx), (WpRoot::Val, orig_val)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::Return(Some(e)) => {
                let orig = wp_expr_clone(ac, &e)?;
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::Return,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::Expr(e) => {
                ac.charge_expr_clone(&e)?;
                let orig = e.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::Expr,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                // Bodies first: the rebuild template must carry the
                // final bodies when the cond window is checked.
                let then_body = inline_in_stmts_budgeted(
                    then_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                let else_body = inline_in_stmts_budgeted(
                    else_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                let orig = wp_expr_clone(ac, &cond)?;
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr_budgeted(
                    cond,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                    ac,
                )?;
                let gated = wp_gate_events_budgeted(
                    &WpTemplate::IfCond {
                        then_body,
                        else_body,
                    },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.extend_bounded(&mut out, gated)?;
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let body = inline_in_stmts_budgeted(
                    body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.push_bounded(
                    &mut out,
                    SirStmt::ForRange {
                        iter_slot,
                        start,
                        end,
                        body,
                        is_parallel,
                    },
                )?;
            }
            SirStmt::While { cond, body } => {
                let body = inline_in_stmts_budgeted(
                    body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                    ac,
                )?;
                ac.push_bounded(&mut out, SirStmt::While { cond, body })?;
            }
            SirStmt::CfgGraph { entry, blocks } => {
                // Slice 3 (audit finding 8): terminator events go
                // through the common inline gate
                // (`wp_gate_events_budgeted`, Return-template
                // witness): the prelude lands at block end, which
                // is exactly where the terminator evaluates, so
                // the statement-template proof carries over.
                // Denied events stop the gate (admitted prefix
                // kept, locals truncated inside the gate).
                let block_capacity = blocks.len();
                let mut new_blocks = Vec::new();
                ac.reserve_vec(&mut new_blocks, block_capacity)?;
                for b in blocks {
                    let mut pre_term = Vec::new();
                    let mut term_events: Vec<WpEvent> = Vec::new();
                    let mut term_path: Vec<WpStep> = Vec::new();
                    let new_term = match b.term {
                        SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => {
                            let orig_cond = cond.clone();
                            let locals_base0 = caller_locals.len();
                            let nc = inline_in_expr_budgeted(
                                cond,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                                ac,
                            )?;
                            let final_cond = if term_events.is_empty() {
                                nc
                            } else {
                                let mut prefix = wp_gate_events_budgeted(
                                    &WpTemplate::Return,
                                    vec![(WpRoot::Main, orig_cond.clone())],
                                    &pre_term,
                                    &term_events,
                                    caller_locals,
                                    report,
                                    func_ctx,
                                    count,
                                    ac,
                                )?;
                                match prefix.pop() {
                                    Some(SirStmt::Return(Some(final_expr))) => {
                                        pre_term = prefix;
                                        final_expr
                                    }
                                    _ => {
                                        caller_locals.truncate(locals_base0);
                                        pre_term = Vec::new();
                                        orig_cond
                                    }
                                }
                            };
                            SirCfgTerm::Branch {
                                cond: final_cond,
                                then_bb,
                                else_bb,
                            }
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            let orig_e = e.clone();
                            let locals_base0 = caller_locals.len();
                            let ne = inline_in_expr_budgeted(
                                e,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                                ac,
                            )?;
                            let final_e = if term_events.is_empty() {
                                ne
                            } else {
                                let mut prefix = wp_gate_events_budgeted(
                                    &WpTemplate::Return,
                                    vec![(WpRoot::Main, orig_e.clone())],
                                    &pre_term,
                                    &term_events,
                                    caller_locals,
                                    report,
                                    func_ctx,
                                    count,
                                    ac,
                                )?;
                                match prefix.pop() {
                                    Some(SirStmt::Return(Some(final_expr))) => {
                                        pre_term = prefix;
                                        final_expr
                                    }
                                    _ => {
                                        caller_locals.truncate(locals_base0);
                                        pre_term = Vec::new();
                                        orig_e
                                    }
                                }
                            };
                            SirCfgTerm::Return(Some(final_e))
                        }
                        other_t => other_t,
                    };
                    let mut new_stmts = inline_in_stmts_budgeted(
                        b.stmts,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                        ac,
                    )?;
                    ac.reserve_vec(&mut new_stmts, pre_term.len())?;
                    new_stmts.append(&mut pre_term);
                    ac.push_bounded(
                        &mut new_blocks,
                        SirCfgBlock {
                            id: b.id,
                            stmts: new_stmts,
                            term: new_term,
                        },
                    )?;
                }
                ac.push_bounded(
                    &mut out,
                    SirStmt::CfgGraph {
                        entry,
                        blocks: new_blocks,
                    },
                )?;
            }
            other => ac.push_bounded(&mut out, other)?,
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn inline_in_expr_budgeted(
    expr: SirExpr,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize, Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    prelude: &mut Vec<SirStmt>,
    events: &mut Vec<WpEvent>,
    path: &mut Vec<WpStep>,
    root: WpRoot,
    ac: &mut WpAccounting<'_>,
) -> Result<SirExpr, BudgetError> {
    let _expr_guard = ac.enter_node()?;
    let out = match expr {
        SirExpr::Call { func_name, args } if func_name != caller_name => {
            let arg_count = args.len();
            let mut new_args: Vec<SirExpr> = Vec::new();
            ac.reserve_vec(&mut new_args, arg_count)?;
            for (i, a) in args.into_iter().enumerate() {
                ac.push_bounded(path, WpStep::CallArg(i))?;
                let na = inline_in_expr_budgeted(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                    ac,
                )?;
                path.pop();
                ac.push_bounded(&mut new_args, na)?;
            }
            let args = new_args;

            ac.work(func_name.len())?;
            if let Some((pslots, body_e)) = expr_callees.get(&func_name) {
                if pslots.len() == args.len() {
                    ac.work(func_name.len())?;
                    let snap = match callee_snaps.get(&func_name) {
                        Some(snapshot) => Some(wp_func_clone(ac, snapshot)?),
                        None => None,
                    };
                    if let Some(snap) = snap {
                        let locals_base = caller_locals.len();
                        let seg_start = prelude.len();
                        // Bind non-trivial arguments to fresh caller temporaries so each arg evaluates once!
                        let mut subst: HashMap<usize, SirExpr> = HashMap::new();
                        for ((ps, param_ty), arg_e) in pslots.iter().zip(args.into_iter()) {
                            if matches!(
                                arg_e,
                                SirExpr::Int(_)
                                    | SirExpr::Bool(_)
                                    | SirExpr::FloatBits(_)
                                    | SirExpr::Var(_)
                            ) {
                                ac.insert_bounded(&mut subst, *ps, arg_e)?;
                            } else {
                                let tmp = caller_locals.len();
                                wp_push_local_named(
                                    ac,
                                    caller_locals,
                                    "__inl_arg_",
                                    tmp,
                                    param_ty,
                                )?;
                                ac.push_bounded(
                                    prelude,
                                    SirStmt::Let {
                                        slot: tmp,
                                        init: arg_e,
                                    },
                                )?;
                                ac.insert_bounded(&mut subst, *ps, SirExpr::Var(tmp))?;
                            }
                        }
                        let body = wp_expr_clone(ac, body_e)?;
                        let substituted = wp_subst_slots(ac, body, &subst)?;
                        let event_path = wp_path_clone(ac, path)?;
                        let event_substituted = wp_expr_clone(ac, &substituted)?;
                        ac.push_bounded(
                            events,
                            WpEvent {
                                root,
                                path: event_path,
                                callee: snap,
                                seg_start,
                                seg_end: prelude.len(),
                                locals_base,
                                substituted: event_substituted,
                            },
                        )?;
                        return Ok(substituted);
                    }
                }
            }

            ac.work(func_name.len())?;
            if let Some((callee_locals, lets, ret_e)) = block_callees.get(&func_name) {
                ac.work(func_name.len())?;
                if let Some(pslots) = func_param_slots.get(&func_name) {
                    if pslots.len() == args.len() {
                        ac.work(func_name.len())?;
                        let snap = match callee_snaps.get(&func_name) {
                            Some(snapshot) => Some(wp_func_clone(ac, snapshot)?),
                            None => None,
                        };
                        if let Some(snap) = snap {
                            let locals_base = caller_locals.len();
                            let seg_start = prelude.len();
                            let mut slot_map: HashMap<usize, SirExpr> = HashMap::new();
                            for (&ps, arg_e) in pslots.iter().zip(args.into_iter()) {
                                if matches!(
                                    arg_e,
                                    SirExpr::Int(_)
                                        | SirExpr::Bool(_)
                                        | SirExpr::FloatBits(_)
                                        | SirExpr::Var(_)
                                ) {
                                    ac.insert_bounded(&mut slot_map, ps, arg_e)?;
                                } else {
                                    let tmp = caller_locals.len();
                                    match callee_locals.get(ps) {
                                        Some((_, local)) => wp_push_local_named(
                                            ac,
                                            caller_locals,
                                            "__inl_p_",
                                            tmp,
                                            &local.ty,
                                        )?,
                                        None => wp_push_local_named(
                                            ac,
                                            caller_locals,
                                            "__inl_p_",
                                            tmp,
                                            &crate::ast::Type::int(),
                                        )?,
                                    }
                                    ac.push_bounded(
                                        prelude,
                                        SirStmt::Let {
                                            slot: tmp,
                                            init: arg_e,
                                        },
                                    )?;
                                    ac.insert_bounded(&mut slot_map, ps, SirExpr::Var(tmp))?;
                                }
                            }
                            for (old_slot, init_e) in lets {
                                let init = wp_expr_clone(ac, init_e)?;
                                let mapped_init = wp_subst_slots(ac, init, &slot_map)?;
                                let new_slot = caller_locals.len();
                                match callee_locals.get(*old_slot) {
                                    Some((_, local)) => wp_push_local_named(
                                        ac,
                                        caller_locals,
                                        "__inl_l_",
                                        new_slot,
                                        &local.ty,
                                    )?,
                                    None => wp_push_local_named(
                                        ac,
                                        caller_locals,
                                        "__inl_l_",
                                        new_slot,
                                        &crate::ast::Type::int(),
                                    )?,
                                }
                                ac.push_bounded(
                                    prelude,
                                    SirStmt::Let {
                                        slot: new_slot,
                                        init: mapped_init,
                                    },
                                )?;
                                ac.insert_bounded(
                                    &mut slot_map,
                                    *old_slot,
                                    SirExpr::Var(new_slot),
                                )?;
                            }
                            ac.charge_expr_clone(ret_e)?;
                            ac.charge_subst_slots(ret_e, &slot_map)?;
                            let substituted = subst_slots_expr(ret_e.clone(), &slot_map);
                            ac.charge_path_clone(path)?;
                            ac.charge_expr_clone(&substituted)?;
                            ac.push_bounded(
                                events,
                                WpEvent {
                                    root,
                                    path: path.clone(),
                                    callee: snap,
                                    seg_start,
                                    seg_end: prelude.len(),
                                    locals_base,
                                    substituted: substituted.clone(),
                                },
                            )?;
                            return Ok(substituted);
                        }
                    }
                }
            }

            SirExpr::Call { func_name, args }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            if matches!(op, crate::ast::BinOp::And | crate::ast::BinOp::Or) {
                // Preserve short-circuit semantics: don't hoist side-effecting block preludes out of RHS!
                return Ok(SirExpr::Binary {
                    op,
                    lhs,
                    rhs,
                    lhs_iv,
                    rhs_iv,
                });
            }
            ac.push_bounded(path, WpStep::L)?;
            let nl = inline_in_expr_budgeted(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
                ac,
            )?;
            path.pop();
            ac.push_bounded(path, WpStep::R)?;
            let nr = inline_in_expr_budgeted(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
                ac,
            )?;
            path.pop();
            SirExpr::Binary {
                op,
                lhs: wp_box(ac, nl)?,
                rhs: wp_box(ac, nr)?,
                lhs_iv,
                rhs_iv,
            }
        }
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => {
            ac.push_bounded(path, WpStep::L)?;
            let nl = inline_in_expr_budgeted(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
                ac,
            )?;
            path.pop();
            ac.push_bounded(path, WpStep::R)?;
            let nr = inline_in_expr_budgeted(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
                ac,
            )?;
            path.pop();
            SirExpr::FloatBin {
                op,
                lhs: wp_box(ac, nl)?,
                rhs: wp_box(ac, nr)?,
                fast_math,
            }
        }
        SirExpr::Unary { op, expr: a } => {
            ac.push_bounded(path, WpStep::Unary)?;
            let ne = inline_in_expr_budgeted(
                *a,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
                ac,
            )?;
            path.pop();
            SirExpr::Unary {
                op,
                expr: wp_box(ac, ne)?,
            }
        }
        SirExpr::StdCall { func, args } => {
            let arg_count = args.len();
            let mut new_args: Vec<SirExpr> = Vec::new();
            ac.reserve_vec(&mut new_args, arg_count)?;
            for (i, a) in args.into_iter().enumerate() {
                ac.push_bounded(path, WpStep::StdCallArg(i))?;
                let na = inline_in_expr_budgeted(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                    ac,
                )?;
                path.pop();
                ac.push_bounded(&mut new_args, na)?;
            }
            SirExpr::StdCall {
                func,
                args: new_args,
            }
        }
        other => other,
    };
    Ok(out)
}

fn wp_gate_events(
    template: &WpTemplate,
    mut cur_roots: Vec<(WpRoot, SirExpr)>,
    prelude: &[SirStmt],
    events: &[WpEvent],
    caller_locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut prefix: Vec<SirStmt> = Vec::new();
    for ev in events {
        let Some(cur_root) = cur_roots
            .iter()
            .find(|(r, _)| *r == ev.root)
            .map(|(_, e)| e.clone())
        else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let Some(after_root) = wp_apply_substitution(&cur_root, &ev.path, &ev.substituted) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let Some(before_stmt) = wp_rebuild(template, &cur_roots) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let mut next_roots = cur_roots.clone();
        next_roots
            .iter_mut()
            .find(|(r, _)| *r == ev.root)
            .unwrap()
            .1 = after_root;
        let Some(after_stmt) = wp_rebuild(template, &next_roots) else {
            caller_locals.truncate(ev.locals_base);
            break;
        };
        let mut after: Vec<SirStmt> = prelude[ev.seg_start..ev.seg_end].to_vec();
        after.push(after_stmt);
        let witness = crate::trust::StmtWitness {
            rule: "inline_expansion".to_string(),
            before: vec![before_stmt],
            after,
            callee: Some(Box::new(ev.callee.clone())),
        };
        if crate::trust::admit_inline_expansion(&witness, func_ctx, report) {
            *count += 1;
            prefix.extend(prelude[ev.seg_start..ev.seg_end].iter().cloned());
            cur_roots = next_roots;
        } else {
            caller_locals.truncate(ev.locals_base);
            break;
        }
    }
    prefix.push(
        wp_rebuild(template, &cur_roots)
            .expect("wp_gate_events: template roots always present by construction"),
    );
    prefix
}

fn inline_in_stmts(
    stmts: Vec<SirStmt>,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize, Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    report: &mut SuperoptReport,
    func_ctx: &SirFunc,
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::Let { slot, init } => {
                let orig = init.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    init,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Let { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Assign { slot, val } => {
                let orig = val.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Assign { slot },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                let orig_idx = idx.clone();
                let orig_val = val.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    idx,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Idx,
                );
                let _ = inline_in_expr(
                    val,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Val,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::IndexAssign { base_slot },
                    vec![(WpRoot::Idx, orig_idx), (WpRoot::Val, orig_val)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Return(Some(e)) => {
                let orig = e.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Return,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::Expr(e) => {
                let orig = e.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    e,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::Expr,
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                // Bodies first: the rebuild template must carry the
                // final bodies when the cond window is checked.
                let then_body = inline_in_stmts(
                    then_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                );
                let else_body = inline_in_stmts(
                    else_body,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    report,
                    func_ctx,
                    count,
                );
                let orig = cond.clone();
                let mut prelude = Vec::new();
                let mut events = Vec::new();
                let mut path = Vec::new();
                let _ = inline_in_expr(
                    cond,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    &mut prelude,
                    &mut events,
                    &mut path,
                    WpRoot::Main,
                );
                out.extend(wp_gate_events(
                    &WpTemplate::IfCond {
                        then_body,
                        else_body,
                    },
                    vec![(WpRoot::Main, orig)],
                    &prelude,
                    &events,
                    caller_locals,
                    report,
                    func_ctx,
                    count,
                ));
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: inline_in_stmts(
                        body,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    ),
                    is_parallel,
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: inline_in_stmts(
                        body,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    ),
                });
            }
            SirStmt::CfgGraph { entry, blocks } => {
                // Slice 3 (audit finding 8): terminator events go
                // through the common inline gate (`wp_gate_events`,
                // Return-template witness) — same treatment as the
                // budgeted walker. Denied events stop the gate.
                let mut new_blocks = Vec::with_capacity(blocks.len());
                for b in blocks {
                    let mut pre_term = Vec::new();
                    let mut term_events: Vec<WpEvent> = Vec::new();
                    let mut term_path: Vec<WpStep> = Vec::new();
                    let new_term = match b.term {
                        SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => {
                            let orig_cond = cond.clone();
                            let locals_base0 = caller_locals.len();
                            let nc = inline_in_expr(
                                cond,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                            );
                            let final_cond = if term_events.is_empty() {
                                nc
                            } else {
                                let mut prefix = wp_gate_events(
                                    &WpTemplate::Return,
                                    vec![(WpRoot::Main, orig_cond.clone())],
                                    &pre_term,
                                    &term_events,
                                    caller_locals,
                                    report,
                                    func_ctx,
                                    count,
                                );
                                match prefix.pop() {
                                    Some(SirStmt::Return(Some(final_expr))) => {
                                        pre_term = prefix;
                                        final_expr
                                    }
                                    _ => {
                                        caller_locals.truncate(locals_base0);
                                        pre_term = Vec::new();
                                        orig_cond
                                    }
                                }
                            };
                            SirCfgTerm::Branch {
                                cond: final_cond,
                                then_bb,
                                else_bb,
                            }
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            let orig_e = e.clone();
                            let locals_base0 = caller_locals.len();
                            let ne = inline_in_expr(
                                e,
                                caller_name,
                                caller_locals,
                                expr_callees,
                                block_callees,
                                func_param_slots,
                                callee_snaps,
                                &mut pre_term,
                                &mut term_events,
                                &mut term_path,
                                WpRoot::Main,
                            );
                            let final_e = if term_events.is_empty() {
                                ne
                            } else {
                                let mut prefix = wp_gate_events(
                                    &WpTemplate::Return,
                                    vec![(WpRoot::Main, orig_e.clone())],
                                    &pre_term,
                                    &term_events,
                                    caller_locals,
                                    report,
                                    func_ctx,
                                    count,
                                );
                                match prefix.pop() {
                                    Some(SirStmt::Return(Some(final_expr))) => {
                                        pre_term = prefix;
                                        final_expr
                                    }
                                    _ => {
                                        caller_locals.truncate(locals_base0);
                                        pre_term = Vec::new();
                                        orig_e
                                    }
                                }
                            };
                            SirCfgTerm::Return(Some(final_e))
                        }
                        other_t => other_t,
                    };
                    let mut new_stmts = inline_in_stmts(
                        b.stmts,
                        caller_name,
                        caller_locals,
                        expr_callees,
                        block_callees,
                        func_param_slots,
                        callee_snaps,
                        report,
                        func_ctx,
                        count,
                    );
                    new_stmts.append(&mut pre_term);
                    new_blocks.push(SirCfgBlock {
                        id: b.id,
                        stmts: new_stmts,
                        term: new_term,
                    });
                }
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

#[allow(clippy::too_many_arguments)]
fn inline_in_expr(
    expr: SirExpr,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    expr_callees: &HashMap<String, (Vec<(usize, Type)>, SirExpr)>,
    block_callees: &HashMap<String, (Vec<(usize, LocalSlot)>, Vec<(usize, SirExpr)>, SirExpr)>,
    func_param_slots: &HashMap<String, Vec<usize>>,
    callee_snaps: &HashMap<String, SirFunc>,
    prelude: &mut Vec<SirStmt>,
    events: &mut Vec<WpEvent>,
    path: &mut Vec<WpStep>,
    root: WpRoot,
) -> SirExpr {
    match expr {
        SirExpr::Call { func_name, args } if func_name != caller_name => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(WpStep::CallArg(i));
                let na = inline_in_expr(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                );
                path.pop();
                new_args.push(na);
            }
            let args = new_args;

            if let Some((pslots, body_e)) = expr_callees.get(&func_name) {
                if pslots.len() == args.len() {
                    if let Some(snap) = callee_snaps.get(&func_name).cloned() {
                        let locals_base = caller_locals.len();
                        let seg_start = prelude.len();
                        // Bind non-trivial arguments to fresh caller temporaries so each arg evaluates once!
                        let mut subst: HashMap<usize, SirExpr> = HashMap::new();
                        for ((ps, param_ty), arg_e) in pslots.iter().zip(args.into_iter()) {
                            if matches!(
                                arg_e,
                                SirExpr::Int(_)
                                    | SirExpr::Bool(_)
                                    | SirExpr::FloatBits(_)
                                    | SirExpr::Var(_)
                            ) {
                                subst.insert(*ps, arg_e);
                            } else {
                                let tmp = caller_locals.len();
                                caller_locals.push(LocalSlot {
                                    name: format!("__inl_arg_{tmp}"),
                                    ty: param_ty.clone(),
                                    qword_count: 1,
                                });
                                prelude.push(SirStmt::Let {
                                    slot: tmp,
                                    init: arg_e,
                                });
                                subst.insert(*ps, SirExpr::Var(tmp));
                            }
                        }
                        let substituted = subst_slots_expr(body_e.clone(), &subst);
                        events.push(WpEvent {
                            root,
                            path: path.clone(),
                            callee: snap,
                            seg_start,
                            seg_end: prelude.len(),
                            locals_base,
                            substituted: substituted.clone(),
                        });
                        return substituted;
                    }
                }
            }

            if let Some((callee_locals, lets, ret_e)) = block_callees.get(&func_name) {
                if let Some(pslots) = func_param_slots.get(&func_name) {
                    if pslots.len() == args.len() {
                        if let Some(snap) = callee_snaps.get(&func_name).cloned() {
                            let locals_base = caller_locals.len();
                            let seg_start = prelude.len();
                            let mut slot_map: HashMap<usize, SirExpr> = HashMap::new();
                            for (&ps, arg_e) in pslots.iter().zip(args.into_iter()) {
                                if matches!(
                                    arg_e,
                                    SirExpr::Int(_)
                                        | SirExpr::Bool(_)
                                        | SirExpr::FloatBits(_)
                                        | SirExpr::Var(_)
                                ) {
                                    slot_map.insert(ps, arg_e);
                                } else {
                                    let tmp = caller_locals.len();
                                    let ty = callee_locals
                                        .get(ps)
                                        .map(|(_, l)| l.ty.clone())
                                        .unwrap_or_else(crate::ast::Type::int);
                                    caller_locals.push(LocalSlot {
                                        name: format!("__inl_p_{tmp}"),
                                        ty,
                                        qword_count: 1,
                                    });
                                    prelude.push(SirStmt::Let {
                                        slot: tmp,
                                        init: arg_e,
                                    });
                                    slot_map.insert(ps, SirExpr::Var(tmp));
                                }
                            }
                            for (old_slot, init_e) in lets {
                                let mapped_init = subst_slots_expr(init_e.clone(), &slot_map);
                                let new_slot = caller_locals.len();
                                let ty = callee_locals
                                    .get(*old_slot)
                                    .map(|(_, l)| l.ty.clone())
                                    .unwrap_or_else(crate::ast::Type::int);
                                caller_locals.push(LocalSlot {
                                    name: format!("__inl_l_{new_slot}"),
                                    ty,
                                    qword_count: 1,
                                });
                                prelude.push(SirStmt::Let {
                                    slot: new_slot,
                                    init: mapped_init,
                                });
                                slot_map.insert(*old_slot, SirExpr::Var(new_slot));
                            }
                            let substituted = subst_slots_expr(ret_e.clone(), &slot_map);
                            events.push(WpEvent {
                                root,
                                path: path.clone(),
                                callee: snap,
                                seg_start,
                                seg_end: prelude.len(),
                                locals_base,
                                substituted: substituted.clone(),
                            });
                            return substituted;
                        }
                    }
                }
            }

            SirExpr::Call { func_name, args }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            if matches!(op, crate::ast::BinOp::And | crate::ast::BinOp::Or) {
                // Preserve short-circuit semantics: don't hoist side-effecting block preludes out of RHS!
                return SirExpr::Binary {
                    op,
                    lhs,
                    rhs,
                    lhs_iv,
                    rhs_iv,
                };
            }
            path.push(WpStep::L);
            let nl = inline_in_expr(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            path.push(WpStep::R);
            let nr = inline_in_expr(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::Binary {
                op,
                lhs: Box::new(nl),
                rhs: Box::new(nr),
                lhs_iv,
                rhs_iv,
            }
        }
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => {
            path.push(WpStep::L);
            let nl = inline_in_expr(
                *lhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            path.push(WpStep::R);
            let nr = inline_in_expr(
                *rhs,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::FloatBin {
                op,
                lhs: Box::new(nl),
                rhs: Box::new(nr),
                fast_math,
            }
        }
        SirExpr::Unary { op, expr: a } => {
            path.push(WpStep::Unary);
            let ne = inline_in_expr(
                *a,
                caller_name,
                caller_locals,
                expr_callees,
                block_callees,
                func_param_slots,
                callee_snaps,
                prelude,
                events,
                path,
                root,
            );
            path.pop();
            SirExpr::Unary {
                op,
                expr: Box::new(ne),
            }
        }
        SirExpr::StdCall { func, args } => {
            let mut new_args: Vec<SirExpr> = Vec::with_capacity(args.len());
            for (i, a) in args.into_iter().enumerate() {
                path.push(WpStep::StdCallArg(i));
                let na = inline_in_expr(
                    a,
                    caller_name,
                    caller_locals,
                    expr_callees,
                    block_callees,
                    func_param_slots,
                    callee_snaps,
                    prelude,
                    events,
                    path,
                    root,
                );
                path.pop();
                new_args.push(na);
            }
            SirExpr::StdCall {
                func,
                args: new_args,
            }
        }
        other => other,
    }
}

fn subst_slots_expr(expr: SirExpr, map: &HashMap<usize, SirExpr>) -> SirExpr {
    match expr {
        SirExpr::Var(s) => map.get(&s).cloned().unwrap_or(SirExpr::Var(s)),
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op,
            expr: Box::new(subst_slots_expr(*a, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op,
            lhs: Box::new(subst_slots_expr(*lhs, map)),
            rhs: Box::new(subst_slots_expr(*rhs, map)),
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
            lhs: Box::new(subst_slots_expr(*lhs, map)),
            rhs: Box::new(subst_slots_expr(*rhs, map)),
            fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(subst_slots_expr(*a, map)),
            b: Box::new(subst_slots_expr(*b, map)),
            c: Box::new(subst_slots_expr(*c, map)),
        },
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(subst_slots_expr(*a, map))),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(subst_slots_expr(*a, map)),
            Box::new(subst_slots_expr(*b, map)),
            Box::new(subst_slots_expr(*c, map)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(subst_slots_expr(*cond, map)),
            then_val: Box::new(subst_slots_expr(*then_val, map)),
            else_val: Box::new(subst_slots_expr(*else_val, map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.map(|b| Box::new(subst_slots_expr(*b, map))),
            index: Box::new(subst_slots_expr(*index, map)),
            scale,
            disp,
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name,
            args: args.into_iter().map(|a| subst_slots_expr(a, map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func,
            args: args.into_iter().map(|a| subst_slots_expr(a, map)).collect(),
        },
        other => other,
    }
}

fn is_speculatable_select_arm(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => is_speculatable_select_arm(a),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            if matches!(
                op,
                crate::ast::BinOp::Div | crate::ast::BinOp::Rem | crate::ast::BinOp::SafeDiv
            ) && !matches!(rhs.as_ref(), SirExpr::Int(k) if *k != 0)
            {
                return false;
            }
            is_speculatable_select_arm(lhs) && is_speculatable_select_arm(rhs)
        }
        SirExpr::AndNot(a, b)
        | SirExpr::Min(a, b)
        | SirExpr::Max(a, b)
        | SirExpr::Rotl(a, b)
        | SirExpr::Rotr(a, b) => is_speculatable_select_arm(a) && is_speculatable_select_arm(b),
        SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            is_speculatable_select_arm(a)
                && is_speculatable_select_arm(b)
                && is_speculatable_select_arm(c)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| is_speculatable_select_arm(b))
                && is_speculatable_select_arm(index)
        }
        _ => false,
    }
}

fn expr_cost_nodes(e: &SirExpr) -> usize {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::Var(_) => 1,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => 1 + expr_cost_nodes(a),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => 1 + expr_cost_nodes(lhs) + expr_cost_nodes(rhs),
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => 1 + expr_cost_nodes(a) + expr_cost_nodes(b) + expr_cost_nodes(c),
        SirExpr::Lea { base, index, .. } => {
            1 + base.as_ref().map_or(0, |b| expr_cost_nodes(b)) + expr_cost_nodes(index)
        }
        _ => 100, // Don't inline complex arrays/syscalls/par_for expressions blindly
    }
}

fn has_tail_self(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::TailCallSelf { .. } => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => has_tail_self(then_body) || has_tail_self(else_body),
        _ => false,
    })
}

fn stmts_call_func(stmts: &[SirStmt], target: &str) -> bool {
    let mut set = HashSet::new();
    collect_callees_stmts(stmts, &mut set);
    set.contains(target)
}

fn wp_funcs_span(funcs: &[SirFunc]) -> Span {
    funcs.first().map(|f| f.span).unwrap_or_default()
}

fn compute_reachable_funcs_budgeted(
    funcs: &[SirFunc],
    root: &str,
    ac: &mut WpAccounting<'_>,
) -> Result<HashSet<String>, BudgetError> {
    ac.work(funcs.len())?;
    let mut map = HashMap::new();
    ac.reserve_map(&mut map, funcs.len())?;
    for f in funcs {
        map.insert(f.name.as_str(), f);
    }

    let mut visited = HashSet::new();
    let mut stack = Vec::new();
    ac.reserve_set(&mut visited, 1)?;
    ac.reserve_vec(&mut stack, 1)?;
    ac.charge_string_clone(root)?;
    stack.push(root.to_string());

    while let Some(cur) = stack.pop() {
        ac.work(1)?;
        if visited.contains(&cur) {
            continue;
        }
        // Charge both the set slot and the owned root/callee name before the
        // clone.  A duplicate is skipped without manufacturing another name.
        ac.reserve_set(&mut visited, 1)?;
        ac.charge_string_clone(&cur)?;
        visited.insert(cur.clone());
        if let Some(f) = map.get(cur.as_str()) {
            let mut callees = HashSet::new();
            collect_callees_stmts_for_accounting(&f.body, &mut callees, ac)?;
            for c in callees {
                ac.work(1)?;
                if !visited.contains(&c) {
                    // `c` is moved, not cloned, into the worklist.
                    ac.reserve_vec(&mut stack, 1)?;
                    stack.push(c);
                }
            }
        }
    }
    if let Some(budget) = ac.budget {
        budget.ensure_ok()?;
    }
    Ok(visited)
}

/// Compatibility entry point for the existing unbounded callers.  New
/// invocation-composed code must use `compute_reachable_funcs_with_budget` so
/// every repeated scan shares the outer budget.
pub(crate) fn compute_reachable_funcs(funcs: &[SirFunc], root: &str) -> HashSet<String> {
    let map: HashMap<&str, &SirFunc> = funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut visited = HashSet::new();
    let mut stack = vec![root.to_string()];
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(f) = map.get(cur.as_str()) {
            let mut callees = HashSet::new();
            collect_callees_stmts(&f.body, &mut callees);
            for c in callees {
                if !visited.contains(&c) {
                    stack.push(c);
                }
            }
        }
    }
    visited
}

/// Budgeted reachability.  The map, worklist, visited set, callee sets, name
/// clones, recursive statement/expression walks, and nesting are all charged
/// against the supplied invocation budget.  No partial set is returned on
/// exhaustion.
pub fn compute_reachable_funcs_with_budget(
    funcs: &[SirFunc],
    root: &str,
    budget: &InvocationBudget,
) -> Result<HashSet<String>, Diagnostic> {
    let mut ac = WpAccounting::new(Some(budget), wp_funcs_span(funcs));
    compute_reachable_funcs_budgeted(funcs, root, &mut ac).map_err(|error| ac.resource(error))
}

/// Backend emit set for partial targets: preserve all user-visible function
/// symbols (some are intentionally inspected by codegen tests/tools), plus all
/// generated std bodies they call. Unreachable generated catalog declarations
/// are omitted so their unrelated ABI requirements do not widen target gates.
fn backend_emit_functions_budgeted(
    funcs: &[SirFunc],
    ac: &mut WpAccounting<'_>,
) -> Result<HashSet<String>, BudgetError> {
    let mut emitted = HashSet::new();
    for root in funcs
        .iter()
        .filter(|func| !func.name.starts_with("__std_"))
        .map(|func| func.name.as_str())
    {
        ac.work(1)?;
        let reachable = compute_reachable_funcs_budgeted(funcs, root, ac)?;
        ac.work(reachable.len())?;
        ac.reserve_set(&mut emitted, reachable.len())?;
        // The reachable set is consumed, so extending moves its owned names;
        // only the destination set slots need a separate reservation.
        emitted.extend(reachable);
    }
    if let Some(budget) = ac.budget {
        budget.ensure_ok()?;
    }
    Ok(emitted)
}

pub(crate) fn backend_emit_functions(funcs: &[SirFunc]) -> HashSet<String> {
    let mut emitted = HashSet::new();
    for root in funcs
        .iter()
        .filter(|func| !func.name.starts_with("__std_"))
        .map(|func| func.name.as_str())
    {
        emitted.extend(compute_reachable_funcs(funcs, root));
    }
    emitted
}

/// Budgeted counterpart of `backend_emit_functions`.  Reachability is repeated
/// for every user-visible root against the same budget, never against a fresh
/// per-root allowance.
pub fn backend_emit_functions_with_budget(
    funcs: &[SirFunc],
    budget: &InvocationBudget,
) -> Result<HashSet<String>, Diagnostic> {
    let mut ac = WpAccounting::new(Some(budget), wp_funcs_span(funcs));
    backend_emit_functions_budgeted(funcs, &mut ac).map_err(|error| ac.resource(error))
}

fn collect_callees_expr_internal(
    e: &SirExpr,
    out: &mut HashSet<String>,
    ac: &mut WpAccounting<'_>,
) -> Result<(), BudgetError> {
    let _guard = ac.enter_node()?;
    // Keep the same traversal as `collect_callees_expr`; budgeting must not
    // change which SIR forms contribute to the legacy reachability set.
    match e {
        SirExpr::Call { func_name, args } => {
            ac.reserve_set(out, 1)?;
            ac.charge_string_clone(func_name)?;
            out.insert(func_name.clone());
            for arg in args {
                collect_callees_expr_internal(arg, out, ac)?;
            }
        }
        SirExpr::StdCall { args, .. } => {
            for arg in args {
                collect_callees_expr_internal(arg, out, ac)?;
            }
        }
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::Abs(expr) => collect_callees_expr_internal(expr, out, ac)?,
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_callees_expr_internal(lhs, out, ac)?;
            collect_callees_expr_internal(rhs, out, ac)?;
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_callees_expr_internal(a, out, ac)?;
            collect_callees_expr_internal(b, out, ac)?;
            collect_callees_expr_internal(c, out, ac)?;
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(base) = base {
                collect_callees_expr_internal(base, out, ac)?;
            }
            collect_callees_expr_internal(index, out, ac)?;
        }
        SirExpr::Index { idx, .. } => collect_callees_expr_internal(idx, out, ac)?,
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            collect_callees_expr_internal(idx, out, ac)?;
            collect_callees_expr_internal(fallback, out, ac)?;
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for elem in elems {
                collect_callees_expr_internal(elem, out, ac)?;
            }
        }
        SirExpr::ArrayRepeat { val, .. } => collect_callees_expr_internal(val, out, ac)?,
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_callees_expr_internal(start, out, ac)?;
            collect_callees_expr_internal(end, out, ac)?;
            collect_callees_expr_internal(init, out, ac)?;
            collect_callees_expr_internal(body_expr, out, ac)?;
        }
        _ => {}
    }
    Ok(())
}

fn collect_callees_stmts_internal(
    stmts: &[SirStmt],
    out: &mut HashSet<String>,
    ac: &mut WpAccounting<'_>,
) -> Result<(), BudgetError> {
    for stmt in stmts {
        let _guard = ac.enter_node()?;
        match stmt {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                collect_callees_expr_internal(init, out, ac)?
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                collect_callees_expr_internal(idx, out, ac)?;
                collect_callees_expr_internal(val, out, ac)?;
            }
            SirStmt::FieldAssign { val, .. } | SirStmt::Return(Some(val)) => {
                collect_callees_expr_internal(val, out, ac)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_callees_expr_internal(cond, out, ac)?;
                collect_callees_stmts_internal(then_body, out, ac)?;
                collect_callees_stmts_internal(else_body, out, ac)?;
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_callees_expr_internal(start, out, ac)?;
                collect_callees_expr_internal(end, out, ac)?;
                collect_callees_stmts_internal(body, out, ac)?;
            }
            SirStmt::While { cond, body } => {
                collect_callees_expr_internal(cond, out, ac)?;
                collect_callees_stmts_internal(body, out, ac)?;
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_callees_expr_internal(scrut, out, ac)?;
                for (_, body) in cases {
                    collect_callees_stmts_internal(body, out, ac)?;
                }
                collect_callees_stmts_internal(default_body, out, ac)?;
            }
            SirStmt::TailCallSelf { args } => {
                for arg in args {
                    collect_callees_expr_internal(arg, out, ac)?;
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    collect_callees_stmts_internal(&block.stmts, out, ac)?;
                    match &block.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            collect_callees_expr_internal(cond, out, ac)?
                        }
                        SirCfgTerm::Return(Some(expr)) => {
                            collect_callees_expr_internal(expr, out, ac)?
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_callees_stmts_for_accounting(
    stmts: &[SirStmt],
    out: &mut HashSet<String>,
    ac: &mut WpAccounting<'_>,
) -> Result<(), BudgetError> {
    if ac.budget.is_some() {
        collect_callees_stmts_internal(stmts, out, ac)
    } else {
        // Preserve the legacy collector's exact traversal and allocation
        // behavior for compatibility callers.  Only the budgeted path uses
        // the exhaustive counted iterator above.
        collect_callees_stmts(stmts, out);
        Ok(())
    }
}

fn collect_callees_expr(e: &SirExpr, out: &mut HashSet<String>) {
    match e {
        SirExpr::Call { func_name, args } => {
            out.insert(func_name.clone());
            for a in args {
                collect_callees_expr(a, out);
            }
        }
        SirExpr::StdCall { args, .. } => {
            for a in args {
                collect_callees_expr(a, out);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_callees_expr(a, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_callees_expr(lhs, out);
            collect_callees_expr(rhs, out);
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_callees_expr(a, out);
            collect_callees_expr(b, out);
            collect_callees_expr(c, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_callees_expr(b, out);
            }
            collect_callees_expr(index, out);
        }
        SirExpr::Index { idx, .. } => collect_callees_expr(idx, out),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            collect_callees_expr(idx, out);
            collect_callees_expr(fallback, out);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for el in elems {
                collect_callees_expr(el, out);
            }
        }
        SirExpr::ArrayRepeat { val, .. } => collect_callees_expr(val, out),
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_callees_expr(start, out);
            collect_callees_expr(end, out);
            collect_callees_expr(init, out);
            collect_callees_expr(body_expr, out);
        }
        _ => {}
    }
}

fn collect_callees_stmts(stmts: &[SirStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                collect_callees_expr(init, out);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                collect_callees_expr(idx, out);
                collect_callees_expr(val, out);
            }
            SirStmt::FieldAssign { val, .. } | SirStmt::Return(Some(val)) => {
                collect_callees_expr(val, out);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_callees_expr(cond, out);
                collect_callees_stmts(then_body, out);
                collect_callees_stmts(else_body, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_callees_expr(start, out);
                collect_callees_expr(end, out);
                collect_callees_stmts(body, out);
            }
            SirStmt::While { cond, body } => {
                collect_callees_expr(cond, out);
                collect_callees_stmts(body, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_callees_expr(scrut, out);
                for (_, cb) in cases {
                    collect_callees_stmts(cb, out);
                }
                collect_callees_stmts(default_body, out);
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_callees_expr(a, out);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_callees_stmts(&b.stmts, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => collect_callees_expr(cond, out),
                        SirCfgTerm::Return(Some(e)) => collect_callees_expr(e, out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn rewrite_call_targets(stmts: &mut [SirStmt], redirect: &HashMap<String, String>) {
    fn rw_e(e: &mut SirExpr, redirect: &HashMap<String, String>) {
        match e {
            SirExpr::Call { func_name, args } => {
                if let Some(canon) = redirect.get(func_name) {
                    *func_name = canon.clone();
                }
                for a in args {
                    rw_e(a, redirect);
                }
            }
            SirExpr::StdCall { args, .. } => {
                for a in args {
                    rw_e(a, redirect);
                }
            }
            SirExpr::Binary { lhs, rhs, .. } | SirExpr::FloatBin { lhs, rhs, .. } => {
                rw_e(lhs, redirect);
                rw_e(rhs, redirect);
            }
            SirExpr::Unary { expr: a, .. } => rw_e(a, redirect),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                rw_e(cond, redirect);
                rw_e(then_val, redirect);
                rw_e(else_val, redirect);
            }
            _ => {}
        }
    }
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                rw_e(init, redirect);
            }
            SirStmt::Return(Some(v)) => rw_e(v, redirect),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                rw_e(cond, redirect);
                rewrite_call_targets(then_body, redirect);
                rewrite_call_targets(else_body, redirect);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                rw_e(start, redirect);
                rw_e(end, redirect);
                rewrite_call_targets(body, redirect);
            }
            SirStmt::While { cond, body } => {
                rw_e(cond, redirect);
                rewrite_call_targets(body, redirect);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    rewrite_call_targets(&mut b.stmts, redirect);
                    match &mut b.term {
                        SirCfgTerm::Branch { cond, .. } => rw_e(cond, redirect),
                        SirCfgTerm::Return(Some(e)) => rw_e(e, redirect),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Zero-overhead `sret` ADT/Struct Call Inliner:
/// Inlines non-recursive functions returning nominal aggregates via `out<Schema>`,
/// rewriting checked `SretStore` into typed `FieldAssign` on exact backing storage
/// so `sroa_escape` scalarizes `Option[T]`, `Result[T, E]`, and generic structs to `0` memory operations!
fn run_sret_inliner(prog: &mut CompiledProgram, report: &mut SuperoptReport) {
    let mut sret_callees: HashMap<
        String,
        (
            Vec<(usize, crate::ast::Type)>,
            usize,
            Vec<LocalSlot>,
            Vec<SirStmt>,
            SirFunc,
        ),
    > = HashMap::new();

    for f in &prog.funcs {
        if f.name == "main" || f.body.len() > 28 {
            continue;
        }
        let Some((pname, _, sret_slot)) = f.params.last() else {
            continue;
        };
        if pname != "__sret" {
            continue;
        }
        if stmts_call_func(&f.body, &f.name) {
            continue;
        }
        let Some(norm_body) = normalize_sret_body(&f.body) else {
            continue;
        };
        let regular_params: Vec<(usize, crate::ast::Type)> = f.params[..f.params.len() - 1]
            .iter()
            .map(|(_, ty, ps)| (*ps, ty.clone()))
            .collect();
        let mut snap = f.clone();
        snap.body = norm_body.clone();
        sret_callees.insert(
            f.name.clone(),
            (regular_params, *sret_slot, f.locals.clone(), norm_body, snap),
        );
    }

    if sret_callees.is_empty() {
        return;
    }

    // Iterate 2 rounds so nested `sret` chains (`a()? -> b()?`) flatten completely!
    for _round in 0..2 {
        let mut any_round = false;
        for idx in 0..prog.funcs.len() {
            let fname = prog.funcs[idx].name.clone();
            let body = std::mem::take(&mut prog.funcs[idx].body);
            let mut inlined_here = 0usize;
            let new_body = inline_sret_in_stmts(
                body,
                &fname,
                &mut prog.funcs[idx].locals,
                &sret_callees,
                report,
                &mut inlined_here,
            );
            prog.funcs[idx].body = new_body;
            if inlined_here > 0 {
                any_round = true;
                report.whole_prog_inlined += inlined_here;
                report.estimated_cycles_saved += (inlined_here as u64) * 24;
                // Update `sret_callees` entry if `fname` itself is an `sret` callee!
                if sret_callees.contains_key(&fname) {
                    if let Some(norm) = normalize_sret_body(&prog.funcs[idx].body) {
                        if prog.funcs[idx].body.len() <= 32 {
                            let regular_params: Vec<(usize, crate::ast::Type)> = prog.funcs[idx]
                                .params[..prog.funcs[idx].params.len() - 1]
                                .iter()
                                .map(|(_, ty, ps)| (*ps, ty.clone()))
                                .collect();
                            let sret_slot = prog.funcs[idx].params.last().unwrap().2;
                            let mut snap = prog.funcs[idx].clone();
                            snap.body = norm.clone();
                            sret_callees.insert(
                                fname,
                                (
                                    regular_params,
                                    sret_slot,
                                    prog.funcs[idx].locals.clone(),
                                    norm,
                                    snap,
                                ),
                            );
                        }
                    }
                }
            }
        }
        if !any_round {
            break;
        }
    }
}

fn sret_stmts_all_return(stmts: &[SirStmt]) -> bool {
    match stmts.last() {
        Some(SirStmt::Return(_)) => true,
        Some(SirStmt::If {
            then_body,
            else_body,
            ..
        }) => {
            !else_body.is_empty()
                && sret_stmts_all_return(then_body)
                && sret_stmts_all_return(else_body)
        }
        Some(SirStmt::Switch {
            cases,
            default_body,
            ..
        }) => {
            !default_body.is_empty()
                && cases.iter().all(|(_, b)| sret_stmts_all_return(b))
                && sret_stmts_all_return(default_body)
        }
        _ => false,
    }
}

fn sret_has_any_return(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Return(_) => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => sret_has_any_return(then_body) || sret_has_any_return(else_body),
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => cases.iter().any(|(_, b)| sret_has_any_return(b)) || sret_has_any_return(default_body),
        SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => sret_has_any_return(body),
        _ => false,
    })
}

fn normalize_sret_body(stmts: &[SirStmt]) -> Option<Vec<SirStmt>> {
    let mut out = Vec::new();
    for (i, st) in stmts.iter().enumerate() {
        match st {
            SirStmt::While { .. }
            | SirStmt::ForRange { .. }
            | SirStmt::CfgGraph { .. }
            | SirStmt::TailCallSelf { .. } => return None,
            SirStmt::Return(_) => {
                if i + 1 == stmts.len() {
                    return Some(out);
                }
                return None;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                if else_body.is_empty() && sret_stmts_all_return(then_body) {
                    let nt = normalize_sret_body(then_body)?;
                    let ne = normalize_sret_body(&stmts[(i + 1)..])?;
                    out.push(SirStmt::If {
                        cond: cond.clone(),
                        then_body: nt,
                        else_body: ne,
                    });
                    return Some(out);
                } else if i + 1 == stmts.len()
                    && !else_body.is_empty()
                    && sret_stmts_all_return(then_body)
                    && sret_stmts_all_return(else_body)
                {
                    let nt = normalize_sret_body(then_body)?;
                    let ne = normalize_sret_body(else_body)?;
                    out.push(SirStmt::If {
                        cond: cond.clone(),
                        then_body: nt,
                        else_body: ne,
                    });
                    return Some(out);
                } else if !sret_has_any_return(then_body) && !sret_has_any_return(else_body) {
                    out.push(st.clone());
                } else {
                    return None;
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                if i + 1 == stmts.len()
                    && cases.iter().all(|(_, b)| sret_stmts_all_return(b))
                    && (default_body.is_empty() || sret_stmts_all_return(default_body))
                {
                    let mut nc = Vec::with_capacity(cases.len());
                    for (vs, b) in cases {
                        nc.push((vs.clone(), normalize_sret_body(b)?));
                    }
                    let nd = if default_body.is_empty() {
                        Vec::new()
                    } else {
                        normalize_sret_body(default_body)?
                    };
                    out.push(SirStmt::Switch {
                        scrut: scrut.clone(),
                        cases: nc,
                        default_body: nd,
                    });
                    return Some(out);
                } else if cases.iter().all(|(_, b)| !sret_has_any_return(b))
                    && !sret_has_any_return(default_body)
                {
                    out.push(st.clone());
                } else {
                    return None;
                }
            }
            other => {
                if sret_has_any_return(std::slice::from_ref(other)) {
                    return None;
                }
                out.push(other.clone());
            }
        }
    }
    Some(out)
}

fn inline_sret_in_stmts(
    stmts: Vec<SirStmt>,
    caller_name: &str,
    caller_locals: &mut Vec<LocalSlot>,
    sret_callees: &HashMap<
        String,
        (
            Vec<(usize, crate::ast::Type)>,
            usize,
            Vec<LocalSlot>,
            Vec<SirStmt>,
            SirFunc,
        ),
    >,
    report: &mut SuperoptReport, // slice 3: common policy gate
    count: &mut usize,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Expr(SirExpr::Call {
                ref func_name,
                ref args,
            }) if func_name != caller_name && sret_callees.contains_key(func_name) => {
                let (reg_params, callee_sret_slot, callee_locals, norm_body, snapshot) =
                    &sret_callees[func_name];
                if args.len() == reg_params.len() + 1 {
                    if let Some(SirExpr::StdCall {
                        func: crate::stdlib::StdFn::SretBorrow,
                        args: sargs,
                    }) = args.last()
                    {
                        if let Some(SirExpr::Var(caller_arr_slot)) = sargs.first() {
                            // Simulate the site allocation (fresh slots
                            // from caller_locals.len(), locals order
                            // skipping the sret slot) and build the
                            // expansion segment without mutating
                            // caller_locals, so a Certified deny
                            // leaves no residue (slice 3, audit
                            // finding 8: common policy gate; the
                            // checker re-derives envelope, bindings,
                            // fresh allocation and the remap).
                            let base = caller_locals.len();
                            let mut slot_map: HashMap<usize, usize> = HashMap::new();
                            {
                                let mut rank = 0usize;
                                for old_idx in 0..callee_locals.len() {
                                    if old_idx == *callee_sret_slot {
                                        continue;
                                    }
                                    slot_map.insert(old_idx, base + rank);
                                    rank += 1;
                                }
                            }
                            let mut segment: Vec<SirStmt> = Vec::new();
                            for ((old_ps, _), arg_expr) in
                                reg_params.iter().zip(args[..reg_params.len()].iter())
                            {
                                let new_ps = slot_map[old_ps];
                                segment.push(SirStmt::Let {
                                    slot: new_ps,
                                    init: arg_expr.clone(),
                                });
                            }
                            segment.extend(remap_sret_body(
                                norm_body,
                                &slot_map,
                                *callee_sret_slot,
                                *caller_arr_slot,
                            ));
                            let func_ctx = SirFunc {
                                name: caller_name.to_string(),
                                params: Vec::new(),
                                ret_ty: crate::ast::Type::Void,
                                is_pure: false,
                                is_async: false,
                                locals: caller_locals.clone(),
                                body: Vec::new(),
                                span: Span::default(),
                            };
                            let witness = crate::trust::StmtWitness {
                                rule: "sret_inline_expansion".to_string(),
                                before: vec![st.clone()],
                                after: segment.clone(),
                                callee: Some(Box::new(snapshot.clone())),
                            };
                            if crate::trust::admit_sret_inline_expansion(&witness, &func_ctx, report) {
                                for (old_idx, loc) in callee_locals.iter().enumerate() {
                                    if old_idx == *callee_sret_slot {
                                        continue;
                                    }
                                    caller_locals.push(LocalSlot {
                                        name: format!("__inl_{}_{}", func_name, loc.name),
                                        ty: loc.ty.clone(),
                                        qword_count: loc.qword_count,
                                    });
                                }
                                out.extend(segment);
                                *count += 1;
                                continue;
                            }
                            continue;
                        }
                    }
                }
                out.push(st);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: inline_sret_in_stmts(
                    then_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    report,
                    count,
                ),
                else_body: inline_sret_in_stmts(
                    else_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    report,
                    count,
                ),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut,
                cases: cases
                    .into_iter()
                    .map(|(vs, b)| {
                        (
                            vs,
                            inline_sret_in_stmts(
                                b,
                                caller_name,
                                caller_locals,
                                sret_callees,
                                report,
                                count,
                            ),
                        )
                    })
                    .collect(),
                default_body: inline_sret_in_stmts(
                    default_body,
                    caller_name,
                    caller_locals,
                    sret_callees,
                    report,
                    count,
                ),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: inline_sret_in_stmts(body, caller_name, caller_locals, sret_callees, report, count),
            }),
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body: inline_sret_in_stmts(body, caller_name, caller_locals, sret_callees, report, count),
                is_parallel,
            }),
            other => out.push(other),
        }
    }
    out
}

fn remap_sret_expr(e: &SirExpr, slot_map: &HashMap<usize, usize>) -> SirExpr {
    let map_s = |s: usize| -> usize { slot_map.get(&s).copied().unwrap_or(s) };
    match e {
        SirExpr::Var(s) => SirExpr::Var(map_s(*s)),
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot: map_s(*base_slot),
            idx: Box::new(remap_sret_expr(idx, slot_map)),
            elem_size: *elem_size,
        },
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => SirExpr::SafeGetOr {
            base_slot: map_s(*base_slot),
            len: *len,
            idx: Box::new(remap_sret_expr(idx, slot_map)),
            fallback: Box::new(remap_sret_expr(fallback, slot_map)),
        },
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => SirExpr::FieldLoad {
            base_slot: map_s(*base_slot),
            offset_slots: *offset_slots,
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot: map_s(*slot),
            elems: elems.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot: map_s(*slot),
            val: Box::new(remap_sret_expr(val, slot_map)),
            len: *len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot: map_s(*slot),
            fields: fields
                .iter()
                .map(|x| remap_sret_expr(x, slot_map))
                .collect(),
        },
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op: *op,
            expr: Box::new(remap_sret_expr(a, slot_map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(remap_sret_expr(lhs, slot_map)),
            rhs: Box::new(remap_sret_expr(rhs, slot_map)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => SirExpr::FloatBin {
            op: *op,
            lhs: Box::new(remap_sret_expr(lhs, slot_map)),
            rhs: Box::new(remap_sret_expr(rhs, slot_map)),
            fast_math: *fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(remap_sret_expr(a, slot_map)),
            b: Box::new(remap_sret_expr(b, slot_map)),
            c: Box::new(remap_sret_expr(c, slot_map)),
        },
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(remap_sret_expr(cond, slot_map)),
            then_val: Box::new(remap_sret_expr(then_val, slot_map)),
            else_val: Box::new(remap_sret_expr(else_val, slot_map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base
                .as_ref()
                .map(|b| Box::new(remap_sret_expr(b, slot_map))),
            index: Box::new(remap_sret_expr(index, slot_map)),
            scale: *scale,
            disp: *disp,
        },
        SirExpr::Popcnt(a) => SirExpr::Popcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Tzcnt(a) => SirExpr::Tzcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Lzcnt(a) => SirExpr::Lzcnt(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Bswap(a) => SirExpr::Bswap(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Blsr(a) => SirExpr::Blsr(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Blsi(a) => SirExpr::Blsi(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Abs(a) => SirExpr::Abs(Box::new(remap_sret_expr(a, slot_map))),
        SirExpr::Rotl(a, b) => SirExpr::Rotl(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Rotr(a, b) => SirExpr::Rotr(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::AndNot(a, b) => SirExpr::AndNot(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Min(a, b) => SirExpr::Min(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Max(a, b) => SirExpr::Max(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
        ),
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(remap_sret_expr(a, slot_map)),
            Box::new(remap_sret_expr(b, slot_map)),
            Box::new(remap_sret_expr(c, slot_map)),
        ),
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func: *func,
            args: args.iter().map(|x| remap_sret_expr(x, slot_map)).collect(),
        },
        other => other.clone(),
    }
}

fn remap_sret_body(
    stmts: &[SirStmt],
    slot_map: &HashMap<usize, usize>,
    callee_sret_slot: usize,
    caller_arr_slot: usize,
) -> Vec<SirStmt> {
    let map_s = |s: usize| -> usize { slot_map.get(&s).copied().unwrap_or(s) };
    let mut out = Vec::with_capacity(stmts.len());
    for st in stmts {
        match st {
            SirStmt::Expr(SirExpr::StdCall {
                func: crate::stdlib::StdFn::SretStore { field },
                args,
            }) if args.len() == 2 && args[0] == SirExpr::Var(callee_sret_slot) => {
                out.push(SirStmt::FieldAssign {
                    base_slot: caller_arr_slot,
                    offset_slots: *field,
                    val: remap_sret_expr(&args[1], slot_map),
                });
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: crate::stdlib::StdFn::SliceSet { .. },
                args,
            }) if args.len() == 3 && args[0] == SirExpr::Var(callee_sret_slot) => {
                out.push(SirStmt::IndexAssign {
                    base_slot: caller_arr_slot,
                    idx: remap_sret_expr(&args[1], slot_map),
                    val: remap_sret_expr(&args[2], slot_map),
                });
            }
            SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                slot: map_s(*slot),
                init: remap_sret_expr(init, slot_map),
            }),
            SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                slot: map_s(*slot),
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => out.push(SirStmt::FieldAssign {
                base_slot: map_s(*base_slot),
                offset_slots: *offset_slots,
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => out.push(SirStmt::IndexAssign {
                base_slot: map_s(*base_slot),
                idx: remap_sret_expr(idx, slot_map),
                val: remap_sret_expr(val, slot_map),
            }),
            SirStmt::Expr(e) => out.push(SirStmt::Expr(remap_sret_expr(e, slot_map))),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond: remap_sret_expr(cond, slot_map),
                then_body: remap_sret_body(then_body, slot_map, callee_sret_slot, caller_arr_slot),
                else_body: remap_sret_body(else_body, slot_map, callee_sret_slot, caller_arr_slot),
            }),
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => out.push(SirStmt::Switch {
                scrut: remap_sret_expr(scrut, slot_map),
                cases: cases
                    .iter()
                    .map(|(vs, b)| {
                        (
                            vs.clone(),
                            remap_sret_body(b, slot_map, callee_sret_slot, caller_arr_slot),
                        )
                    })
                    .collect(),
                default_body: remap_sret_body(
                    default_body,
                    slot_map,
                    callee_sret_slot,
                    caller_arr_slot,
                ),
            }),
            other => out.push(other.clone()),
        }
    }
    out
}

#[cfg(test)]
mod r24_budget_tests {
    use super::*;
    use crate::ast::UnaryOp;
    use crate::input_budgets::InvocationBudgetLimits;
    use crate::stdlib::StdFn;

    fn function(name: &str, body: Vec<SirStmt>) -> SirFunc {
        SirFunc {
            name: name.into(),
            params: vec![],
            ret_ty: Type::int(),
            is_pure: true,
            is_async: false,
            locals: vec![],
            body,
            span: Span::new(0, 1),
        }
    }

    fn program(funcs: Vec<SirFunc>) -> CompiledProgram {
        CompiledProgram {
            funcs,
            strings: vec![],
            structs: vec![],
            enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    fn call(name: &str, args: Vec<SirExpr>) -> SirExpr {
        SirExpr::Call {
            func_name: name.into(),
            args,
        }
    }

    fn call_graph() -> CompiledProgram {
        program(vec![
            function(
                "main",
                vec![SirStmt::Return(Some(call("a", vec![SirExpr::Int(1)])))],
            ),
            function(
                "a",
                vec![SirStmt::Return(Some(call("b", vec![SirExpr::Int(2)])))],
            ),
            function("b", vec![SirStmt::Return(Some(SirExpr::Int(0)))]),
        ])
    }

    fn limits_with(
        measured: &InvocationBudget,
        kind: &str,
        delta: isize,
    ) -> InvocationBudgetLimits {
        let snapshot = measured.snapshot();
        let mut limits = InvocationBudgetLimits::default();
        match kind {
            "nodes" => limits.ast_nodes = (snapshot.4 as isize + delta) as usize,
            "work" => limits.ctfe_work = (snapshot.6 as isize + delta) as usize,
            "allocation" => limits.allocation_bytes = (snapshot.7 as i128 + delta as i128) as u64,
            _ => unreachable!(),
        }
        limits
    }

    #[test]
    fn r24_reachability_and_emit_match_legacy() {
        let p = call_graph();
        let legacy = compute_reachable_funcs(&p.funcs, "main");
        let budget = InvocationBudget::new();
        let budgeted = compute_reachable_funcs_with_budget(&p.funcs, "main", &budget).unwrap();
        assert_eq!(legacy, budgeted);
        assert_eq!(
            backend_emit_functions(&p.funcs),
            backend_emit_functions_with_budget(&p.funcs, &budget).unwrap()
        );
        assert!(budget.failure().is_none());
    }

    #[test]
    fn r24_reachability_exact_node_work_and_allocation_boundaries() {
        let p = call_graph();
        for kind in ["nodes", "work", "allocation"] {
            let measured = InvocationBudget::new();
            compute_reachable_funcs_with_budget(&p.funcs, "main", &measured).unwrap();
            let snapshot = measured.snapshot();
            let exact = match kind {
                "nodes" => snapshot.4 as u128,
                "work" => snapshot.6 as u128,
                "allocation" => snapshot.7 as u128,
                _ => unreachable!(),
            };
            assert!(exact > 0, "{kind} fixture must exercise accounting");

            let exact_budget = InvocationBudget::with_limits(limits_with(&measured, kind, 0));
            compute_reachable_funcs_with_budget(&p.funcs, "main", &exact_budget).unwrap();

            let below = InvocationBudget::with_limits(limits_with(&measured, kind, -1));
            let error = compute_reachable_funcs_with_budget(&p.funcs, "main", &below)
                .expect_err("below-limit reachability must fail");
            assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
            assert!(below.failure().is_some());
        }
    }

    #[test]
    fn r24_depth_boundary_and_sticky_failure() {
        let depth = 3;
        let mut expr = SirExpr::Int(0);
        for _ in 0..depth {
            expr = SirExpr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
            };
        }
        let p = program(vec![function("main", vec![SirStmt::Return(Some(expr))])]);
        let mut limits = InvocationBudgetLimits::default();
        limits.nesting_depth = depth + 2; // statement, root expression, three unary nodes
        let exact = InvocationBudget::with_limits(limits);
        compute_reachable_funcs_with_budget(&p.funcs, "main", &exact).unwrap();

        let mut limits = InvocationBudgetLimits::default();
        limits.nesting_depth = depth + 1;
        let below = InvocationBudget::with_limits(limits);
        let first = compute_reachable_funcs_with_budget(&p.funcs, "main", &below)
            .expect_err("depth below the recursive walk must fail");
        assert_eq!(first.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        let second = compute_reachable_funcs_with_budget(&p.funcs, "main", &below)
            .expect_err("sticky failure must not be hidden by a new call");
        assert_eq!(second.code, first.code);
        assert_eq!(below.failure(), Some(below.failure().unwrap()));
    }

    #[test]
    fn r24_output_growth_uses_allocation_not_expanded_bytes() {
        let p = call_graph();
        let mut limits = InvocationBudgetLimits::default();
        limits.macro_output_bytes = 0;
        let budget = InvocationBudget::with_limits(limits);
        compute_reachable_funcs_with_budget(&p.funcs, "main", &budget).unwrap();
        assert!(budget.snapshot().7 > 0);
        assert_eq!(budget.snapshot().1, 0);

        let mut whole = optimization_fixture();
        let mut whole_report = SuperoptReport::default();
        let whole_budget = InvocationBudget::with_limits(limits);
        run_whole_program_opt_with_budget(&mut whole, &mut whole_report, &whole_budget)
            .expect("whole-program output growth must use the allocation budget");
        assert!(whole_budget.snapshot().7 > 0);
        assert_eq!(whole_budget.snapshot().1, 0);
    }

    fn optimization_fixture() -> CompiledProgram {
        let mut foo = function(
            "foo",
            vec![SirStmt::Return(Some(SirExpr::Binary {
                op: crate::ast::BinOp::Add,
                lhs: Box::new(SirExpr::Var(0)),
                rhs: Box::new(SirExpr::Int(1)),
                lhs_iv: crate::ast::Interval::full_i64(),
                rhs_iv: crate::ast::Interval::full_i64(),
            }))],
        );
        foo.params = vec![("p".into(), Type::int(), 0)];
        foo.locals = vec![LocalSlot {
            name: "p".into(),
            ty: Type::int(),
            qword_count: 1,
        }];
        program(vec![
            function(
                "main",
                vec![SirStmt::Return(Some(call("foo", vec![SirExpr::Int(4)])))],
            ),
            foo,
            function("unused", vec![SirStmt::Return(Some(SirExpr::Int(9)))]),
        ])
    }

    fn growing_window_fixture() -> CompiledProgram {
        let mut p = optimization_fixture();
        p.funcs[0].body = vec![SirStmt::Return(Some(call(
            "foo",
            vec![call("foo", vec![SirExpr::Int(4)])],
        )))];
        p
    }

    fn nested_callgraph_fixture() -> CompiledProgram {
        let add = |lhs, rhs| SirExpr::Binary {
            op: crate::ast::BinOp::Add,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            lhs_iv: crate::ast::Interval::full_i64(),
            rhs_iv: crate::ast::Interval::full_i64(),
        };
        let mut foo = function(
            "foo",
            vec![SirStmt::Return(Some(add(SirExpr::Var(0), SirExpr::Int(1))))],
        );
        foo.params = vec![("p".into(), Type::int(), 0)];
        foo.locals = vec![LocalSlot {
            name: "p".into(),
            ty: Type::int(),
            qword_count: 1,
        }];
        // `outer` is deliberately not registry-eligible: its first statement
        // is not a Let.  Both foo calls therefore remain as replay events in
        // one enclosing Return statement.
        let outer = function(
            "outer",
            vec![
                SirStmt::Expr(SirExpr::Int(0)),
                SirStmt::Return(Some(SirExpr::Int(0))),
            ],
        );
        let main = function(
            "main",
            vec![SirStmt::Return(Some(call(
                "outer",
                vec![
                    call("foo", vec![add(SirExpr::Int(7), SirExpr::Int(1))]),
                    call("foo", vec![add(SirExpr::Int(20), SirExpr::Int(2))]),
                ],
            )))],
        );
        program(vec![main, foo, outer])
    }

    fn block_callgraph_fixture() -> CompiledProgram {
        let add = |lhs, rhs| SirExpr::Binary {
            op: crate::ast::BinOp::Add,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            lhs_iv: crate::ast::Interval::full_i64(),
            rhs_iv: crate::ast::Interval::full_i64(),
        };
        let mut blk = function(
            "blk",
            vec![
                SirStmt::Let {
                    slot: 1,
                    init: add(SirExpr::Var(0), SirExpr::Int(1)),
                },
                SirStmt::Let {
                    slot: 2,
                    init: add(SirExpr::Var(1), SirExpr::Int(1)),
                },
                SirStmt::Return(Some(SirExpr::Var(2))),
            ],
        );
        blk.params = vec![("p".into(), Type::int(), 0)];
        blk.locals = (0..3)
            .map(|slot| LocalSlot {
                name: format!("l{slot}"),
                ty: Type::int(),
                qword_count: 1,
            })
            .collect();
        let main = function(
            "main",
            vec![SirStmt::Return(Some(call(
                "blk",
                vec![add(SirExpr::Int(3), SirExpr::Int(4))],
            )))],
        );
        let unused = function("unused", vec![SirStmt::Return(Some(SirExpr::Int(9)))]);
        program(vec![main, blk, unused])
    }

    fn cfg_terminator_fixture() -> CompiledProgram {
        let mut foo = function(
            "foo",
            vec![SirStmt::Return(Some(SirExpr::Binary {
                op: crate::ast::BinOp::Add,
                lhs: Box::new(SirExpr::Var(0)),
                rhs: Box::new(SirExpr::Int(1)),
                lhs_iv: crate::ast::Interval::full_i64(),
                rhs_iv: crate::ast::Interval::full_i64(),
            }))],
        );
        foo.params = vec![("p".into(), Type::int(), 0)];
        foo.locals = vec![LocalSlot {
            name: "p".into(),
            ty: Type::int(),
            qword_count: 1,
        }];
        let main = function(
            "main",
            vec![SirStmt::CfgGraph {
                entry: 0,
                blocks: vec![SirCfgBlock {
                    id: 0,
                    stmts: vec![],
                    term: SirCfgTerm::Return(Some(call("foo", vec![SirExpr::Int(4)]))),
                }],
            }],
        );
        let unused = function("unused", vec![SirStmt::Return(Some(SirExpr::Int(9)))]);
        program(vec![main, foo, unused])
    }

    fn s15_denial_fixture() -> CompiledProgram {
        let mut p = optimization_fixture();
        p.funcs[0].body = vec![SirStmt::Return(Some(call(
            "bar",
            vec![call("foo", vec![call("effect", vec![])])],
        )))];
        // These bodies are deliberately not inlineable: the inner foo call
        // is the only registered expansion in the fixture.
        p.funcs.push(function(
            "effect",
            vec![
                SirStmt::Expr(SirExpr::Int(1)),
                SirStmt::Return(Some(SirExpr::Int(1))),
            ],
        ));
        p.funcs.push(function(
            "bar",
            vec![
                SirStmt::Expr(SirExpr::Int(0)),
                SirStmt::Return(Some(SirExpr::Int(0))),
            ],
        ));
        p
    }

    fn assert_actual_work_boundary_rollback(
        fixture: fn() -> CompiledProgram,
        initial_report: SuperoptReport,
        require_inlining: bool,
    ) {
        let mut measured_program = fixture();
        let mut measured_report = initial_report.clone();
        let measured = InvocationBudget::new();
        run_whole_program_opt_with_budget(&mut measured_program, &mut measured_report, &measured)
            .unwrap();
        let work = measured.snapshot().6;
        assert!(work > 1, "fixture must exercise a nontrivial work charge");
        if require_inlining {
            assert!(measured_report.whole_prog_inlined > 0);
        }

        // The exact limit is sufficient; one less must fail at the final
        // work charge (the late reachability scan), after candidate rewrites.
        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = work;
        let exact = InvocationBudget::with_limits(limits);
        let mut exact_program = fixture();
        let mut exact_report = initial_report.clone();
        run_whole_program_opt_with_budget(&mut exact_program, &mut exact_report, &exact)
            .expect("the measured exact work limit must succeed");

        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = work - 1;
        let budget = InvocationBudget::with_limits(limits);
        let mut rejected = fixture();
        let mut rejected_report = initial_report;
        let before = format!("{:?}", rejected);
        let report_before = format!("{:?}", rejected_report);
        let error = run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
            .expect_err("one work unit below the complete transaction must fail");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(
            budget.failure().unwrap().kind,
            crate::input_budgets::BudgetErrorKind::CtfeWork
        );
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
        let first_snapshot = budget.snapshot();
        assert!(
            first_snapshot.6 < work,
            "a failed charge is not refunded or consumed"
        );
        let first_failure = budget.failure().unwrap();
        let second =
            run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
                .expect_err("the failed invocation budget must remain sticky");
        assert_eq!(second.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(budget.snapshot(), first_snapshot);
        assert_eq!(budget.failure(), Some(first_failure));
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
    }

    #[test]
    fn r24_s15_denial_rolls_back_without_refunding_work() {
        let mut legacy = s15_denial_fixture();
        let original_body = legacy.funcs[0].body.clone();
        let mut legacy_report = SuperoptReport::default();
        // Slice 3: denial rejects under Certified (fail-closed);
        // Legacy would admit-with-record and change the body.
        legacy_report.p7_policy = crate::trust::Policy::Certified;
        run_whole_program_opt(&mut legacy, &mut legacy_report);
        assert_eq!(legacy.funcs[0].body, original_body);
        assert_eq!(legacy_report.whole_prog_inlined, 0);

        let mut budgeted = s15_denial_fixture();
        let mut budgeted_report = SuperoptReport::default();
        budgeted_report.p7_policy = crate::trust::Policy::Certified;
        let success_budget = InvocationBudget::new();
        run_whole_program_opt_with_budget(&mut budgeted, &mut budgeted_report, &success_budget)
            .unwrap();
        assert_eq!(format!("{:?}", legacy), format!("{:?}", budgeted));
        assert_eq!(
            format!("{:?}", legacy_report),
            format!("{:?}", budgeted_report)
        );

        let mut initial_report = SuperoptReport::default();
        initial_report.p7_policy = crate::trust::Policy::Certified;
        initial_report.notes.push("preserve S15 note".into());
        assert_actual_work_boundary_rollback(s15_denial_fixture, initial_report, false);
    }

    #[test]
    fn r24_whole_program_budgeted_matches_legacy_and_rolls_back() {
        let mut legacy = optimization_fixture();
        let mut legacy_report = SuperoptReport::default();
        run_whole_program_opt(&mut legacy, &mut legacy_report);

        let mut budgeted = optimization_fixture();
        let mut budgeted_report = SuperoptReport::default();
        let budget = InvocationBudget::new();
        run_whole_program_opt_with_budget(&mut budgeted, &mut budgeted_report, &budget).unwrap();
        assert_eq!(format!("{:?}", legacy), format!("{:?}", budgeted));
        assert_eq!(
            format!("{:?}", legacy_report),
            format!("{:?}", budgeted_report)
        );

        let mut rejected = optimization_fixture();
        let mut rejected_report = SuperoptReport::default();
        rejected_report.notes.push("preserve me".into());
        let before = format!("{:?}", rejected);
        let report_before = format!("{:?}", rejected_report);
        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = 0;
        let stuck = InvocationBudget::with_limits(limits);
        let error = run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &stuck)
            .expect_err("zero allocation budget must reject the transaction");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
        let first_failure = stuck.failure().unwrap();
        let second = run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &stuck)
            .expect_err("resource failure must remain sticky");
        assert_eq!(second.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(stuck.failure(), Some(first_failure));
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
    }
    #[test]
    fn r24_backend_emit_repeated_scans_share_the_budget() {
        let p = call_graph();
        let measured = InvocationBudget::new();
        backend_emit_functions_with_budget(&p.funcs, &measured).unwrap();
        let work = measured.snapshot().6;
        assert!(work > 0);
        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = work - 1;
        let below = InvocationBudget::with_limits(limits);
        let error = backend_emit_functions_with_budget(&p.funcs, &below)
            .expect_err("one root's repeated scan must not receive a fresh budget");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert!(below.failure().is_some());
    }

    #[test]
    fn r24_empty_emit_checks_sticky_budget() {
        let p = call_graph();
        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = 0;
        let poisoned = InvocationBudget::with_limits(limits);
        compute_reachable_funcs_with_budget(&p.funcs, "main", &poisoned)
            .expect_err("poison the shared budget before the empty emission");
        let error = backend_emit_functions_with_budget(&[], &poisoned)
            .expect_err("empty output must not hide a sticky resource failure");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert!(poisoned.failure().is_some());
    }

    #[test]
    fn r24_late_reachability_failure_restores_program_and_report() {
        let mut initial_report = SuperoptReport::default();
        initial_report.notes.push("keep this note".into());
        assert_actual_work_boundary_rollback(optimization_fixture, initial_report, true);
    }

    #[test]
    fn r24_budgeted_collector_preserves_legacy_traversal() {
        let p = program(vec![
            function(
                "main",
                vec![
                    SirStmt::Return(Some(SirExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(call("visible", vec![])),
                    })),
                    SirStmt::Expr(SirExpr::ClosedFormSquareSum {
                        end: Box::new(call("hidden", vec![])),
                    }),
                    SirStmt::Prefetch {
                        base_slot: 0,
                        idx: call("also_hidden", vec![]),
                    },
                ],
            ),
            function("visible", vec![SirStmt::Return(Some(SirExpr::Int(1)))]),
            function("hidden", vec![SirStmt::Return(Some(SirExpr::Int(2)))]),
            function("also_hidden", vec![SirStmt::Return(Some(SirExpr::Int(3)))]),
        ]);
        let legacy = compute_reachable_funcs(&p.funcs, "main");
        let budget = InvocationBudget::new();
        let budgeted = compute_reachable_funcs_with_budget(&p.funcs, "main", &budget).unwrap();
        assert_eq!(legacy, budgeted);
        assert!(legacy.contains("visible"));
        assert!(!legacy.contains("hidden"));
        assert!(!legacy.contains("also_hidden"));
    }

    fn tail_phase_fixture() -> CompiledProgram {
        program(vec![
            function("main", vec![SirStmt::Return(Some(SirExpr::Int(0)))]),
            function(
                "recur",
                vec![SirStmt::If {
                    cond: SirExpr::Bool(true),
                    then_body: vec![SirStmt::Return(Some(call("recur", vec![])))],
                    else_body: vec![SirStmt::Return(Some(SirExpr::Int(0)))],
                }],
            ),
        ])
    }

    fn icf_phase_fixture() -> CompiledProgram {
        program(vec![
            function(
                "main",
                vec![
                    SirStmt::Expr(call("a", vec![])),
                    SirStmt::Expr(call("b", vec![])),
                    SirStmt::Return(Some(SirExpr::Int(0))),
                ],
            ),
            function("a", vec![SirStmt::Return(Some(SirExpr::Int(7)))]),
            function("b", vec![SirStmt::Return(Some(SirExpr::Int(7)))]),
        ])
    }

    fn local_slot(name: &str, slot_ty: Type) -> LocalSlot {
        LocalSlot {
            name: name.into(),
            ty: slot_ty,
            qword_count: 1,
        }
    }

    fn sret_phase_fixture() -> CompiledProgram {
        let mut callee = function(
            "callee",
            vec![
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::SretStore { field: 0 },
                    args: vec![SirExpr::Var(1), SirExpr::Int(42)],
                }),
                SirStmt::Return(Some(SirExpr::Var(1))),
            ],
        );
        callee.params = vec![
            ("p".into(), Type::int(), 0),
            ("__sret".into(), Type::int(), 1),
        ];
        callee.locals = vec![local_slot("p", Type::int()), local_slot("out", Type::int())];

        let mut main = function(
            "main",
            vec![SirStmt::Expr(SirExpr::Call {
                func_name: "callee".into(),
                args: vec![
                    SirExpr::Int(42),
                    SirExpr::StdCall {
                        func: StdFn::SretBorrow,
                        args: vec![SirExpr::Var(0)],
                    },
                ],
            })],
        );
        main.locals = vec![local_slot("arr", Type::int())];
        program(vec![main, callee])
    }

    fn sret_leaf(name: &str) -> SirFunc {
        let mut func = function(
            name,
            vec![
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::SretStore { field: 0 },
                    args: vec![SirExpr::Var(1), SirExpr::Int(42)],
                }),
                SirStmt::Return(Some(SirExpr::Var(1))),
            ],
        );
        func.params = vec![
            ("p".into(), Type::int(), 0),
            ("__sret".into(), Type::int(), 1),
        ];
        func.locals = vec![local_slot("p", Type::int()), local_slot("out", Type::int())];
        func
    }

    fn sret_call(name: &str, value: SirExpr, array_slot: usize) -> SirExpr {
        SirExpr::Call {
            func_name: name.into(),
            args: vec![
                value,
                SirExpr::StdCall {
                    func: StdFn::SretBorrow,
                    args: vec![SirExpr::Var(array_slot)],
                },
            ],
        }
    }

    fn nested_sret_phase_fixture() -> CompiledProgram {
        let inner = sret_leaf("inner");
        let mut outer = sret_leaf("outer");
        outer.body = vec![
            SirStmt::Expr(sret_call("inner", SirExpr::Int(42), 0)),
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::SretStore { field: 0 },
                args: vec![SirExpr::Var(1), SirExpr::Int(7)],
            }),
            SirStmt::Return(Some(SirExpr::Var(1))),
        ];
        let mut main = function(
            "main",
            vec![SirStmt::Expr(sret_call("outer", SirExpr::Int(42), 0))],
        );
        main.locals = vec![local_slot("arr", Type::int())];
        // main is visited first: round one inserts outer's inner call, and
        // round two is required to inline that nested call.
        program(vec![main, outer, inner])
    }

    fn rollback_phase_fixture() -> CompiledProgram {
        let mut p = sret_phase_fixture();
        p.funcs[0].body.insert(
            0,
            SirStmt::If {
                cond: SirExpr::Bool(true),
                then_body: vec![SirStmt::Return(Some(call("main", vec![])))],
                else_body: vec![],
            },
        );
        p
    }

    fn assert_differential(fixture: fn() -> CompiledProgram) -> (CompiledProgram, SuperoptReport) {
        let mut legacy = fixture();
        let mut legacy_report = SuperoptReport::default();
        run_whole_program_opt(&mut legacy, &mut legacy_report);

        let mut budgeted = fixture();
        let mut budgeted_report = SuperoptReport::default();
        let budget = InvocationBudget::new();
        run_whole_program_opt_with_budget(&mut budgeted, &mut budgeted_report, &budget)
            .expect("budgeted differential fixture must fit the default budget");
        assert_eq!(format!("{:?}", legacy), format!("{:?}", budgeted));
        assert_eq!(
            format!("{:?}", legacy_report),
            format!("{:?}", budgeted_report)
        );
        (legacy, legacy_report)
    }

    fn charge_selected_phase(
        ac: &WpAccounting,
        charges: &WpPhaseCharges,
        phase: &str,
    ) -> Result<(), BudgetError> {
        match phase {
            "tail" => ac.charge_tail_call(charges),
            "icf" => ac.charge_icf(charges),
            "sret" => ac.charge_sret(charges),
            _ => unreachable!(),
        }
    }

    fn assert_phase_charge_boundaries(fixture: fn() -> CompiledProgram, phase: &str) {
        let p = fixture();
        let report = SuperoptReport::default();
        let measurement = InvocationBudget::new();
        let ac = WpAccounting::new(Some(&measurement), wp_funcs_span(&p.funcs));
        let analysis = ac.analyze_program(&p, &report).unwrap();
        let charges = ac.phase_charges(&analysis).unwrap();

        let measured = InvocationBudget::new();
        let measured_ac = WpAccounting::new(Some(&measured), wp_funcs_span(&p.funcs));
        charge_selected_phase(&measured_ac, &charges, phase).unwrap();
        let snapshot = measured.snapshot();

        for kind in ["nodes", "work", "allocation"] {
            let exact = match kind {
                "nodes" => snapshot.4 as u128,
                "work" => snapshot.6 as u128,
                "allocation" => snapshot.7 as u128,
                _ => unreachable!(),
            };
            assert!(exact > 0, "{phase}/{kind} fixture must exercise its charge");
            for (delta, should_pass) in [(-1isize, false), (0, true), (1, true)] {
                let limits = limits_with(&measured, kind, delta);
                let budget = InvocationBudget::with_limits(limits);
                let ac = WpAccounting::new(Some(&budget), wp_funcs_span(&p.funcs));
                let result = charge_selected_phase(&ac, &charges, phase);
                if should_pass {
                    if let Err(error) = result {
                        panic!("{phase}/{kind} boundary {delta} unexpectedly failed: {error:?}");
                    }
                } else {
                    assert!(result.is_err(), "{phase}/{kind} below boundary must fail");
                    assert!(budget.failure().is_some());
                }
            }
        }
    }

    #[test]
    fn r24_2_tail_phase_differential() {
        let (program, report) = assert_differential(tail_phase_fixture);
        assert!(report.tail_calls_optimized > 0);
        assert!(program.funcs.iter().any(|func| has_tail_self(&func.body)));
    }

    #[test]
    fn r24_2_icf_phase_differential() {
        let (_, report) = assert_differential(icf_phase_fixture);
        assert!(report.icf_merged_funcs > 0);
    }

    #[test]
    fn r24_2_sret_phase_differential() {
        let (program, report) = assert_differential(sret_phase_fixture);
        assert!(report.whole_prog_inlined > 0);
        assert!(program.funcs[0]
            .body
            .iter()
            .any(|stmt| { matches!(stmt, SirStmt::FieldAssign { .. }) }));
    }

    #[test]
    fn r24_2_sret_second_round_differential() {
        let (program, report) = assert_differential(nested_sret_phase_fixture);
        assert!(report.whole_prog_inlined >= 2);
        let mut calls = std::collections::HashSet::new();
        collect_callees_stmts(&program.funcs[0].body, &mut calls);
        assert!(
            !calls.contains("outer"),
            "outer call survived both SRET rounds"
        );
        assert!(
            !calls.contains("inner"),
            "nested inner call survived both SRET rounds"
        );
    }

    #[test]
    fn r24_2_tail_phase_charge_boundaries() {
        assert_phase_charge_boundaries(tail_phase_fixture, "tail");
    }

    #[test]
    fn r24_2_icf_phase_charge_boundaries() {
        assert_phase_charge_boundaries(icf_phase_fixture, "icf");
    }

    #[test]
    fn r24_2_sret_phase_charge_boundaries() {
        assert_phase_charge_boundaries(sret_phase_fixture, "sret");
    }

    #[test]
    fn r24_2_sret_error_rolls_back_earlier_mutations_without_refund() {
        // Prove that this fixture really performs both earlier rewrites before
        // using its phase-boundary allocation as the rejection point.
        let mut successful = rollback_phase_fixture();
        let mut successful_report = SuperoptReport::default();
        let successful_budget = InvocationBudget::new();
        run_whole_program_opt_with_budget(
            &mut successful,
            &mut successful_report,
            &successful_budget,
        )
        .unwrap();
        assert!(successful_report.tail_calls_optimized > 0);
        assert!(successful_report.whole_prog_inlined > 0);

        // Replay only the budget operations through the end of ICF.  The
        // legacy phase bodies do not charge the budget themselves, so this
        // gives the exact allocation counter at the SRET call site.
        let measurement_program = rollback_phase_fixture();
        let measurement_report = SuperoptReport::default();
        let prefix_budget = InvocationBudget::new();
        let prefix_ac = WpAccounting::new(
            Some(&prefix_budget),
            wp_funcs_span(&measurement_program.funcs),
        );
        let analysis = prefix_ac
            .analyze_program(&measurement_program, &measurement_report)
            .unwrap();
        let charges = prefix_ac.phase_charges(&analysis).unwrap();
        prefix_ac.allocation_bytes(analysis.snapshot_bytes).unwrap();
        prefix_ac.charge_common_whole_program(&charges).unwrap();
        let mut candidate_report = measurement_report.clone();
        let note_capacity = wp_add(analysis.functions, 1).unwrap();
        prefix_ac
            .reserve_vec(&mut candidate_report.notes, note_capacity)
            .unwrap();
        prefix_ac.charge_tail_call(&charges).unwrap();
        prefix_ac.charge_icf(&charges).unwrap();
        let sret_start = prefix_budget.snapshot().7;
        assert!(charges.sret_allocation > 0);
        let rejection_limit = sret_start + charges.sret_allocation as u64 - 1;

        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = rejection_limit;
        let budget = InvocationBudget::with_limits(limits);
        let mut rejected = rollback_phase_fixture();
        let mut rejected_report = SuperoptReport::default();
        let before = format!("{:?}", rejected);
        let report_before = format!("{:?}", rejected_report);
        let error = run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
            .expect_err("SRET allocation must fail after tail/ICF candidate mutations");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
        assert_eq!(budget.snapshot().7, sret_start);

        let first_snapshot = budget.snapshot();
        let first_failure = budget.failure().unwrap();
        let second =
            run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
                .expect_err("the failed invocation budget must remain sticky");
        assert_eq!(second.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(budget.snapshot(), first_snapshot);
        assert_eq!(budget.failure(), Some(first_failure));
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
    }

    #[test]
    fn r24_2_sret_output_growth_uses_allocation_only() {
        let p = sret_phase_fixture();
        let report = SuperoptReport::default();
        let measurement = InvocationBudget::new();
        let ac = WpAccounting::new(Some(&measurement), wp_funcs_span(&p.funcs));
        let analysis = ac.analyze_program(&p, &report).unwrap();
        let charges = ac.phase_charges(&analysis).unwrap();
        // The SRET-specific allocation contains a separate amplification
        // envelope in addition to normalization; it is never expanded_bytes.
        assert!(charges.sret_allocation > analysis.normalization_bytes);

        let mut limits = InvocationBudgetLimits::default();
        limits.macro_output_bytes = 0;
        let budget = InvocationBudget::with_limits(limits);
        let mut budgeted = sret_phase_fixture();
        let mut budgeted_report = SuperoptReport::default();
        run_whole_program_opt_with_budget(&mut budgeted, &mut budgeted_report, &budget)
            .expect("SRET output growth must be charged to allocation_bytes");
        assert!(budget.snapshot().7 > 0);
        assert_eq!(budget.snapshot().1, 0);
    }

    fn assert_transaction_boundaries(fixture: fn() -> CompiledProgram) {
        for kind in ["nodes", "work", "allocation"] {
            let mut measured_program = fixture();
            let mut measured_report = SuperoptReport::default();
            let measured = InvocationBudget::new();
            run_whole_program_opt_with_budget(
                &mut measured_program,
                &mut measured_report,
                &measured,
            )
            .unwrap();
            let snapshot = measured.snapshot();
            let exact = match kind {
                "nodes" => snapshot.4 as u128,
                "work" => snapshot.6 as u128,
                "allocation" => snapshot.7 as u128,
                _ => unreachable!(),
            };
            assert!(
                exact > 0,
                "transaction {kind} fixture must exercise accounting"
            );

            for (delta, should_pass) in [(-1isize, false), (0, true), (1, true)] {
                let mut p = fixture();
                let mut report = SuperoptReport::default();
                let before = format!("{:?}", p);
                let report_before = format!("{:?}", report);
                let limits = limits_with(&measured, kind, delta);
                let budget = InvocationBudget::with_limits(limits);
                let result = run_whole_program_opt_with_budget(&mut p, &mut report, &budget);
                if should_pass {
                    if let Err(error) = result {
                        panic!(
                            "transaction {kind} boundary {delta} unexpectedly failed: {error:?}"
                        );
                    }
                } else {
                    assert_eq!(
                        result.expect_err("below-limit transaction must fail").code,
                        crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE
                    );
                    assert_eq!(before, format!("{:?}", p));
                    assert_eq!(report_before, format!("{:?}", report));
                    assert!(budget.failure().is_some());
                }
            }
        }
    }

    #[test]
    fn r24_2_transaction_boundaries_restore_on_every_below_limit() {
        assert_transaction_boundaries(tail_phase_fixture);
        assert_transaction_boundaries(icf_phase_fixture);
        assert_transaction_boundaries(sret_phase_fixture);
    }

    #[test]
    fn r24_3_callgraph_transaction_boundaries() {
        assert_transaction_boundaries(optimization_fixture);
        assert_transaction_boundaries(s15_denial_fixture);
    }

    #[test]
    fn r24_3_nested_callgraph_replay_matches_legacy() {
        let (_, report) = assert_differential(nested_callgraph_fixture);
        assert_eq!(report.whole_prog_inlined, 2);
        assert_eq!(report.p7_admitted, 2);
        assert_transaction_boundaries(nested_callgraph_fixture);
    }

    #[test]
    fn r24_3_block_callgraph_replay_matches_legacy() {
        let (_, report) = assert_differential(block_callgraph_fixture);
        assert_eq!(report.whole_prog_inlined, 1);
        assert_eq!(report.p7_admitted, 1);
        assert_transaction_boundaries(block_callgraph_fixture);
    }

    #[test]
    fn r24_3_layout_query_uses_transaction_budget() {
        let mut p = optimization_fixture();
        p.funcs[1].params[0].1 = Type::Array(Box::new(Type::int()), 8_388_609);
        let before = format!("{:?}", p);
        let mut report = SuperoptReport::default();
        let report_before = format!("{:?}", report);
        // This array's byte layout exceeds the default 64 MiB allocation
        // ceiling, while the program metadata itself remains small.
        let budget = InvocationBudget::new();
        let error = run_whole_program_opt_with_budget(&mut p, &mut report, &budget)
            .expect_err("the registry layout query must use the outer budget");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(
            budget.failure().unwrap().kind,
            crate::input_budgets::BudgetErrorKind::AllocationBytes
        );
        assert_eq!(before, format!("{:?}", p));
        assert_eq!(report_before, format!("{:?}", report));
    }

    #[test]
    fn r24_3_cfg_terminator_gated_matches_legacy_and_is_budgeted() {
        let (program, report) = assert_differential(cfg_terminator_fixture);
        assert!(report.whole_prog_inlined > 0);
        // Slice 3 (finding 8): CFG terminators go through the
        // common gate — every inline is an admission (was: ungated
        // residual, p7_admitted stayed 0).
        assert_eq!(report.p7_admitted, report.whole_prog_inlined);
        assert!(program.funcs.iter().any(|func| func.name == "main"));
        assert_transaction_boundaries(cfg_terminator_fixture);
    }

    #[test]
    fn r24_3_inline_checker_boundaries_are_transactional() {
        let add = |lhs, rhs| SirExpr::Binary {
            op: crate::ast::BinOp::Add,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            lhs_iv: crate::ast::Interval::full_i64(),
            rhs_iv: crate::ast::Interval::full_i64(),
        };
        let callee = optimization_fixture().funcs[1].clone();
        let witness = crate::trust::StmtWitness {
            rule: "inline_expansion".into(),
            before: vec![SirStmt::Return(Some(call("foo", vec![SirExpr::Int(4)])))],
            after: vec![SirStmt::Return(Some(add(SirExpr::Int(4), SirExpr::Int(1))))],
            callee: Some(Box::new(callee)),
        };
        let caller = function("caller", vec![]);
        let measured = InvocationBudget::new();
        let mut measured_report = SuperoptReport::default();
        let mut ac = WpAccounting::new(Some(&measured), Span::default());
        assert!(
            admit_inline_expansion_budgeted(&witness, &caller, &mut measured_report, &mut ac,)
                .unwrap()
        );
        assert_eq!(measured_report.p7_admitted, 1);

        for kind in ["nodes", "work", "allocation"] {
            for (delta, should_pass) in [(-1isize, false), (0, true), (1, true)] {
                let budget = InvocationBudget::with_limits(limits_with(&measured, kind, delta));
                let mut report = SuperoptReport::default();
                let before = format!("{:?}", report);
                let mut ac = WpAccounting::new(Some(&budget), Span::default());
                let result =
                    admit_inline_expansion_budgeted(&witness, &caller, &mut report, &mut ac);
                if should_pass {
                    assert!(result.unwrap(), "{kind} boundary {delta}");
                    assert_eq!(report.p7_admitted, 1);
                } else {
                    assert!(result.is_err(), "{kind} below boundary must fail");
                    assert_eq!(before, format!("{:?}", report));
                    assert!(budget.failure().is_some());
                }
            }
        }
    }

    fn growing_window_replay_events() -> (
        WpTemplate,
        Vec<(WpRoot, SirExpr)>,
        Vec<SirStmt>,
        Vec<WpEvent>,
        SirFunc,
    ) {
        let p = growing_window_fixture();
        let foo = p.funcs[1].clone();
        let binary = |lhs, rhs| SirExpr::Binary {
            op: crate::ast::BinOp::Add,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            lhs_iv: crate::ast::Interval::full_i64(),
            rhs_iv: crate::ast::Interval::full_i64(),
        };
        let inner = binary(SirExpr::Int(4), SirExpr::Int(1));
        let original = match &p.funcs[0].body[0] {
            SirStmt::Return(Some(expr)) => expr.clone(),
            _ => unreachable!(),
        };
        let prelude = vec![SirStmt::Let {
            slot: 0,
            init: inner.clone(),
        }];
        let events = vec![
            WpEvent {
                root: WpRoot::Main,
                path: vec![WpStep::CallArg(0)],
                callee: foo.clone(),
                seg_start: 0,
                seg_end: 0,
                locals_base: 0,
                substituted: inner,
            },
            WpEvent {
                root: WpRoot::Main,
                path: vec![],
                callee: foo,
                seg_start: 0,
                seg_end: 1,
                locals_base: 0,
                substituted: binary(SirExpr::Var(0), SirExpr::Int(1)),
            },
        ];
        let mut caller = p.funcs[0].clone();
        caller.params.clear();
        caller.body.clear();
        caller.locals = vec![LocalSlot {
            name: "__inl_arg_0".into(),
            ty: Type::int(),
            qword_count: 1,
        }];
        (
            WpTemplate::Return,
            vec![(WpRoot::Main, original)],
            prelude,
            events,
            caller,
        )
    }

    #[test]
    fn r24_3_growing_window_second_event_is_charged() {
        // Boundary derivation for main -> foo(foo(4)) on the current code:
        // every fixture function has a one-statement body, so the old
        // program-wide max_function_nodes is this fixture's maximum body
        // node count, also recorded as callgraph_nodes (4).  R24.2's initial
        // callgraph reservation was call_sites * callgraph_nodes *
        // (max_function_nodes + 1) = 2 * 4 * (4 + 1) = 40 work.  An
        // unlimited current transaction measures 48,949 work (the second
        // checker's reservation ends at 48,848), hence 40 < 40,000 < 48,949.
        let original = growing_window_fixture();
        let analysis = WpAccounting::new(None, Span::default())
            .analyze_program(&original, &SuperoptReport::default())
            .unwrap();
        let old_initial_estimate =
            analysis.call_sites * analysis.callgraph_nodes * (analysis.callgraph_nodes + 1);
        assert_eq!(old_initial_estimate, 40);
        let ctfe_work = 40_000;

        let mut measured_program = growing_window_fixture();
        let mut measured_report = SuperoptReport::default();
        let measured_budget = InvocationBudget::new();
        run_whole_program_opt_with_budget(
            &mut measured_program,
            &mut measured_report,
            &measured_budget,
        )
        .unwrap();
        let new_path_boundary = measured_budget.snapshot().6;
        assert!(
            old_initial_estimate < ctfe_work && ctfe_work < new_path_boundary,
            "old={old_initial_estimate}, limit={ctfe_work}, new={new_path_boundary}"
        );

        // Replay the two events recorded for this exact nested-call fixture.
        // The second event starts from the root rebuilt after the first
        // admission; it is not charged against the original main body.
        let (template, roots, prelude, events, caller) = growing_window_replay_events();
        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = ctfe_work;
        let replay_budget = InvocationBudget::with_limits(limits);
        let mut ac = WpAccounting::new(Some(&replay_budget), Span::default());
        let mut locals = caller.locals.clone();
        let mut replay_report = SuperoptReport::default();
        let mut count = 0;
        let error = wp_gate_events_budgeted(
            &template,
            roots,
            &prelude,
            &events,
            &mut locals,
            &mut replay_report,
            &caller,
            &mut count,
            &mut ac,
        )
        .expect_err("the second rebuilt witness must exceed the shared work budget");
        assert_eq!(error.kind, crate::input_budgets::BudgetErrorKind::CtfeWork);
        assert_eq!(replay_budget.failure(), Some(error.clone()));
        assert_eq!(
            ac.resource(error).code,
            crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE
        );
        assert_eq!(count, 1, "the first event must already be admitted");
        assert_eq!(
            replay_report.p7_admitted, 1,
            "the first admission must have published its counter"
        );

        // The public transaction must roll back both caller objects and keep
        // the first failure sticky across another invocation with this budget.
        let mut rejected = growing_window_fixture();
        let mut rejected_report = SuperoptReport::default();
        rejected_report
            .notes
            .push("preserve growing-window report".into());
        let before = format!("{:?}", rejected);
        let report_before = format!("{:?}", rejected_report);
        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = ctfe_work;
        let budget = InvocationBudget::with_limits(limits);
        let error = run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
            .expect_err("the second event must fail the transaction");
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(
            budget.failure().unwrap().kind,
            crate::input_budgets::BudgetErrorKind::CtfeWork
        );
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));

        let first_snapshot = budget.snapshot();
        let first_failure = budget.failure().unwrap();
        let second =
            run_whole_program_opt_with_budget(&mut rejected, &mut rejected_report, &budget)
                .expect_err("the failed invocation budget must remain sticky");
        assert_eq!(second.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(budget.snapshot(), first_snapshot);
        assert_eq!(budget.failure(), Some(first_failure));
        assert_eq!(before, format!("{:?}", rejected));
        assert_eq!(report_before, format!("{:?}", rejected_report));
    }

    fn nested_replay_events() -> (
        WpTemplate,
        Vec<(WpRoot, SirExpr)>,
        Vec<SirStmt>,
        Vec<WpEvent>,
        SirFunc,
    ) {
        let binary = |lhs, rhs| SirExpr::Binary {
            op: crate::ast::BinOp::Add,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            lhs_iv: crate::ast::Interval::full_i64(),
            rhs_iv: crate::ast::Interval::full_i64(),
        };
        let arg1 = binary(SirExpr::Int(7), SirExpr::Int(1));
        let arg2 = binary(SirExpr::Int(20), SirExpr::Int(2));
        let original = call(
            "outer",
            vec![
                call("inc", vec![arg1.clone()]),
                call("inc", vec![arg2.clone()]),
            ],
        );
        let mut inc = function(
            "inc",
            vec![SirStmt::Return(Some(binary(
                SirExpr::Var(0),
                SirExpr::Int(1),
            )))],
        );
        inc.params = vec![("p".into(), Type::int(), 0)];
        let mut caller = function("caller", vec![]);
        caller.locals = vec![
            LocalSlot {
                name: "p".into(),
                ty: Type::int(),
                qword_count: 1,
            },
            LocalSlot {
                name: "t1".into(),
                ty: Type::int(),
                qword_count: 1,
            },
            LocalSlot {
                name: "t2".into(),
                ty: Type::int(),
                qword_count: 1,
            },
        ];
        let prelude = vec![
            SirStmt::Let {
                slot: 1,
                init: arg1,
            },
            SirStmt::Let {
                slot: 2,
                init: arg2,
            },
        ];
        let events = vec![
            WpEvent {
                root: WpRoot::Main,
                path: vec![WpStep::CallArg(0)],
                callee: inc.clone(),
                seg_start: 0,
                seg_end: 1,
                locals_base: 0,
                substituted: binary(SirExpr::Var(1), SirExpr::Int(1)),
            },
            WpEvent {
                root: WpRoot::Main,
                path: vec![WpStep::CallArg(1)],
                callee: inc,
                seg_start: 1,
                seg_end: 2,
                locals_base: 0,
                substituted: binary(SirExpr::Var(2), SirExpr::Int(1)),
            },
        ];
        (
            WpTemplate::Return,
            vec![(WpRoot::Main, original)],
            prelude,
            events,
            caller,
        )
    }

    #[test]
    fn r24_3_nested_replay_charges_each_checker_window() {
        let (template, roots, prelude, events, caller) = nested_replay_events();
        let budget = InvocationBudget::new();
        let mut ac = WpAccounting::new(Some(&budget), Span::default());
        let mut locals = caller.locals.clone();
        let mut report = SuperoptReport::default();
        let mut count = 0;
        let output = wp_gate_events_budgeted(
            &template,
            roots,
            &prelude,
            &events,
            &mut locals,
            &mut report,
            &caller,
            &mut count,
            &mut ac,
        )
        .unwrap();
        assert_eq!(count, 2, "both nested events must be replayed: {report:?}");
        assert_eq!(report.p7_admitted, 2);
        assert_eq!(output.len(), 3);
        assert!(budget.snapshot().6 > 0);
        assert!(budget.snapshot().7 > 0);
    }

    #[test]
    fn r24_icf_fingerprint_measurement_matches_format() {
        let p = optimization_fixture();
        let f = &p.funcs[1];
        let param_tys: Vec<_> = f.params.iter().map(|(_, ty, slot)| (ty, slot)).collect();
        let expected = format!("{:?}->{:?}:{:?}", param_tys, f.ret_ty, f.body).len();
        assert_eq!(wp_fingerprint_len(f).unwrap(), expected);
    }
}

#[cfg(test)]
mod scoped_worker_guard_tests {
    use super::*;
    use crate::{
        ast::{OptTier, TargetOs},
        cpu::CpuFeatures,
        stdlib::StdFn,
    };

    fn program() -> CompiledProgram {
        crate::compile_source_with_options(
            "fn main()->int {return 0}",
            TargetOs::LinuxX86_64,
            CpuFeatures::baseline(),
            OptTier::O0,
            None,
        )
        .unwrap()
        .program
    }
    fn with_unreachable(mut p: CompiledProgram) -> CompiledProgram {
        let mut unused = p.funcs[0].clone();
        unused.name = "unreachable_a".into();
        let mut twin = unused.clone();
        twin.name = "unreachable_b".into();
        p.funcs.push(unused);
        p.funcs.push(twin);
        p
    }
    #[test]
    fn reserved_scope_metadata_blocks_whole_program_pruning_and_icf() {
        for participant in [false, true] {
            let mut p = with_unreachable(program());
            let symbol = p.strings.len();
            p.strings.push("unreachable_a".into());
            let slot = p.funcs[0].locals.len();
            p.funcs[0].locals.push(LocalSlot {
                name: "owner".into(),
                ty: Type::ScopedFutexWord,
                qword_count: 1,
            });
            p.funcs[0].body.insert(
                0,
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::ScopedRun { worker: symbol },
                    args: vec![SirExpr::Var(slot), SirExpr::Int(1)],
                }),
            );
            if participant {
                p.funcs[1]
                    .params
                    .push(("participant".into(), Type::ScopedFutexParticipant, 0));
            }
            let before = p.funcs.clone();
            let strings = p.strings.clone();
            let mut report = SuperoptReport::default();
            run_whole_program_opt(&mut p, &mut report);
            assert_eq!(p.funcs, before);
            assert_eq!(p.strings, strings);
            assert_eq!(report.dead_funcs_pruned, 0);
            assert_eq!(report.icf_merged_funcs, 0);
            // This is not a permission to use the synthetic capability.
            assert_eq!(
                crate::sir_verify::verify_program(&p).unwrap_err().code,
                "E0901"
            );
        }
        // The guard applies to the participant even if no owner is present.
        let mut p = with_unreachable(program());
        p.funcs[1].ret_ty = Type::ScopedFutexParticipant;
        let before = p.funcs.clone();
        run_whole_program_opt(&mut p, &mut SuperoptReport::default());
        assert_eq!(p.funcs, before);
    }
    #[test]
    fn programs_without_reserved_scope_metadata_still_run_whole_program_optimization() {
        let mut p = with_unreachable(program());
        let mut report = SuperoptReport::default();
        run_whole_program_opt(&mut p, &mut report);
        assert_eq!(p.funcs.len(), 1);
        assert_eq!(report.dead_funcs_pruned, 2);
    }
}
