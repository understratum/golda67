use std::collections::{HashMap, HashSet};

use crate::ast::{SirCfgTerm, SirExpr, SirFunc, SirStmt, TargetOs, Type};
use crate::diag::Diagnostic;
use crate::input_budgets::{BudgetError, InvocationBudget, NestingGuard};
use crate::span::Span;

/// Physical callee-saved registers available for Poletto–Sarkar register allocation on x86_64:
/// `R12` (12), `R13` (13), `R14` (14), `R15` (15), `RBX` (3)
/// Note: `RBX` is avoided if `ParReduce` (`clone` syscall) is present; `R12..R15` are universally safe
/// across `syscall` (`rcx`/`r11` clobbered) AND SysV/Win64 calls (callee-saved)!
pub const PHYS_REGS_X64: [u8; 4] = [12, 13, 14, 15];

#[derive(Debug, Clone)]
pub struct LiveInterval {
    pub slot: usize,
    pub start: usize,
    pub end: usize,
    pub hotness_score: u64,
    pub remat_const: Option<i64>,
    pub copy_hint_slot: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegAllocPlan {
    /// Maps `local_slot -> physical x86_64 GPR encoding (3=rbx, 6=rsi, 7=rdi, 12=r12..15=r15)`
    pub reg_of_slot: HashMap<usize, u8>,
    /// Ordered list of physical callee-saved GPRs actually used (`rbx, rsi, rdi, r12..r15`)
    pub used_callee_saved: Vec<u8>,
    /// Maps float `local_slot -> physical XMM register encoding (6..=13 = xmm6..xmm13)`
    pub xmm_of_slot: HashMap<usize, u8>,
    /// Saved XMM registers `(xmm_idx, rbp_offset)` (16B aligned on Win64, 8B on SysV)
    pub xmm_save_rbp_off: Vec<(u8, i32)>,
    /// Maps spilled/stack `local_slot -> colored_rbp_offset` (`[rbp - offset]`)
    pub stack_offset_of_slot: HashMap<usize, i32>,
    /// Total 16-byte aligned stack frame size (0 when Leaf + Red Zone!)
    pub frame_bytes: i32,
    /// True if function is a pure leaf (no `Call`, no `syscall`, no `ParReduce`)
    pub is_pure_leaf: bool,
    /// True if SysV AMD64 128-byte Red Zone eliminates `sub rsp, frame_bytes`!
    pub uses_sysv_red_zone: bool,
    /// True if frame pointer can be shrink-wrapped (no stack slots & leaf)
    pub shrink_wrapped_prologue: bool,
    /// Number of coalesced copy moves
    pub coalesced_moves: usize,
    /// Number of stack slots saved via graph/linear live-range coloring
    pub colored_slots_saved: usize,
}

#[derive(Default)]
struct RegAllocAnalysis {
    /// Number of SIR statements, expressions, CFG blocks, and CFG terms.
    nodes: usize,
    /// Upper bound on invocations of the additional read-slot collectors.
    collector_calls: usize,
}

/// Optional invocation accounting shared by the legacy and budgeted entry
/// points.  `None` is the legacy path: all accounting methods are no-ops and
/// the original register-allocation operations are retained verbatim.
struct RegAllocAccounting<'a> {
    budget: Option<&'a InvocationBudget>,
    span: Span,
}

impl<'a> RegAllocAccounting<'a> {
    fn new(budget: Option<&'a InvocationBudget>, span: Span) -> Self {
        Self { budget, span }
    }

    fn enabled(&self) -> bool {
        self.budget.is_some()
    }

    fn resource(&self, error: BudgetError) -> Diagnostic {
        match self.budget {
            Some(budget) => budget.resource_diagnostic(self.span, &error),
            None => crate::input_budgets::resource_diagnostic(self.span, &error),
        }
    }

    fn overflow(&self, message: &'static str) -> Diagnostic {
        self.resource(BudgetError::overflow(message))
    }

    fn enter_node(&self) -> Result<Option<NestingGuard>, Diagnostic> {
        let Some(budget) = self.budget else {
            return Ok(None);
        };
        budget
            .charge_ast_node()
            .and_then(|()| budget.charge_ctfe_work(1))
            .and_then(|()| budget.enter_nesting())
            .map(Some)
            .map_err(|error| self.resource(error))
    }

    fn ensure_ok(&self) -> Result<(), Diagnostic> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        budget.ensure_ok().map_err(|error| self.resource(error))
    }

    fn charge_work(&self, amount: usize) -> Result<(), Diagnostic> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        budget
            .charge_ctfe_work(amount)
            .map_err(|error| self.resource(error))
    }

    fn charge_work_product(&self, lhs: usize, rhs: usize) -> Result<(), Diagnostic> {
        if self.budget.is_none() {
            return Ok(());
        }
        let amount = lhs
            .checked_mul(rhs)
            .ok_or_else(|| self.overflow("regalloc work count overflow"))?;
        self.charge_work(amount)
    }

    fn charge_nodes(&self, amount: usize) -> Result<(), Diagnostic> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        budget
            .charge_ast_nodes(amount)
            .map_err(|error| self.resource(error))
    }

    fn charge_allocation(&self, elements: usize, element_bytes: usize) -> Result<(), Diagnostic> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        budget
            .charge_allocation(elements, element_bytes)
            .map_err(|error| self.resource(error))
    }

    fn note_node(&self, analysis: &mut RegAllocAnalysis) -> Result<(), Diagnostic> {
        analysis.nodes = analysis
            .nodes
            .checked_add(1)
            .ok_or_else(|| self.overflow("regalloc SIR node count overflow"))?;
        Ok(())
    }

    fn note_collector_call(&self, analysis: &mut RegAllocAnalysis) -> Result<(), Diagnostic> {
        analysis.collector_calls = analysis
            .collector_calls
            .checked_add(1)
            .ok_or_else(|| self.overflow("regalloc collector-site count overflow"))?;
        Ok(())
    }

    /// Exhaustive, allocation-free SIR preflight.  The guards make the maximum
    /// recursive depth visible to the same invocation budget before any legacy
    /// recursive regalloc helper is entered.  Expression children come from the
    /// existing exhaustive iterator, so newly added expression variants cannot
    /// silently escape this accounting pass.
    fn analyze_expr(
        &self,
        expr: &SirExpr,
        analysis: &mut RegAllocAnalysis,
    ) -> Result<(), Diagnostic> {
        let _guard = self.enter_node()?;
        self.note_node(analysis)?;
        for child in crate::sir_verify::expr_children(expr) {
            self.analyze_expr(child, analysis)?;
        }
        Ok(())
    }

    fn analyze_stmts(
        &self,
        stmts: &[SirStmt],
        analysis: &mut RegAllocAnalysis,
    ) -> Result<(), Diagnostic> {
        for stmt in stmts {
            let _guard = self.enter_node()?;
            self.note_node(analysis)?;
            match stmt {
                SirStmt::Let { init, .. }
                | SirStmt::Assign { val: init, .. }
                | SirStmt::Expr(init)
                | SirStmt::FieldAssign { val: init, .. }
                | SirStmt::Return(Some(init)) => self.analyze_expr(init, analysis)?,
                SirStmt::IndexAssign { idx, val, .. } => {
                    self.analyze_expr(idx, analysis)?;
                    self.analyze_expr(val, analysis)?;
                }
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    self.analyze_expr(cond, analysis)?;
                    self.analyze_stmts(then_body, analysis)?;
                    self.analyze_stmts(else_body, analysis)?;
                }
                SirStmt::While { cond, body } => {
                    self.note_collector_call(analysis)?;
                    self.note_collector_call(analysis)?;
                    self.analyze_expr(cond, analysis)?;
                    self.analyze_stmts(body, analysis)?;
                }
                SirStmt::ForRange {
                    start, end, body, ..
                } => {
                    self.note_collector_call(analysis)?;
                    self.note_collector_call(analysis)?;
                    self.analyze_expr(start, analysis)?;
                    self.analyze_expr(end, analysis)?;
                    self.analyze_stmts(body, analysis)?;
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    self.analyze_expr(scrut, analysis)?;
                    for (_, body) in cases {
                        self.analyze_stmts(body, analysis)?;
                    }
                    self.analyze_stmts(default_body, analysis)?;
                }
                SirStmt::TailCallSelf { args } => {
                    for arg in args {
                        self.analyze_expr(arg, analysis)?;
                    }
                }
                SirStmt::Prefetch { idx, .. } => self.analyze_expr(idx, analysis)?,
                SirStmt::CfgGraph { blocks, .. } => {
                    for block in blocks {
                        let _block_guard = self.enter_node()?;
                        self.note_node(analysis)?;
                        self.note_collector_call(analysis)?;
                        self.note_collector_call(analysis)?;
                        self.note_collector_call(analysis)?;
                        self.note_collector_call(analysis)?;
                        self.analyze_stmts(&block.stmts, analysis)?;
                        let _term_guard = self.enter_node()?;
                        self.note_node(analysis)?;
                        match &block.term {
                            SirCfgTerm::Branch { cond, .. }
                            | SirCfgTerm::Return(Some(cond)) => {
                                self.analyze_expr(cond, analysis)?;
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
        Ok(())
    }

    fn analyze_function(&self, func: &SirFunc) -> Result<RegAllocAnalysis, Diagnostic> {
        let mut analysis = RegAllocAnalysis::default();
        self.analyze_stmts(&func.body, &mut analysis)?;
        Ok(analysis)
    }

    /// Charge one complete recursive boolean pass.  The preflight has already
    /// bounded its depth; `nodes` is an upper bound for every helper variant,
    /// including short-circuiting passes which visit fewer nodes.
    fn charge_bool_pass(&self, analysis: &RegAllocAnalysis) -> Result<(), Diagnostic> {
        self.charge_nodes(analysis.nodes)?;
        self.charge_work(analysis.nodes)
    }

    /// Charge liveness and its nested read-slot collector passes.  Each loop
    /// or CFG site can rescan at most the complete SIR, so the product is an
    /// explicit upper bound rather than a hidden uncharged rescan.
    fn charge_liveness(
        &self,
        func: &SirFunc,
        analysis: &RegAllocAnalysis,
    ) -> Result<(), Diagnostic> {
        if self.budget.is_none() {
            return Ok(());
        }
        let repeated = analysis
            .nodes
            .checked_mul(analysis.collector_calls)
            .ok_or_else(|| self.overflow("regalloc liveness rescan count overflow"))?;
        let visits = analysis
            .nodes
            .checked_add(repeated)
            .ok_or_else(|| self.overflow("regalloc liveness visit count overflow"))?;
        self.charge_nodes(visits)?;
        self.charge_work(visits)?;
        let collector_slots = analysis
            .collector_calls
            .checked_mul(func.locals.len())
            .ok_or_else(|| self.overflow("regalloc collector allocation count overflow"))?;
        self.charge_allocation(collector_slots, std::mem::size_of::<usize>())
    }

    /// `shared_address_slots` uses two reference worklists and a slot set.
    /// Charge all three before entering that external iterative helper.
    fn charge_shared_address_slots(
        &self,
        func: &SirFunc,
        analysis: &RegAllocAnalysis,
    ) -> Result<(), Diagnostic> {
        if self.budget.is_none() {
            return Ok(());
        }
        self.charge_nodes(analysis.nodes)?;
        self.charge_work(analysis.nodes)?;
        self.charge_allocation(analysis.nodes, std::mem::size_of::<&SirStmt>())?;
        self.charge_allocation(analysis.nodes, std::mem::size_of::<&SirExpr>())?;
        self.charge_allocation(func.locals.len(), std::mem::size_of::<usize>())
    }
}

/// Runs Poletto–Sarkar Linear-Scan Register Allocation + Move Coalescing + Stack-Slot Coloring +
/// Shrink-Wrapping + SysV 128B Red-Zone Analysis (`src/regalloc.rs`, Items #2 & #16).
///
/// Legacy compatibility entry point.  It deliberately performs no invocation
/// accounting; use `allocate_registers_and_frame_with_budget` for a bounded
/// compilation path.  The internal implementation is shared, with `None`
/// selecting the original no-accounting behavior.
pub fn allocate_registers_and_frame(func: &SirFunc, target: TargetOs) -> RegAllocPlan {
    match allocate_registers_and_frame_internal(func, target, None) {
        Ok(plan) => plan,
        Err(error) => unreachable!("legacy regalloc path cannot exhaust accounting: {error:?}"),
    }
}

/// Budgeted register/frame allocation.  Every recursive or iterative pass is
/// charged before it runs; exhaustion is returned as the stable resource
/// diagnostic rather than a partial plan.
pub fn allocate_registers_and_frame_with_budget(
    func: &SirFunc,
    target: TargetOs,
    budget: &InvocationBudget,
) -> Result<RegAllocPlan, Diagnostic> {
    allocate_registers_and_frame_internal(func, target, Some(budget))
}

fn allocate_registers_and_frame_internal(
    func: &SirFunc,
    target: TargetOs,
    budget: Option<&InvocationBudget>,
) -> Result<RegAllocPlan, Diagnostic> {
    let account = RegAllocAccounting::new(budget, func.span);
    let _function_guard = account.enter_node()?;
    let analysis = if account.enabled() {
        account.analyze_function(func)?
    } else {
        RegAllocAnalysis::default()
    };
    let mut plan = RegAllocPlan::default();
    let mut pos = 0usize;
    let mut intervals: HashMap<usize, LiveInterval> = HashMap::new();
    account.charge_allocation(func.locals.len(), std::mem::size_of::<LiveInterval>())?;
    let mut has_calls_or_syscalls = false;

    // Parameters are live from instruction 0
    account.charge_work(func.params.len())?;
    for (_, _, pslot) in &func.params {
        intervals.insert(
            *pslot,
            LiveInterval {
                slot: *pslot,
                start: 0,
                end: 1,
                hotness_score: 4,
                remat_const: None,
                copy_hint_slot: None,
            },
        );
    }

    account.charge_liveness(func, &analysis)?;
    scan_liveness_stmts(
        &func.body,
        1,
        &mut pos,
        &mut intervals,
        &mut has_calls_or_syscalls,
    );
    plan.is_pure_leaf = !has_calls_or_syscalls;

    if {
        account.charge_bool_pass(&analysis)?;
        contains_tail_call(&func.body)
    } {
        let end_all = pos + 2;
        account.charge_work(intervals.len())?;
        for iv in intervals.values_mut() {
            iv.start = 0;
            iv.end = end_all;
        }
    }

    // The address of these locals escapes their direct-use interval. Keep a
    // real stack word alive for the whole frame, not a register or a colored
    // slot reused after `&x` but before the final `*r`.
    account.charge_shared_address_slots(func, &analysis)?;
    let shared_storage=crate::sir_verify::shared_address_slots(func);
    account.charge_work(shared_storage.len())?;
    for slot in &shared_storage {if let Some(iv)=intervals.get_mut(slot){iv.start=0;iv.end=pos+2;}}

    // Partition candidate scalar slots (`qword_count == 1`) into:
    // 1. Integer/BitInt/Bool/Enum/OwnedBuf -> 7-GPR bank (`r12..r15, rbx` + `rsi, rdi` in pure scalar leaf!)
    // 2. Float/F32 -> Dedicated 8-XMM FPU bank (`xmm6..xmm13`, zero `movq` GPR<->XMM stalls!)
    let mut scalar_intervals: Vec<LiveInterval> = Vec::new();
    let mut float_intervals: Vec<LiveInterval> = Vec::new();
    let interval_count = intervals.len();
    account.charge_work(interval_count)?;
    account.charge_work_product(interval_count, shared_storage.len())?;
    account.charge_allocation(interval_count, std::mem::size_of::<LiveInterval>())?;
    account.charge_allocation(interval_count, std::mem::size_of::<LiveInterval>())?;
    for iv in intervals.into_values() {
        let loc = &func.locals[iv.slot];
        if loc.qword_count != 1||shared_storage.contains(&iv.slot) {
            continue;
        }
        match loc.ty {
            Type::Float(_) | Type::F32 => float_intervals.push(iv),
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Bool
            | Type::Enum(_)
            | Type::OwnedBuf
            | Type::MappedPages
            | Type::ScopedFutexWord
            | Type::ScopedFutexParticipant
            | Type::DmaBuf
            | Type::DmaInFlight
            | Type::DeviceCap(_) => scalar_intervals.push(iv),
            _ => {}
        }
    }

    // Sort by start point for Poletto–Sarkar linear scan!
    // `slot` is the final tie-break: intervals arrive from a HashMap in
    // per-process random order, and equal (start, hotness) pairs (e.g. two
    // live-in params) must not inherit that order (build nondeterminism:
    // r8/r9 swap in benchmarks/golda_06_futamura_cyclic_vm.gld).
    account.charge_work_product(interval_count, interval_count)?;
    account.charge_work_product(interval_count, interval_count)?;
    scalar_intervals.sort_by_key(|iv| (iv.start, std::cmp::Reverse(iv.hotness_score), iv.slot));
    float_intervals.sort_by_key(|iv| (iv.start, std::cmp::Reverse(iv.hotness_score), iv.slot));

    account.charge_work(func.params.len())?;
    let has_fat_or_agg_param = func.params.iter().any(|(_, ty, ps)| {
        func.locals[*ps].qword_count > 1
            || matches!(
                ty,
                Type::Str | Type::Ref(_) | Type::Slice { .. } | Type::Array(_, _) | Type::Struct(_)
            )
    });
    account.charge_work(func.params.len())?;
    let total_param_qwords: usize = func
        .params
        .iter()
        .map(|(_, _, ps)| func.locals[*ps].qword_count)
        .sum();
    let allow_leaf_rsi_rdi = plan.is_pure_leaf
        && !has_fat_or_agg_param
        && func.params.len() <= 2
        && {
            account.charge_bool_pass(&analysis)?;
            !stmts_clobber_rsi_rdi(&func.body)
        };
    let max_r8_r9_qwords = if matches!(target, TargetOs::LinuxX86_64) {
        4
    } else {
        2
    };
    let allow_leaf_r8_r9 = plan.is_pure_leaf
        && total_param_qwords <= max_r8_r9_qwords
        && {
            account.charge_bool_pass(&analysis)?;
            !stmts_clobber_r8_r9(&func.body)
        };

    let is_caller_saved_leaf_reg = |r: u8| -> bool {
        matches!(r, 8 | 9) || (matches!(target, TargetOs::LinuxX86_64) && matches!(r, 6 | 7))
    };

    account.charge_work_product(scalar_intervals.len(), interval_count)?;
    account.charge_allocation(
        scalar_intervals.len(),
        std::mem::size_of::<(LiveInterval, u8)>(),
    )?;
    account.charge_allocation(func.locals.len(), std::mem::size_of::<(usize, u8)>())?;
    account.charge_allocation(func.locals.len(), std::mem::size_of::<u8>())?;
    let mut active: Vec<(LiveInterval, u8)> = Vec::new();
    // Every branch constructs a fixed-size register pool, including the
    // `PHYS_REGS_X64.to_vec()` branch.  Charge the largest pool before either
    // the recursive pass or the vector allocation runs; an empty function must
    // not bypass allocation accounting merely because its interval lists are
    // empty.
    account.charge_work(PHYS_REGS_X64.len())?;
    account.charge_allocation(
        PHYS_REGS_X64.len(),
        std::mem::size_of::<u8>(),
    )?;
    let mut free_regs: Vec<u8> = if {
        account.charge_bool_pass(&analysis)?;
        contains_par_reduce(&func.body)
    } {
        PHYS_REGS_X64.to_vec()
    } else if allow_leaf_r8_r9 && allow_leaf_rsi_rdi {
        if matches!(target, TargetOs::LinuxX86_64) {
            // Prefer zero-cost caller-saved `r8, r9, rdi, rsi` FIRST in SysV pure leaves!
            vec![8, 9, 7, 6, 12, 13, 14, 15, 3]
        } else {
            vec![8, 9, 12, 13, 14, 15, 3, 6, 7]
        }
    } else if allow_leaf_r8_r9 {
        // Pure leaf with fat `(rdi, rsi)` param: allocate zero-save `r8, r9` while keeping `(rdi, rsi)` live!
        vec![8, 9, 12, 13, 14, 15, 3]
    } else if allow_leaf_rsi_rdi {
        if matches!(target, TargetOs::LinuxX86_64) {
            vec![7, 6, 12, 13, 14, 15, 3]
        } else {
            vec![12, 13, 14, 15, 3, 6, 7]
        }
    } else {
        vec![12, 13, 14, 15, 3] // `r12, r13, r14, r15, rbx` (5 physical callee-saved GPRs!)
    };
    free_regs.reverse(); // pop zero-cost leaf regs (`r8, r9, ...`) first, then `r12..r15, rbx`

    for iv in &scalar_intervals {
        // Expire old intervals (`active_iv.end < iv.start`, or `==` when coalescing last-use `Var(src)`!)
        let mut i = 0;
        while i < active.len() {
            if active[i].0.end < iv.start
                || (active[i].0.end == iv.start && iv.copy_hint_slot == Some(active[i].0.slot))
            {
                let (_, freed_reg) = active.remove(i);
                free_regs.push(freed_reg);
            } else {
                i += 1;
            }
        }

        // Move Coalescing preference: if `copy_hint_slot` already had a physical register that is now free, reuse it!
        let mut chosen_reg = None;
        if let Some(src_slot) = iv.copy_hint_slot {
            if let Some(&hint_reg) = plan.reg_of_slot.get(&src_slot) {
                if let Some(idx) = free_regs.iter().position(|&r| r == hint_reg) {
                    chosen_reg = Some(free_regs.remove(idx));
                    plan.coalesced_moves += 1;
                }
            }
        }

        if chosen_reg.is_none() {
            // Zero-cost caller-saved leaf registers (`r8, r9`, plus `rdi, rsi` on SysV) cost 0 push/pop,
            // so allocate them whenever `hotness >= 1`! True callee-saved regs require `hotness >= 8`.
            if iv.hotness_score >= 8 {
                chosen_reg = free_regs.pop();
            } else if iv.hotness_score >= 1 {
                if let Some(pos_free) = free_regs.iter().rposition(|&r| is_caller_saved_leaf_reg(r))
                {
                    chosen_reg = Some(free_regs.remove(pos_free));
                }
            }
        }

        if let Some(reg) = chosen_reg {
            plan.reg_of_slot.insert(iv.slot, reg);
            if !is_caller_saved_leaf_reg(reg) && !plan.used_callee_saved.contains(&reg) {
                plan.used_callee_saved.push(reg);
            }
            active.push((iv.clone(), reg));
        } else if !active.is_empty() {
            // Spill heuristic: if `iv` is much hotter than the coldest active interval, evict the coldest!
            if let Some((cold_idx, _)) = active
                .iter()
                .enumerate()
                .min_by_key(|(_, (aiv, _))| aiv.hotness_score)
            {
                if iv.hotness_score > active[cold_idx].0.hotness_score.saturating_mul(4) {
                    let (evicted, stolen_reg) = active.remove(cold_idx);
                    plan.reg_of_slot.remove(&evicted.slot);
                    plan.reg_of_slot.insert(iv.slot, stolen_reg);
                    active.push((iv.clone(), stolen_reg));
                }
            }
        }
    }
    account.charge_work(plan.used_callee_saved.len())?;
    plan.used_callee_saved.sort_unstable();

    // Dedicated Poletto–Sarkar Linear-Scan for `float`/`f32` in `xmm6..xmm13` (8 dedicated FPU regs!)
    account.charge_work_product(float_intervals.len(), interval_count)?;
    account.charge_allocation(
        float_intervals.len(),
        std::mem::size_of::<(LiveInterval, u8)>(),
    )?;
    account.charge_allocation(func.locals.len(), std::mem::size_of::<(usize, u8)>())?;
    account.charge_allocation(func.locals.len(), std::mem::size_of::<u8>())?;
    let mut active_xmm: Vec<(LiveInterval, u8)> = Vec::new();
    // The XMM pool is constructed even when there are no floating-point
    // intervals, so it needs its own pre-allocation and work charges as well.
    account.charge_work(8)?;
    account.charge_allocation(8, std::mem::size_of::<u8>())?;
    let mut free_xmm: Vec<u8> = (6..=13).rev().collect(); // pop `xmm6` first .. `xmm13`
    let mut used_xmm: Vec<u8> = Vec::new();

    for iv in &float_intervals {
        let mut i = 0;
        while i < active_xmm.len() {
            if active_xmm[i].0.end < iv.start {
                let (_, freed_x) = active_xmm.remove(i);
                free_xmm.push(freed_x);
            } else {
                i += 1;
            }
        }
        let mut chosen_xmm = None;
        if let Some(src_slot) = iv.copy_hint_slot {
            if let Some(&hx) = plan.xmm_of_slot.get(&src_slot) {
                if let Some(idx) = free_xmm.iter().position(|&r| r == hx) {
                    chosen_xmm = Some(free_xmm.remove(idx));
                    plan.coalesced_moves += 1;
                }
            }
        }
        if chosen_xmm.is_none() && iv.hotness_score >= 4 {
            chosen_xmm = free_xmm.pop();
        }
        if let Some(xreg) = chosen_xmm {
            plan.xmm_of_slot.insert(iv.slot, xreg);
            if !used_xmm.contains(&xreg) {
                used_xmm.push(xreg);
            }
            active_xmm.push((iv.clone(), xreg));
        } else if !active_xmm.is_empty() {
            if let Some((cold_idx, _)) = active_xmm
                .iter()
                .enumerate()
                .min_by_key(|(_, (aiv, _))| aiv.hotness_score)
            {
                if iv.hotness_score > active_xmm[cold_idx].0.hotness_score.saturating_mul(4) {
                    let (evicted, stolen_x) = active_xmm.remove(cold_idx);
                    plan.xmm_of_slot.remove(&evicted.slot);
                    plan.xmm_of_slot.insert(iv.slot, stolen_x);
                    active_xmm.push((iv.clone(), stolen_x));
                }
            }
        }
    }
    account.charge_work(used_xmm.len())?;
    used_xmm.sort_unstable();

    // Stack-Slot Live-Range Coloring for all remaining locals!
    // Reserve space below `rbp` first for saved callee-saved GPRs (`used_callee_saved.len() * 8`)
    let mut current_offset: i32 = (plan.used_callee_saved.len() as i32) * 8;
    // Save used `xmm6..xmm13` slots (16B on Win64 per ABI, 8B on SysV so nested Golda calls preserve XMM6..13!)
    let xmm_slot_bytes = if matches!(target, TargetOs::WindowsX86_64) {
        16
    } else {
        8
    };
    account.charge_work(used_xmm.len())?;
    account.charge_allocation(used_xmm.len(), std::mem::size_of::<(u8, i32)>())?;
    for &xr in &used_xmm {
        if xmm_slot_bytes == 16 && current_offset % 16 != 0 {
            current_offset += 8;
        }
        current_offset += xmm_slot_bytes;
        plan.xmm_save_rbp_off.push((xr, current_offset));
    }

    // Pool of reusable 1-qword scalar stack offsets `(offset, last_end_pos)`
    account.charge_allocation(
        func.locals.len(),
        std::mem::size_of::<(i32, usize)>(),
    )?;
    account.charge_allocation(
        func.locals.len(),
        std::mem::size_of::<(usize, i32)>(),
    )?;
    account.charge_allocation(
        func.locals.len(),
        std::mem::size_of::<(usize, (usize, usize))>(),
    )?;
    let mut reusable_scalar_slots: Vec<(i32, usize)> = Vec::new();

    // Build quick lookup of `(start, end)` per slot
    let mut range_map: HashMap<usize, (usize, usize)> = HashMap::new();
    account.charge_work(scalar_intervals.len())?;
    for iv in &scalar_intervals {
        range_map.insert(iv.slot, (iv.start, iv.end));
    }
    account.charge_work(float_intervals.len())?;
    for iv in &float_intervals {
        range_map.insert(iv.slot, (iv.start, iv.end));
    }

    account.charge_work(func.locals.len())?;
    account.charge_work_product(func.locals.len(), func.locals.len())?;
    for (slot_idx, loc) in func.locals.iter().enumerate() {
        if loc.qword_count == 0
            || plan.reg_of_slot.contains_key(&slot_idx)
            || plan.xmm_of_slot.contains_key(&slot_idx)
        {
            continue;
        }
        if loc.qword_count == 1 {
            if let Some(&(s_pos, e_pos)) = range_map.get(&slot_idx) {
                // Can we reuse an expired 8-byte stack slot?
                if let Some(entry) = reusable_scalar_slots
                    .iter_mut()
                    .find(|(_, prev_end)| *prev_end < s_pos)
                {
                    plan.stack_offset_of_slot.insert(slot_idx, entry.0);
                    entry.1 = e_pos;
                    plan.colored_slots_saved += 1;
                    continue;
                }
                current_offset += 8;
                plan.stack_offset_of_slot.insert(slot_idx, current_offset);
                reusable_scalar_slots.push((current_offset, e_pos));
                continue;
            } else if slot_idx >= func.params.len() && {
                account.charge_bool_pass(&analysis)?;
                !stmts_touch_slot(&func.body, slot_idx)
            } {
                // Completely dead/forwarded scalar local: needs zero stack space!
                continue;
            }
        } else if slot_idx >= func.params.len() && {
                account.charge_bool_pass(&analysis)?;
                !stmts_touch_slot(&func.body, slot_idx)
            } {
            // Unreferenced temporary aggregate/array/slice slot (e.g. redirected `ArrayRepeat` / `ArrayLit`): zero stack space!
            continue;
        } else if matches!(target, TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64)
            && func.name != "main"
            && plan.is_pure_leaf
            && !allow_leaf_rsi_rdi
            && !plan.reg_of_slot.values().any(|&r| matches!(r, 6 | 7))
            && {
                account.charge_bool_pass(&analysis)?;
                !stmts_clobber_rsi_rdi(&func.body)
            }
            && func
                .params
                .first()
                .is_some_and(|(_, ty, ps)| *ps == slot_idx && matches!(ty, Type::Str))
            && {
                account.charge_bool_pass(&analysis)?;
                !stmts_write_slot_regalloc(&func.body, slot_idx)
            }
        {
            // Immutable pure-leaf `str` param 0 stays pinned in `(rdi, rsi)` with zero stack space
            // (reads `rdi`/`rsi` without modifying them — 100% safe on both SysV and Win64!).
            continue;
        }
        // Multi-qword arrays/structs or un-ranged slots: align large arrays (`>= 4` qwords = 32B) to 16B
        // to avoid split-cacheline / 4K-aliasing penalties (Item #21)!
        let bytes = (loc.qword_count.max(1) as i32) * 8;
        if loc.qword_count >= 4 && current_offset % 16 != 0 {
            current_offset += 8;
        }
        current_offset += bytes;
        plan.stack_offset_of_slot.insert(slot_idx, current_offset);
    }

    let aligned_bytes = (current_offset + 15) & !15;
    // SysV AMD64 ABI guarantees 128 bytes below `rsp` ("Red Zone") are untouched by signals/interrupts!
    // On Windows x64, there is no Red Zone for `aligned_bytes > 0`, BUT when `aligned_bytes == 0`
    // (pure register leaf touching 0 stack bytes and 0 non-volatile regs), shrink-wrapping is 100% valid on Win64 too!
    if matches!(target, TargetOs::LinuxX86_64)
        && plan.is_pure_leaf
        && plan.used_callee_saved.is_empty()
        && plan.xmm_save_rbp_off.is_empty()
        && aligned_bytes <= 128
    {
        plan.uses_sysv_red_zone = true;
        plan.frame_bytes = 0;
        if aligned_bytes == 0 && {
            account.charge_bool_pass(&analysis)?;
            !contains_tail_call(&func.body)
        } {
            plan.shrink_wrapped_prologue = true;
        }
    } else if matches!(target, TargetOs::WindowsX86_64)
        && func.name != "main"
        && plan.is_pure_leaf
        && plan.used_callee_saved.is_empty()
        && plan.xmm_save_rbp_off.is_empty()
        && aligned_bytes == 0
        && {
            account.charge_bool_pass(&analysis)?;
            !contains_tail_call(&func.body)
        }
    {
        plan.frame_bytes = 0;
        plan.shrink_wrapped_prologue = true;
    } else {
        plan.frame_bytes = aligned_bytes;
    }

    account.ensure_ok()?;
    Ok(plan)
}

fn stmts_write_slot_regalloc(stmts: &[SirStmt], target: usize) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => *slot == target,
        SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
            *base_slot == target
        }
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            stmts_write_slot_regalloc(then_body, target)
                || stmts_write_slot_regalloc(else_body, target)
        }
        SirStmt::While { body, .. } => stmts_write_slot_regalloc(body, target),
        SirStmt::ForRange {
            iter_slot, body, ..
        } => *iter_slot == target || stmts_write_slot_regalloc(body, target),
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            cases
                .iter()
                .any(|(_, b)| stmts_write_slot_regalloc(b, target))
                || stmts_write_slot_regalloc(default_body, target)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks
            .iter()
            .any(|b| stmts_write_slot_regalloc(&b.stmts, target)),
        _ => false,
    })
}

fn touch_slot(
    intervals: &mut HashMap<usize, LiveInterval>,
    slot: usize,
    pos: usize,
    weight: u64,
) {
    let entry = intervals.entry(slot).or_insert(LiveInterval {
        slot,
        start: pos,
        end: pos,
        hotness_score: 0,
        remat_const: None,
        copy_hint_slot: None,
    });
    entry.start = entry.start.min(pos);
    entry.end = entry.end.max(pos);
    entry.hotness_score = entry.hotness_score.saturating_add(weight);
}

fn scan_liveness_expr(
    e: &SirExpr,
    weight: u64,
    pos: &mut usize,
    intervals: &mut HashMap<usize, LiveInterval>,
    has_calls: &mut bool,
) {
    *pos += 1;
    match e {
        SirExpr::Var(s) => touch_slot(intervals, *s, *pos, weight),
        SirExpr::Await { future_slot } => touch_slot(intervals, *future_slot, *pos, weight),
        SirExpr::Index { base_slot, idx, .. } => {
            touch_slot(intervals, *base_slot, *pos, weight);
            scan_liveness_expr(idx, weight, pos, intervals, has_calls);
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            touch_slot(intervals, *base_slot, *pos, weight);
            scan_liveness_expr(idx, weight, pos, intervals, has_calls);
            scan_liveness_expr(fallback, weight, pos, intervals, has_calls);
        }
        SirExpr::FieldLoad { base_slot, .. } => touch_slot(intervals, *base_slot, *pos, weight),
        SirExpr::ArrayLit { slot, elems } => {
            touch_slot(intervals, *slot, *pos, weight);
            for el in elems {
                scan_liveness_expr(el, weight, pos, intervals, has_calls);
            }
        }
        SirExpr::ArrayRepeat { slot, val, .. } => {
            touch_slot(intervals, *slot, *pos, weight);
            scan_liveness_expr(val, weight, pos, intervals, has_calls);
        }
        SirExpr::StructLit { slot, fields } => {
            touch_slot(intervals, *slot, *pos, weight);
            for f in fields {
                scan_liveness_expr(f, weight, pos, intervals, has_calls);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::ClosedFormSquareSum { end: a }
        | SirExpr::ClosedFormXorZeroToN { end: a } => {
            scan_liveness_expr(a, weight, pos, intervals, has_calls);
        }
        SirExpr::ClosedFormLinearSum { start, end, .. } => {
            scan_liveness_expr(start, weight, pos, intervals, has_calls);
            scan_liveness_expr(end, weight, pos, intervals, has_calls);
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            scan_liveness_expr(lhs, weight, pos, intervals, has_calls);
            scan_liveness_expr(rhs, weight, pos, intervals, has_calls);
        }
        SirExpr::RuntimeDivMagic {
            dividend,
            divisor,
            mul_slot,
            shift_slot,
        } => {
            touch_slot(intervals, *mul_slot, *pos, weight);
            touch_slot(intervals, *shift_slot, *pos, weight);
            scan_liveness_expr(dividend, weight, pos, intervals, has_calls);
            scan_liveness_expr(divisor, weight, pos, intervals, has_calls);
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            scan_liveness_expr(a, weight, pos, intervals, has_calls);
            scan_liveness_expr(b, weight, pos, intervals, has_calls);
            scan_liveness_expr(c, weight, pos, intervals, has_calls);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                scan_liveness_expr(b, weight, pos, intervals, has_calls);
            }
            scan_liveness_expr(index, weight, pos, intervals, has_calls);
        }
        SirExpr::Call { args, .. } => {
            *has_calls = true;
            for a in args {
                scan_liveness_expr(a, weight, pos, intervals, has_calls);
            }
        }
        SirExpr::StdCall { func: sfn, args } => {
            let inline_pure = matches!(
                sfn,
                crate::stdlib::StdFn::StrLen
                    | crate::stdlib::StdFn::SliceLen
                    | crate::stdlib::StdFn::BlackBox
            ) || (matches!(sfn, crate::stdlib::StdFn::StrByteAt)
                && matches!(args.first(), Some(SirExpr::Var(_))));
            if !inline_pure {
                *has_calls = true;
            }
            for a in args {
                scan_liveness_expr(a, weight, pos, intervals, has_calls);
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
            *has_calls = true;
            scan_liveness_expr(start, weight, pos, intervals, has_calls);
            scan_liveness_expr(end, weight, pos, intervals, has_calls);
            scan_liveness_expr(init, weight, pos, intervals, has_calls);
            touch_slot(intervals, *iter_slot, *pos, weight * 16);
            scan_liveness_expr(body_expr, weight * 16, pos, intervals, has_calls);
        }
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => {}
    }
}

fn scan_liveness_stmts(
    stmts: &[SirStmt],
    weight: u64,
    pos: &mut usize,
    intervals: &mut HashMap<usize, LiveInterval>,
    has_calls: &mut bool,
) {
    for st in stmts {
        *pos += 1;
        match st {
            SirStmt::Let { slot, init } => {
                scan_liveness_expr(init, weight, pos, intervals, has_calls);
                touch_slot(intervals, *slot, *pos, weight);
                if let SirExpr::Var(src) = init {
                    if let Some(iv) = intervals.get_mut(slot) {
                        iv.copy_hint_slot = Some(*src);
                    }
                } else if let SirExpr::Int(c) = init {
                    if let Some(iv) = intervals.get_mut(slot) {
                        iv.remat_const = Some(*c);
                    }
                }
            }
            SirStmt::Assign { slot, val } => {
                scan_liveness_expr(val, weight, pos, intervals, has_calls);
                touch_slot(intervals, *slot, *pos, weight);
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                touch_slot(intervals, *base_slot, *pos, weight);
                scan_liveness_expr(idx, weight, pos, intervals, has_calls);
                scan_liveness_expr(val, weight, pos, intervals, has_calls);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                touch_slot(intervals, *base_slot, *pos, weight);
                scan_liveness_expr(val, weight, pos, intervals, has_calls);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                scan_liveness_expr(e, weight, pos, intervals, has_calls);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                scan_liveness_expr(cond, weight, pos, intervals, has_calls);
                scan_liveness_stmts(then_body, weight, pos, intervals, has_calls);
                scan_liveness_stmts(else_body, weight, pos, intervals, has_calls);
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                let loop_start_pos = *pos;
                let inner_w = weight.saturating_mul(16);
                scan_liveness_expr(start, weight, pos, intervals, has_calls);
                scan_liveness_expr(end, inner_w, pos, intervals, has_calls);
                touch_slot(intervals, *iter_slot, *pos, inner_w);
                scan_liveness_stmts(body, inner_w, pos, intervals, has_calls);
                *pos += 1;
                let loop_end_pos = *pos;
                // `*iter_slot` is incremented and compared at the bottom of every iteration!
                touch_slot(intervals, *iter_slot, loop_end_pos, inner_w);
                // Extend any variable live across the loop header so it stays live for the entire loop!
                let mut live_in_loop = HashSet::new();
                crate::ssa_opt::collect_read_slots_expr(end, &mut live_in_loop);
                crate::ssa_opt::collect_read_slots_stmts(body, &mut live_in_loop);
                live_in_loop.insert(*iter_slot);
                for s in live_in_loop {
                    if let Some(iv) = intervals.get_mut(&s) {
                        if iv.start <= loop_start_pos {
                            iv.end = iv.end.max(loop_end_pos);
                        }
                    }
                }
            }
            SirStmt::While { cond, body } => {
                let loop_start_pos = *pos;
                let inner_w = weight.saturating_mul(16);
                scan_liveness_expr(cond, inner_w, pos, intervals, has_calls);
                scan_liveness_stmts(body, inner_w, pos, intervals, has_calls);
                let loop_end_pos = *pos + 1;
                let mut live_in_loop = HashSet::new();
                crate::ssa_opt::collect_read_slots_expr(cond, &mut live_in_loop);
                crate::ssa_opt::collect_read_slots_stmts(body, &mut live_in_loop);
                for s in live_in_loop {
                    if let Some(iv) = intervals.get_mut(&s) {
                        if iv.start <= loop_start_pos {
                            iv.end = iv.end.max(loop_end_pos);
                        }
                    }
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                scan_liveness_expr(scrut, weight, pos, intervals, has_calls);
                for (_, cb) in cases {
                    scan_liveness_stmts(cb, weight, pos, intervals, has_calls);
                }
                scan_liveness_stmts(default_body, weight, pos, intervals, has_calls);
            }
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                ..
            } => {
                touch_slot(intervals, *dst_slot, *pos, weight * 16);
                touch_slot(intervals, *src_a, *pos, weight * 16);
                if let Some(sb) = src_b {
                    touch_slot(intervals, *sb, *pos, weight * 16);
                }
                if let Some(ls) = kind.dyn_len_slot() {
                    touch_slot(intervals, ls, *pos, weight * 16);
                }
            }
            SirStmt::Prefetch { base_slot, idx } => {
                touch_slot(intervals, *base_slot, *pos, weight);
                scan_liveness_expr(idx, weight, pos, intervals, has_calls);
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    scan_liveness_expr(a, weight * 8, pos, intervals, has_calls);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                let cfg_start_pos = *pos;
                let has_cycle = blocks.iter().any(|b| match &b.term {
                    SirCfgTerm::Jump(dst) => *dst <= b.id,
                    SirCfgTerm::Branch {
                        then_bb, else_bb, ..
                    } => *then_bb <= b.id || *else_bb <= b.id,
                    _ => false,
                });
                let inner_w = if has_cycle {
                    weight.saturating_mul(16)
                } else {
                    weight
                };
                for b in blocks {
                    scan_liveness_stmts(&b.stmts, inner_w, pos, intervals, has_calls);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            scan_liveness_expr(cond, inner_w, pos, intervals, has_calls);
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            scan_liveness_expr(e, inner_w, pos, intervals, has_calls);
                        }
                        _ => {}
                    }
                }
                let cfg_end_pos = *pos + 1;
                if has_cycle {
                    let mut touched_in_cfg = HashSet::new();
                    for b in blocks {
                        crate::ssa_opt::collect_read_slots_stmts(&b.stmts, &mut touched_in_cfg);
                        match &b.term {
                            SirCfgTerm::Branch { cond, .. } => {
                                crate::ssa_opt::collect_read_slots_expr(cond, &mut touched_in_cfg);
                            }
                            SirCfgTerm::Return(Some(e)) => {
                                crate::ssa_opt::collect_read_slots_expr(e, &mut touched_in_cfg);
                            }
                            _ => {}
                        }
                    }
                    for s in touched_in_cfg {
                        if let Some(iv) = intervals.get_mut(&s) {
                            iv.start = iv.start.min(cfg_start_pos);
                            iv.end = iv.end.max(cfg_end_pos);
                        }
                    }
                }
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => {}
        }
    }
}

fn contains_tail_call(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::TailCallSelf { .. } => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => contains_tail_call(then_body) || contains_tail_call(else_body),
        SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => contains_tail_call(body),
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => cases.iter().any(|(_, b)| contains_tail_call(b)) || contains_tail_call(default_body),
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| contains_tail_call(&b.stmts)),
        _ => false,
    })
}

fn expr_has_par_reduce(e: &SirExpr) -> bool {
    match e {
        SirExpr::ParReduce { .. } => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => expr_has_par_reduce(a),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => expr_has_par_reduce(lhs) || expr_has_par_reduce(rhs),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        }
        | SirExpr::Fma {
            a: cond,
            b: then_val,
            c: else_val,
        } => {
            expr_has_par_reduce(cond)
                || expr_has_par_reduce(then_val)
                || expr_has_par_reduce(else_val)
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            args.iter().any(expr_has_par_reduce)
        }
        _ => false,
    }
}

fn contains_par_reduce(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Let { init: e, .. }
        | SirStmt::Assign { val: e, .. }
        | SirStmt::Expr(e)
        | SirStmt::Return(Some(e)) => expr_has_par_reduce(e),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_has_par_reduce(cond)
                || contains_par_reduce(then_body)
                || contains_par_reduce(else_body)
        }
        SirStmt::While { cond, body } => expr_has_par_reduce(cond) || contains_par_reduce(body),
        SirStmt::ForRange {
            start, end, body, ..
        } => expr_has_par_reduce(start) || expr_has_par_reduce(end) || contains_par_reduce(body),
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_has_par_reduce(scrut)
                || cases.iter().any(|(_, b)| contains_par_reduce(b))
                || contains_par_reduce(default_body)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
            contains_par_reduce(&b.stmts)
                || match &b.term {
                    SirCfgTerm::Branch { cond, .. } => expr_has_par_reduce(cond),
                    SirCfgTerm::Return(Some(e)) => expr_has_par_reduce(e),
                    _ => false,
                }
        }),
        _ => false,
    })
}

fn expr_clobbers_rsi_rdi(e: &SirExpr) -> bool {
    match e {
        SirExpr::Index { .. }
        | SirExpr::SafeGetOr { .. }
        | SirExpr::ArrayRepeat { .. }
        | SirExpr::Call { .. }
        | SirExpr::ParReduce { .. } => true,
        SirExpr::StdCall { func: sfn, args } => {
            if matches!(
                sfn,
                crate::stdlib::StdFn::StrLen
                    | crate::stdlib::StdFn::SliceLen
                    | crate::stdlib::StdFn::BlackBox
                    | crate::stdlib::StdFn::StrByteAt
            ) {
                args.iter().any(expr_clobbers_rsi_rdi)
            } else {
                true
            }
        }
        SirExpr::ArrayLit { elems, .. } => elems.iter().any(expr_clobbers_rsi_rdi),
        SirExpr::StructLit { fields, .. } => fields.iter().any(expr_clobbers_rsi_rdi),
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::ClosedFormSquareSum { end: a }
        | SirExpr::ClosedFormXorZeroToN { end: a } => expr_clobbers_rsi_rdi(a),
        SirExpr::ClosedFormLinearSum { start, end, .. } => {
            expr_clobbers_rsi_rdi(start) || expr_clobbers_rsi_rdi(end)
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => expr_clobbers_rsi_rdi(lhs) || expr_clobbers_rsi_rdi(rhs),
        SirExpr::RuntimeDivMagic {
            dividend, divisor, ..
        } => expr_clobbers_rsi_rdi(dividend) || expr_clobbers_rsi_rdi(divisor),
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => expr_clobbers_rsi_rdi(a) || expr_clobbers_rsi_rdi(b) || expr_clobbers_rsi_rdi(c),
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_some_and(|b| expr_clobbers_rsi_rdi(b))
                || expr_clobbers_rsi_rdi(index)
        }
        _ => false,
    }
}

pub(crate) fn stmts_clobber_rsi_rdi(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::IndexAssign { .. }
        | SirStmt::SimdVecLoop { .. }
        | SirStmt::Prefetch { .. }
        | SirStmt::TailCallSelf { .. } => true,
        SirStmt::Let { init: e, .. }
        | SirStmt::Assign { val: e, .. }
        | SirStmt::FieldAssign { val: e, .. }
        | SirStmt::Expr(e)
        | SirStmt::Return(Some(e)) => expr_clobbers_rsi_rdi(e),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_clobbers_rsi_rdi(cond)
                || stmts_clobber_rsi_rdi(then_body)
                || stmts_clobber_rsi_rdi(else_body)
        }
        SirStmt::While { cond, body } => {
            expr_clobbers_rsi_rdi(cond) || stmts_clobber_rsi_rdi(body)
        }
        SirStmt::ForRange {
            start, end, body, ..
        } => {
            expr_clobbers_rsi_rdi(start)
                || expr_clobbers_rsi_rdi(end)
                || stmts_clobber_rsi_rdi(body)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_clobbers_rsi_rdi(scrut)
                || cases.iter().any(|(_, b)| stmts_clobber_rsi_rdi(b))
                || stmts_clobber_rsi_rdi(default_body)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
            stmts_clobber_rsi_rdi(&b.stmts)
                || match &b.term {
                    SirCfgTerm::Branch { cond, .. } => expr_clobbers_rsi_rdi(cond),
                    SirCfgTerm::Return(Some(e)) => expr_clobbers_rsi_rdi(e),
                    _ => false,
                }
        }),
        _ => false,
    })
}

fn expr_clobbers_r8_r9(e: &SirExpr) -> bool {
    use crate::ast::BinOp;
    match e {
        SirExpr::Call { .. }
        | SirExpr::ParReduce { .. }
        | SirExpr::ClosedFormLinearSum { .. }
        | SirExpr::ClosedFormSquareSum { .. }
        | SirExpr::ClosedFormXorZeroToN { .. }
        | SirExpr::RuntimeDivMagic { .. } => true,
        SirExpr::StdCall { func: sfn, args } => {
            if matches!(
                sfn,
                crate::stdlib::StdFn::StrLen
                    | crate::stdlib::StdFn::SliceLen
                    | crate::stdlib::StdFn::BlackBox
                    | crate::stdlib::StdFn::StrByteAt
            ) {
                args.iter().any(expr_clobbers_r8_r9)
            } else {
                true
            }
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            matches!(op, BinOp::Div | BinOp::Rem | BinOp::SafeDiv)
                || expr_clobbers_r8_r9(lhs)
                || expr_clobbers_r8_r9(rhs)
        }
        SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => expr_clobbers_r8_r9(lhs) || expr_clobbers_r8_r9(rhs),
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::Index { idx: a, .. }
        | SirExpr::ArrayRepeat { val: a, .. } => expr_clobbers_r8_r9(a),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            expr_clobbers_r8_r9(idx) || expr_clobbers_r8_r9(fallback)
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => expr_clobbers_r8_r9(a) || expr_clobbers_r8_r9(b) || expr_clobbers_r8_r9(c),
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_some_and(|b| expr_clobbers_r8_r9(b)) || expr_clobbers_r8_r9(index)
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            elems.iter().any(expr_clobbers_r8_r9)
        }
        _ => false,
    }
}

fn stmts_clobber_r8_r9(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::SimdVecLoop { .. } | SirStmt::TailCallSelf { .. } | SirStmt::Switch { .. } => true,
        SirStmt::Let { init: e, .. }
        | SirStmt::Assign { val: e, .. }
        | SirStmt::FieldAssign { val: e, .. }
        | SirStmt::Expr(e)
        | SirStmt::Return(Some(e)) => expr_clobbers_r8_r9(e),
        SirStmt::IndexAssign { idx, val, .. } => {
            expr_clobbers_r8_r9(idx) || expr_clobbers_r8_r9(val)
        }
        SirStmt::Prefetch { idx, .. } => expr_clobbers_r8_r9(idx),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_clobbers_r8_r9(cond)
                || stmts_clobber_r8_r9(then_body)
                || stmts_clobber_r8_r9(else_body)
        }
        SirStmt::While { cond, body } => expr_clobbers_r8_r9(cond) || stmts_clobber_r8_r9(body),
        SirStmt::ForRange {
            start, end, body, ..
        } => {
            expr_clobbers_r8_r9(start)
                || expr_clobbers_r8_r9(end)
                || stmts_clobber_r8_r9(body)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
            stmts_clobber_r8_r9(&b.stmts)
                || match &b.term {
                    SirCfgTerm::Branch { cond, .. } => expr_clobbers_r8_r9(cond),
                    SirCfgTerm::Return(Some(e)) => expr_clobbers_r8_r9(e),
                    _ => false,
                }
        }),
        _ => false,
    })
}

fn expr_touches_slot(e: &SirExpr, target: usize) -> bool {
    match e {
        SirExpr::Var(s) => *s == target,
        SirExpr::Index { base_slot, idx, .. } => {
            *base_slot == target || expr_touches_slot(idx, target)
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            *base_slot == target
                || expr_touches_slot(idx, target)
                || expr_touches_slot(fallback, target)
        }
        SirExpr::FieldLoad { base_slot, .. } => *base_slot == target,
        SirExpr::ArrayLit { slot, elems } | SirExpr::StructLit { slot, fields: elems } => {
            *slot == target || elems.iter().any(|x| expr_touches_slot(x, target))
        }
        SirExpr::ArrayRepeat { slot, val, .. } => {
            *slot == target || expr_touches_slot(val, target)
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::ClosedFormSquareSum { end: a }
        | SirExpr::ClosedFormXorZeroToN { end: a } => expr_touches_slot(a, target),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::ClosedFormLinearSum {
            start: lhs,
            end: rhs,
            ..
        } => expr_touches_slot(lhs, target) || expr_touches_slot(rhs, target),
        SirExpr::RuntimeDivMagic {
            dividend,
            divisor,
            mul_slot,
            shift_slot,
        } => {
            *mul_slot == target
                || *shift_slot == target
                || expr_touches_slot(dividend, target)
                || expr_touches_slot(divisor, target)
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            expr_touches_slot(a, target)
                || expr_touches_slot(b, target)
                || expr_touches_slot(c, target)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_some_and(|b| expr_touches_slot(b, target))
                || expr_touches_slot(index, target)
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            args.iter().any(|x| expr_touches_slot(x, target))
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            *iter_slot == target
                || expr_touches_slot(start, target)
                || expr_touches_slot(end, target)
                || expr_touches_slot(init, target)
                || expr_touches_slot(body_expr, target)
        }
        _ => false,
    }
}

fn stmts_touch_slot(stmts: &[SirStmt], target: usize) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Let { slot, init } => *slot == target || expr_touches_slot(init, target),
        SirStmt::Assign { slot, val } => *slot == target || expr_touches_slot(val, target),
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => {
            *base_slot == target
                || expr_touches_slot(idx, target)
                || expr_touches_slot(val, target)
        }
        SirStmt::FieldAssign { base_slot, val, .. } => {
            *base_slot == target || expr_touches_slot(val, target)
        }
        SirStmt::Prefetch { base_slot, idx } => {
            *base_slot == target || expr_touches_slot(idx, target)
        }
        SirStmt::Expr(e) | SirStmt::Return(Some(e)) => expr_touches_slot(e, target),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_touches_slot(cond, target)
                || stmts_touch_slot(then_body, target)
                || stmts_touch_slot(else_body, target)
        }
        SirStmt::While { cond, body } => {
            expr_touches_slot(cond, target) || stmts_touch_slot(body, target)
        }
        SirStmt::ForRange {
            iter_slot,
            start,
            end,
            body, ..
        } => {
            *iter_slot == target
                || expr_touches_slot(start, target)
                || expr_touches_slot(end, target)
                || stmts_touch_slot(body, target)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_touches_slot(scrut, target)
                || cases.iter().any(|(_, b)| stmts_touch_slot(b, target))
                || stmts_touch_slot(default_body, target)
        }
        SirStmt::SimdVecLoop {
            kind,
            dst_slot,
            src_a,
            src_b,
            ..
        } => {
            *dst_slot == target
                || *src_a == target
                || src_b.is_some_and(|b| b == target)
                || kind.dyn_len_slot().is_some_and(|l| l == target)
        }
        SirStmt::TailCallSelf { args } => args.iter().any(|a| expr_touches_slot(a, target)),
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
            stmts_touch_slot(&b.stmts, target)
                || match &b.term {
                    SirCfgTerm::Branch { cond, .. } => expr_touches_slot(cond, target),
                    SirCfgTerm::Return(Some(e)) => expr_touches_slot(e, target),
                    _ => false,
                }
        }),
        _ => false,
    })
}


#[cfg(test)]
mod r19_budget_tests {
    use super::*;
    use crate::ast::{LocalSlot, UnaryOp};
    use crate::input_budgets::InvocationBudgetLimits;

    fn nested_function(nesting: usize) -> SirFunc {
        let mut expr = SirExpr::Int(1);
        for _ in 0..nesting {
            expr = SirExpr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
            };
        }
        SirFunc {
            name: "r19_budget_fixture".into(),
            params: vec![],
            ret_ty: Type::int(),
            is_pure: true,
            is_async: false,
            locals: vec![LocalSlot {
                name: "x".into(),
                ty: Type::int(),
                qword_count: 1,
            }],
            body: vec![SirStmt::Return(Some(expr))],
            span: Span::new(0, 1),
        }
    }

    fn limits_with(measured: &InvocationBudget, kind: &str, delta: isize) -> InvocationBudgetLimits {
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
    fn budgeted_plan_is_legacy_plan() {
        let func = nested_function(3);
        let legacy = allocate_registers_and_frame(&func, TargetOs::LinuxX86_64);
        let mut budget = InvocationBudget::new();
        let budgeted = allocate_registers_and_frame_with_budget(
            &func,
            TargetOs::LinuxX86_64,
            &mut budget,
        )
        .unwrap();
        assert_eq!(legacy, budgeted);
        assert!(budget.failure().is_none());
    }

    #[test]
    fn node_work_and_allocation_exact_boundaries() {
        let func = nested_function(3);
        for kind in ["nodes", "work", "allocation"] {
            let mut measured = InvocationBudget::new();
            allocate_registers_and_frame_with_budget(&func, TargetOs::LinuxX86_64, &mut measured)
                .unwrap();
            let snapshot = measured.snapshot();
            let exact = match kind {
                "nodes" => snapshot.4 as u128,
                "work" => snapshot.6 as u128,
                "allocation" => snapshot.7 as u128,
                _ => unreachable!(),
            };
            assert!(exact > 0, "{kind} fixture must exercise accounting");

            let mut exact_budget = InvocationBudget::with_limits(limits_with(&measured, kind, 0));
            allocate_registers_and_frame_with_budget(&func, TargetOs::LinuxX86_64, &mut exact_budget)
                .unwrap();

            let mut below = InvocationBudget::with_limits(limits_with(&measured, kind, -1));
            let error = allocate_registers_and_frame_with_budget(
                &func,
                TargetOs::LinuxX86_64,
                &mut below,
            )
            .unwrap_err();
            assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
            assert!(below.failure().is_some());

            let mut above = InvocationBudget::with_limits(limits_with(&measured, kind, 1));
            allocate_registers_and_frame_with_budget(&func, TargetOs::LinuxX86_64, &mut above)
                .unwrap();
        }
    }

    #[test]
    fn empty_function_charges_fixed_register_pools() {
        let mut func = nested_function(0);
        func.body.clear();
        func.locals.clear();
        let legacy = allocate_registers_and_frame(&func, TargetOs::LinuxX86_64);
        let measured = InvocationBudget::new();
        let budgeted = allocate_registers_and_frame_with_budget(
            &func,
            TargetOs::LinuxX86_64,
            &measured,
        )
        .unwrap();
        assert_eq!(legacy, budgeted);
        assert!(measured.snapshot().7 > 0, "fixed register pools must be charged");

        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = 0;
        let budget = InvocationBudget::with_limits(limits);
        let error = allocate_registers_and_frame_with_budget(
            &func,
            TargetOs::LinuxX86_64,
            &budget,
        )
        .unwrap_err();
        assert_eq!(error.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
        assert!(budget.failure().is_some());
    }

    #[test]
    fn depth_exact_boundaries_and_sticky_exhaustion() {
        let nesting = 3;
        let func = nested_function(nesting);
        let depth = nesting + 3; // function, statement, nested expressions, and leaf
        for delta in [-1, 0, 1] {
            let mut limits = InvocationBudgetLimits::default();
            limits.nesting_depth = (depth as isize + delta) as usize;
            let mut budget = InvocationBudget::with_limits(limits);
            let result = allocate_registers_and_frame_with_budget(
                &func,
                TargetOs::LinuxX86_64,
                &mut budget,
            );
            if delta < 0 {
                assert_eq!(
                    result.unwrap_err().code,
                    crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE
                );
                let first = budget.failure().unwrap();
                let second = allocate_registers_and_frame_with_budget(
                    &func,
                    TargetOs::LinuxX86_64,
                    &mut budget,
                )
                .unwrap_err();
                assert_eq!(second.code, crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE);
                assert_eq!(budget.failure(), Some(first));
            } else {
                result.unwrap();
            }
        }
    }
}
