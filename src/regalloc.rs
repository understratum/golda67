use std::collections::{HashMap, HashSet};

use crate::ast::{SirExpr, SirFunc, SirStmt, TargetOs, Type};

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

#[derive(Debug, Clone, Default)]
pub struct RegAllocPlan {
    /// Maps `local_slot -> physical x86_64 register encoding (12=r12, 13=r13, 14=r14, 15=r15)`
    pub reg_of_slot: HashMap<usize, u8>,
    /// Ordered list of physical callee-saved registers actually used (minimal prologue/epilogue!)
    pub used_callee_saved: Vec<u8>,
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

/// Runs Poletto–Sarkar Linear-Scan Register Allocation + Move Coalescing + Stack-Slot Coloring +
/// Shrink-Wrapping + SysV 128B Red-Zone Analysis (`src/regalloc.rs`, Items #2 & #16).
pub fn allocate_registers_and_frame(func: &SirFunc, target: TargetOs) -> RegAllocPlan {
    let mut plan = RegAllocPlan::default();
    let mut pos = 0usize;
    let mut intervals: HashMap<usize, LiveInterval> = HashMap::new();
    let mut has_calls_or_syscalls = false;

    // Parameters are live from instruction 0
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

    scan_liveness_stmts(
        &func.body,
        1,
        &mut pos,
        &mut intervals,
        &mut has_calls_or_syscalls,
    );
    plan.is_pure_leaf = !has_calls_or_syscalls;

    if contains_tail_call(&func.body) {
        let end_all = pos + 2;
        for iv in intervals.values_mut() {
            iv.start = 0;
            iv.end = end_all;
        }
    }

    // Collect candidate scalar slots (`qword_count == 1`, non-aggregate, non-Array, non-Str)
    let mut scalar_intervals: Vec<LiveInterval> = intervals
        .into_values()
        .filter(|iv| {
            let loc = &func.locals[iv.slot];
            loc.qword_count == 1
                && matches!(
                    loc.ty,
                    Type::Int(_) | Type::Float(_) | Type::Bool | Type::Enum(_) | Type::OwnedBuf
                )
        })
        .collect();

    // Sort by start point for Poletto–Sarkar linear scan!
    scalar_intervals.sort_by_key(|iv| (iv.start, std::cmp::Reverse(iv.hotness_score)));

    let mut active: Vec<(LiveInterval, u8)> = Vec::new();
    let mut free_regs: Vec<u8> = if contains_par_reduce(&func.body) {
        PHYS_REGS_X64.to_vec()
    } else {
        vec![12, 13, 14, 15, 3] // `r12`, `r13`, `r14`, `r15`, `rbx` (5 physical callee-saved registers!)
    };
    free_regs.reverse(); // pop `r12` first, then `r13`, `r14`, `r15`, `rbx`

    for iv in &scalar_intervals {
        // Expire old intervals (`active_iv.end < iv.start`)
        let mut i = 0;
        while i < active.len() {
            if active[i].0.end < iv.start {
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
            // Only allocate callee-saved register if it pays for its push/pop (`hotness >= 8` or pure leaf)
            if iv.hotness_score >= 8 {
                chosen_reg = free_regs.pop();
            }
        }

        if let Some(reg) = chosen_reg {
            plan.reg_of_slot.insert(iv.slot, reg);
            if !plan.used_callee_saved.contains(&reg) {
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
    plan.used_callee_saved.sort_unstable();

    // Stack-Slot Live-Range Coloring for all remaining locals!
    // Reserve space below `rbp` first for saved callee-saved registers (`used_callee_saved.len() * 8`)
    let mut current_offset: i32 = (plan.used_callee_saved.len() as i32) * 8;
    // Pool of reusable 1-qword scalar stack offsets `(offset, last_end_pos)`
    let mut reusable_scalar_slots: Vec<(i32, usize)> = Vec::new();

    // Build quick lookup of `(start, end)` per slot
    let mut range_map: HashMap<usize, (usize, usize)> = HashMap::new();
    for iv in &scalar_intervals {
        range_map.insert(iv.slot, (iv.start, iv.end));
    }

    for (slot_idx, loc) in func.locals.iter().enumerate() {
        if loc.qword_count == 0 || plan.reg_of_slot.contains_key(&slot_idx) {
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
            } else if slot_idx >= func.params.len()
                && !matches!(loc.ty, Type::Str | Type::Array(_, _) | Type::Struct(_))
            {
                // Completely dead/forwarded scalar local: needs zero stack space!
                continue;
            }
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
    // For pure leaf functions on Linux x86_64 with `aligned_bytes <= 128`, we need ZERO `sub rsp` adjustment!
    if matches!(target, TargetOs::LinuxX86_64)
        && plan.is_pure_leaf
        && plan.used_callee_saved.is_empty()
        && aligned_bytes <= 128
    {
        plan.uses_sysv_red_zone = true;
        plan.frame_bytes = 0;
        if aligned_bytes == 0 {
            plan.shrink_wrapped_prologue = true;
        }
    } else {
        plan.frame_bytes = aligned_bytes;
    }

    plan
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
        SirExpr::StdCall { args, .. } => {
            *has_calls = true;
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
                body,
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
        _ => false,
    })
}

