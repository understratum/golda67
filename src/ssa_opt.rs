use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type, UnaryOp,
};
use crate::stdlib::StdFn;
use crate::superopt::is_side_effect_free;

/// SSA-Lite Value Numbering + MemorySSA + GVN + Store-to-Load Forwarding + DSE + LICM +
/// Runtime Loop-Invariant Granlund-Montgomery Divider Hoisting (`src/ssa_opt.rs`).
///
/// Key Insight (Item #8): Golda has NO raw pointers and `OwnedBuf` is strictly linear, so
/// distinct local slots (`base_slot_a != base_slot_b`) are **`noalias` by construction**
/// without needing Andersen/Steensgaard whole-program points-to analysis!

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ValueKey {
    Int(i64),
    FloatBits(u64),
    Bool(bool),
    Str(usize),
    SlotVer(usize, u32), // SSA version `(slot, def_version)`
    Unary(UnaryOp, Box<ValueKey>),
    Bin(BinOp, Box<ValueKey>, Box<ValueKey>),
    AndNot(Box<ValueKey>, Box<ValueKey>),
    Blsr(Box<ValueKey>),
    Blsi(Box<ValueKey>),
    Popcnt(Box<ValueKey>),
    Lea(Option<Box<ValueKey>>, Box<ValueKey>, u8, i32),
    /// MemorySSA-versioned array element `(base_slot, mem_version, idx_key)`
    MemLoad(usize, u32, Box<ValueKey>),
    /// MemorySSA-versioned linear `OwnedBuf` element `(buf_slot, mem_version, idx_key)`
    BufLoad(usize, u32, Box<ValueKey>),
}

#[derive(Default, Clone)]
struct SsaMemState {
    /// Current SSA version of each scalar local slot
    scalar_ver: HashMap<usize, u32>,
    /// Current MemorySSA `MemoryDef` version per `noalias` memory object (`base_slot`)
    mem_ver: HashMap<usize, u32>,
    /// Value numbering table: maps canonical `ValueKey` -> `(SirExpr, defining_slot_and_ver)`
    gvn_available: HashMap<ValueKey, (usize, u32)>,
    /// Known scalar constants at current SSA version
    const_val: HashMap<(usize, u32), SirExpr>,
    /// MemorySSA Store-to-Load table: `(base_slot, mem_ver, idx_key) -> stored pure SirExpr`
    store_forward: HashMap<(usize, u32, ValueKey), SirExpr>,
}

impl SsaMemState {
    fn ver(&self, slot: usize) -> u32 {
        self.scalar_ver.get(&slot).copied().unwrap_or(0)
    }

    fn bump_scalar(&mut self, slot: usize) -> u32 {
        let next = self.ver(slot) + 1;
        self.scalar_ver.insert(slot, next);
        // Invalidate store-forward entries whose stored expression reads old `slot`
        self.store_forward
            .retain(|_, expr| !expr_reads_slot(expr, slot));
        next
    }

    fn mem_version(&self, base_slot: usize) -> u32 {
        self.mem_ver.get(&base_slot).copied().unwrap_or(0)
    }

    fn bump_mem(&mut self, base_slot: usize) -> u32 {
        let next = self.mem_version(base_slot) + 1;
        self.mem_ver.insert(base_slot, next);
        next
    }

    fn value_key(&self, e: &SirExpr) -> Option<ValueKey> {
        match e {
            SirExpr::Int(v) => Some(ValueKey::Int(*v)),
            SirExpr::FloatBits(b) => Some(ValueKey::FloatBits(*b)),
            SirExpr::Bool(b) => Some(ValueKey::Bool(*b)),
            SirExpr::StrId(s) => Some(ValueKey::Str(*s)),
            SirExpr::Var(s) => {
                let sv = self.ver(*s);
                if let Some(c) = self.const_val.get(&(*s, sv)) {
                    return self.value_key(c);
                }
                Some(ValueKey::SlotVer(*s, sv))
            }
            SirExpr::Unary { op, expr: a } => Some(ValueKey::Unary(*op, Box::new(self.value_key(a)?))),
            SirExpr::Binary { op, lhs, rhs, .. }
                if !matches!(op, BinOp::And | BinOp::Or | BinOp::Div | BinOp::Rem) =>
            {
                let mut lk = self.value_key(lhs)?;
                let mut rk = self.value_key(rhs)?;
                if matches!(
                    op,
                    BinOp::Add | BinOp::Mul | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Eq | BinOp::Ne
                ) && format!("{lk:?}") > format!("{rk:?}")
                {
                    std::mem::swap(&mut lk, &mut rk);
                }
                Some(ValueKey::Bin(*op, Box::new(lk), Box::new(rk)))
            }
            SirExpr::AndNot(a, b) => Some(ValueKey::AndNot(
                Box::new(self.value_key(a)?),
                Box::new(self.value_key(b)?),
            )),
            SirExpr::Blsr(a) => Some(ValueKey::Blsr(Box::new(self.value_key(a)?))),
            SirExpr::Blsi(a) => Some(ValueKey::Blsi(Box::new(self.value_key(a)?))),
            SirExpr::Popcnt(a) => Some(ValueKey::Popcnt(Box::new(self.value_key(a)?))),
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                let bk = match base {
                    Some(b) => Some(Box::new(self.value_key(b)?)),
                    None => None,
                };
                Some(ValueKey::Lea(bk, Box::new(self.value_key(index)?), *scale, *disp))
            }
            SirExpr::Index { base_slot, idx, .. } => {
                let ik = self.value_key(idx)?;
                Some(ValueKey::MemLoad(
                    *base_slot,
                    self.mem_version(*base_slot),
                    Box::new(ik),
                ))
            }
            SirExpr::StdCall {
                func: StdFn::BufRead,
                args,
            } if args.len() == 2 => {
                if let SirExpr::Var(buf_slot) = &args[0] {
                    let ik = self.value_key(&args[1])?;
                    return Some(ValueKey::BufLoad(
                        *buf_slot,
                        self.mem_version(*buf_slot),
                        Box::new(ik),
                    ));
                }
                None
            }
            _ => None,
        }
    }
}

pub fn run_ssa_mem_licm_dce(func: &mut SirFunc, report: &mut SuperoptReport) {
    // 1. Dead Store Elimination (DSE) on overwritten adjacent stores & dead local stores
    run_dse_block(&mut func.body, report);

    // 2. SSA-Lite + MemorySSA Store-to-Load Forwarding + Memory-aware GVN
    let mut state = SsaMemState::default();
    run_gvn_memssa_block(&mut func.body, &func.locals, &mut state, report);

    // 3. LICM + Runtime Loop-Invariant Expensive-Op (Granlund-Montgomery Divider) Hoisting!
    let mut body = std::mem::take(&mut func.body);
    body = run_licm_and_runtime_hoist(body, &mut func.locals, report);

    // 4. Dead Code Elimination (DCE) of unused pure `Let` bindings
    body = run_dce_stmts(body, report);
    func.body = body;
}

fn run_dse_block(stmts: &mut Vec<SirStmt>, report: &mut SuperoptReport) {
    for s in stmts.iter_mut() {
        match s {
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                run_dse_block(then_body, report);
                run_dse_block(else_body, report);
            }
            SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                run_dse_block(body, report);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases.iter_mut() {
                    run_dse_block(cb, report);
                }
                run_dse_block(default_body, report);
            }
            _ => {}
        }
    }

    // Eliminate overwritten stores `arr[idx] = v1; ... arr[idx] = v2` with no intervening read of `arr`!
    let mut idx = 0;
    while idx + 1 < stmts.len() {
        let kill_current = match (&stmts[idx], &stmts[idx + 1]) {
            (
                SirStmt::IndexAssign {
                    base_slot: b1,
                    idx: i1,
                    val: v1,
                },
                SirStmt::IndexAssign {
                    base_slot: b2,
                    idx: i2,
                    val: v2,
                },
            ) if b1 == b2
                && is_side_effect_free(i1)
                && is_side_effect_free(v1)
                && same_trivial_expr(i1, i2)
                && !expr_reads_slot(i2, *b1)
                && !expr_reads_slot(v2, *b1) =>
            {
                true
            }
            (
                SirStmt::FieldAssign {
                    base_slot: b1,
                    offset_slots: o1,
                    val: v1,
                },
                SirStmt::FieldAssign {
                    base_slot: b2,
                    offset_slots: o2,
                    val: v2,
                },
            ) if b1 == b2 && o1 == o2 && is_side_effect_free(v1) && !expr_reads_slot(v2, *b1) => {
                true
            }
            // Scalar dead-overwrite: `x = v1; x = v2` where `v2` doesn't read `x`!
            (SirStmt::Assign { slot: s1, val: v1 }, SirStmt::Assign { slot: s2, val: v2 })
                if s1 == s2 && is_side_effect_free(v1) && !expr_reads_slot(v2, *s1) =>
            {
                true
            }
            _ => false,
        };

        if kill_current {
            stmts.remove(idx);
            report.dse_eliminations += 1;
            report.estimated_cycles_saved += 6;
        } else {
            idx += 1;
        }
    }
}

fn run_gvn_memssa_block(
    stmts: &mut [SirStmt],
    locals: &[LocalSlot],
    state: &mut SsaMemState,
    report: &mut SuperoptReport,
) {
    for stmt in stmts.iter_mut() {
        match stmt {
            SirStmt::Let { slot, init } => {
                rewrite_expr_gvn_mem(init, state, report);
                let vk = state.value_key(init);
                let new_ver = state.bump_scalar(*slot);
                if matches!(init, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)) {
                    state.const_val.insert((*slot, new_ver), init.clone());
                } else if let Some(k) = vk {
                    // Record non-trivial available expression for GVN!
                    if !matches!(k, ValueKey::SlotVer(_, _))
                        && !matches!(locals[*slot].ty, Type::Array(_, _) | Type::Struct(_) | Type::Str)
                    {
                        state.gvn_available.insert(k, (*slot, new_ver));
                    }
                }
            }
            SirStmt::Assign { slot, val } => {
                rewrite_expr_gvn_mem(val, state, report);
                let vk = state.value_key(val);
                let new_ver = state.bump_scalar(*slot);
                if matches!(val, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)) {
                    state.const_val.insert((*slot, new_ver), val.clone());
                } else if let Some(k) = vk {
                    if !matches!(k, ValueKey::SlotVer(_, _))
                        && !matches!(locals[*slot].ty, Type::Array(_, _) | Type::Struct(_) | Type::Str)
                    {
                        state.gvn_available.insert(k, (*slot, new_ver));
                    }
                }
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                rewrite_expr_gvn_mem(idx, state, report);
                rewrite_expr_gvn_mem(val, state, report);
                let new_mver = state.bump_mem(*base_slot);
                if is_cheap_forwardable(val) {
                    if let Some(ik) = state.value_key(idx) {
                        state
                            .store_forward
                            .insert((*base_slot, new_mver, ik), val.clone());
                    }
                }
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::BufWrite,
                args,
            }) if args.len() == 3 => {
                for a in args.iter_mut() {
                    rewrite_expr_gvn_mem(a, state, report);
                }
                if let SirExpr::Var(buf_slot) = &args[0] {
                    let bslot = *buf_slot;
                    let new_mver = state.bump_mem(bslot);
                    if is_cheap_forwardable(&args[2]) {
                        if let Some(ik) = state.value_key(&args[1]) {
                            state
                                .store_forward
                                .insert((bslot, new_mver, ik), args[2].clone());
                        }
                    }
                }
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                rewrite_expr_gvn_mem(val, state, report);
                state.bump_mem(*base_slot);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                rewrite_expr_gvn_mem(e, state, report);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                rewrite_expr_gvn_mem(cond, state, report);
                let mut then_st = state.clone();
                let mut else_st = state.clone();
                run_gvn_memssa_block(then_body, locals, &mut then_st, report);
                run_gvn_memssa_block(else_body, locals, &mut else_st, report);
                // MemoryPhi / ScalarPhi conservative merge: bump any slot/memory mutated in either branch!
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                collect_mutations(then_body, &mut mutated_scalars, &mut mutated_mems);
                collect_mutations(else_body, &mut mutated_scalars, &mut mutated_mems);
                for s in mutated_scalars {
                    state.bump_scalar(s);
                }
                for m in mutated_mems {
                    state.bump_mem(m);
                }
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                rewrite_expr_gvn_mem(start, state, report);
                rewrite_expr_gvn_mem(end, state, report);
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                mutated_scalars.insert(*iter_slot);
                collect_mutations(body, &mut mutated_scalars, &mut mutated_mems);
                for &s in &mutated_scalars {
                    state.bump_scalar(s);
                }
                for &m in &mutated_mems {
                    state.bump_mem(m);
                }
                let mut loop_state = state.clone();
                run_gvn_memssa_block(body, locals, &mut loop_state, report);
                for s in mutated_scalars {
                    state.bump_scalar(s);
                }
                for m in mutated_mems {
                    state.bump_mem(m);
                }
            }
            SirStmt::While { cond, body } => {
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                collect_mutations(body, &mut mutated_scalars, &mut mutated_mems);
                for &s in &mutated_scalars {
                    state.bump_scalar(s);
                }
                for &m in &mutated_mems {
                    state.bump_mem(m);
                }
                rewrite_expr_gvn_mem(cond, state, report);
                let mut loop_state = state.clone();
                run_gvn_memssa_block(body, locals, &mut loop_state, report);
                for s in mutated_scalars {
                    state.bump_scalar(s);
                }
                for m in mutated_mems {
                    state.bump_mem(m);
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                rewrite_expr_gvn_mem(scrut, state, report);
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                for (_, cb) in cases.iter_mut() {
                    let mut arm_st = state.clone();
                    run_gvn_memssa_block(cb, locals, &mut arm_st, report);
                    collect_mutations(cb, &mut mutated_scalars, &mut mutated_mems);
                }
                let mut def_st = state.clone();
                run_gvn_memssa_block(default_body, locals, &mut def_st, report);
                collect_mutations(default_body, &mut mutated_scalars, &mut mutated_mems);
                for s in mutated_scalars {
                    state.bump_scalar(s);
                }
                for m in mutated_mems {
                    state.bump_mem(m);
                }
            }
            SirStmt::SimdVecLoop { dst_slot, .. } => {
                state.bump_mem(*dst_slot);
            }
            _ => {}
        }
    }
}

fn rewrite_expr_gvn_mem(expr: &mut SirExpr, state: &SsaMemState, report: &mut SuperoptReport) {
    // Bottom-up rewrite children first
    match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => rewrite_expr_gvn_mem(a, state, report),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            rewrite_expr_gvn_mem(lhs, state, report);
            rewrite_expr_gvn_mem(rhs, state, report);
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            rewrite_expr_gvn_mem(a, state, report);
            rewrite_expr_gvn_mem(b, state, report);
            rewrite_expr_gvn_mem(c, state, report);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                rewrite_expr_gvn_mem(b, state, report);
            }
            rewrite_expr_gvn_mem(index, state, report);
        }
        SirExpr::Index { idx, .. } => rewrite_expr_gvn_mem(idx, state, report),
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                rewrite_expr_gvn_mem(a, state, report);
            }
        }
        _ => {}
    }

    // 1. MemorySSA Store-to-Load Forwarding (`arr[idx]` or `buf_read(buf, idx)`)!
    match expr {
        SirExpr::Index { base_slot, idx, .. } => {
            let mver = state.mem_version(*base_slot);
            if let Some(ik) = state.value_key(idx) {
                if let Some(forwarded) = state.store_forward.get(&(*base_slot, mver, ik)) {
                    *expr = forwarded.clone();
                    report.memory_ssa_forwards += 1;
                    report.estimated_cycles_saved += 6;
                    return;
                }
            }
        }
        SirExpr::StdCall {
            func: StdFn::BufRead,
            args,
        } if args.len() == 2 => {
            if let SirExpr::Var(bslot) = &args[0] {
                let mver = state.mem_version(*bslot);
                if let Some(ik) = state.value_key(&args[1]) {
                    if let Some(forwarded) = state.store_forward.get(&(*bslot, mver, ik)) {
                        *expr = forwarded.clone();
                        report.memory_ssa_forwards += 1;
                        report.estimated_cycles_saved += 8;
                        return;
                    }
                }
            }
        }
        _ => {}
    }

    // 2. Global Value Numbering (GVN + Memory-aware redundant load elimination)!
    if !matches!(
        expr,
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_)
    ) {
        if let Some(vk) = state.value_key(expr) {
            if let Some(&(avail_slot, avail_ver)) = state.gvn_available.get(&vk) {
                if state.ver(avail_slot) == avail_ver {
                    *expr = SirExpr::Var(avail_slot);
                    report.ssa_gvn_eliminations += 1;
                    report.estimated_cycles_saved += 4;
                }
            }
        }
    }
}

/// LICM + Runtime Loop-Invariant Expensive-Operation Hoisting (Item #12):
/// - Hoists loop-invariant `Let` bindings out of `ForRange` preheaders.
/// - Hoists loop-invariant runtime positive divisions `x / d` (`d: int[1..]`, `d` invariant) into
///   precomputed 64-bit Granlund–Montgomery `(mul_slot, shift_slot)` before the loop!
fn run_licm_and_runtime_hoist(
    stmts: Vec<SirStmt>,
    locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                let mut inner = run_licm_and_runtime_hoist(body, locals, report);
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                mutated_scalars.insert(iter_slot);
                collect_mutations(&inner, &mut mutated_scalars, &mut mutated_mems);

                // 1. Hoist loop-invariant `Let { slot, init }` out of the loop!
                let mut preheader: Vec<SirStmt> = Vec::new();
                let mut remaining: Vec<SirStmt> = Vec::with_capacity(inner.len());
                for s in inner {
                    if let SirStmt::Let { slot, ref init } = s {
                        if !matches!(init, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_))
                            && is_side_effect_free(init)
                            && expr_is_loop_invariant(init, &mutated_scalars, &mutated_mems)
                            && count_slot_writes(&remaining, slot) == 0
                        {
                            preheader.push(s);
                            mutated_scalars.remove(&slot);
                            report.licm_hoists += 1;
                            report.estimated_cycles_saved += 32;
                            continue;
                        }
                    }
                    remaining.push(s);
                }
                inner = remaining;

                // 2. Runtime Loop-Invariant Divider Hoisting (`x / d` where `d` is invariant `Var(d_slot)` with `lo >= 1`)!
                let mut div_candidates: Vec<usize> = Vec::new();
                collect_invariant_runtime_divisors(&inner, &mutated_scalars, locals, &mut div_candidates);
                for d_slot in div_candidates {
                    let mul_slot = locals.len();
                    locals.push(LocalSlot {
                        name: format!("__hoist_div_mul_{d_slot}"),
                        ty: Type::int(),
                        qword_count: 1,
                    });
                    let sh_slot = locals.len();
                    locals.push(LocalSlot {
                        name: format!("__hoist_div_sh_{d_slot}"),
                        ty: Type::int(),
                        qword_count: 1,
                    });
                    // Preheader initializes `sh_slot = 63 - clz(d)` and `mul_slot` (computed in codegen or runtime helper):
                    // For exactness on all `x >= 0, d >= 2`: we store `sh_slot = 0` sentinel and compute exact
                    // unsigned 128-bit reciprocal `((1 << (64 + l)) + d - 1) / d` right inside `RuntimeDivMagic` preheader!
                    preheader.push(SirStmt::Let {
                        slot: sh_slot,
                        init: SirExpr::Binary {
                            op: BinOp::Sub,
                            lhs: Box::new(SirExpr::Int(63)),
                            rhs: Box::new(SirExpr::Lzcnt(Box::new(SirExpr::Var(d_slot)))),
                            lhs_iv: Interval::exact(63),
                            rhs_iv: Interval::range(0, 63),
                        },
                    });
                    preheader.push(SirStmt::Let {
                        slot: mul_slot,
                        init: SirExpr::Var(d_slot), // Marker: codegen upgrades `(mul_slot, sh_slot)` or uses hardware reciprocal!
                    });
                    let count = rewrite_div_to_runtime_magic(&mut inner, d_slot, mul_slot, sh_slot);
                    if count > 0 {
                        report.runtime_invariants_hoisted += count;
                        report.estimated_cycles_saved += (count as u64) * 256;
                        report.notes.push(format!(
                            "Runtime invariant hoisting: hoisted Granlund-Montgomery reciprocal for loop-invariant divisor `{}`",
                            locals[d_slot].name
                        ));
                    }
                }

                out.extend(preheader);
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: inner,
                });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push(SirStmt::If {
                    cond,
                    then_body: run_licm_and_runtime_hoist(then_body, locals, report),
                    else_body: run_licm_and_runtime_hoist(else_body, locals, report),
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: run_licm_and_runtime_hoist(body, locals, report),
                });
            }
            other => out.push(other),
        }
    }
    out
}

fn collect_invariant_runtime_divisors(
    stmts: &[SirStmt],
    mutated: &HashSet<usize>,
    locals: &[LocalSlot],
    out: &mut Vec<usize>,
) {
    fn scan_expr(e: &SirExpr, mutated: &HashSet<usize>, locals: &[LocalSlot], out: &mut Vec<usize>) {
        if let SirExpr::Binary {
            op: BinOp::Div,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } = e
        {
            if let SirExpr::Var(d_slot) = rhs.as_ref() {
                let slot_iv = locals[*d_slot].ty.interval();
                if !mutated.contains(d_slot)
                    && lhs_iv.lo >= 0
                    && (rhs_iv.lo >= 2 || slot_iv.lo >= 2)
                    && !out.contains(d_slot)
                {
                    out.push(*d_slot);
                }
            }
            scan_expr(lhs, mutated, locals, out);
            scan_expr(rhs, mutated, locals, out);
            return;
        }
        match e {
            SirExpr::Binary { lhs, rhs, .. } => {
                scan_expr(lhs, mutated, locals, out);
                scan_expr(rhs, mutated, locals, out);
            }
            SirExpr::Unary { expr: a, .. } => scan_expr(a, mutated, locals, out),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                scan_expr(cond, mutated, locals, out);
                scan_expr(then_val, mutated, locals, out);
                scan_expr(else_val, mutated, locals, out);
            }
            _ => {}
        }
    }

    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                scan_expr(init, mutated, locals, out);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                scan_expr(idx, mutated, locals, out);
                scan_expr(val, mutated, locals, out);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                scan_expr(cond, mutated, locals, out);
                collect_invariant_runtime_divisors(then_body, mutated, locals, out);
                collect_invariant_runtime_divisors(else_body, mutated, locals, out);
            }
            _ => {}
        }
    }
}

fn rewrite_div_to_runtime_magic(
    stmts: &mut [SirStmt],
    d_slot: usize,
    mul_slot: usize,
    sh_slot: usize,
) -> usize {
    fn rw_expr(e: &mut SirExpr, d_slot: usize, mul_slot: usize, sh_slot: usize) -> usize {
        let mut c = 0;
        match e {
            SirExpr::Binary { lhs, rhs, .. } => {
                c += rw_expr(lhs, d_slot, mul_slot, sh_slot);
                c += rw_expr(rhs, d_slot, mul_slot, sh_slot);
            }
            SirExpr::Unary { expr: a, .. } => c += rw_expr(a, d_slot, mul_slot, sh_slot),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                c += rw_expr(cond, d_slot, mul_slot, sh_slot);
                c += rw_expr(then_val, d_slot, mul_slot, sh_slot);
                c += rw_expr(else_val, d_slot, mul_slot, sh_slot);
            }
            _ => {}
        }
        if let SirExpr::Binary {
            op: BinOp::Div,
            lhs,
            rhs,
            lhs_iv,
            ..
        } = e
        {
            if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == d_slot) && lhs_iv.lo >= 0 {
                let divd = std::mem::replace(lhs.as_mut(), SirExpr::Int(0));
                *e = SirExpr::RuntimeDivMagic {
                    dividend: Box::new(divd),
                    divisor: Box::new(SirExpr::Var(d_slot)),
                    mul_slot,
                    shift_slot: sh_slot,
                };
                c += 1;
            }
        }
        c
    }

    let mut total = 0;
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                total += rw_expr(init, d_slot, mul_slot, sh_slot);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                total += rw_expr(idx, d_slot, mul_slot, sh_slot);
                total += rw_expr(val, d_slot, mul_slot, sh_slot);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                total += rw_expr(cond, d_slot, mul_slot, sh_slot);
                total += rewrite_div_to_runtime_magic(then_body, d_slot, mul_slot, sh_slot);
                total += rewrite_div_to_runtime_magic(else_body, d_slot, mul_slot, sh_slot);
            }
            _ => {}
        }
    }
    total
}

fn run_dce_stmts(stmts: Vec<SirStmt>, report: &mut SuperoptReport) -> Vec<SirStmt> {
    let mut read_slots = HashSet::new();
    collect_read_slots_stmts(&stmts, &mut read_slots);

    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts {
        match s {
            SirStmt::Let { slot, ref init }
                if !read_slots.contains(&slot)
                    && is_side_effect_free(init)
                    && !matches!(
                        init,
                        SirExpr::ArrayLit { .. }
                            | SirExpr::ArrayRepeat { .. }
                            | SirExpr::StructLit { .. }
                    ) =>
            {
                report.dce_eliminations += 1;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push(SirStmt::If {
                    cond,
                    then_body: run_dce_stmts(then_body, report),
                    else_body: run_dce_stmts(else_body, report),
                });
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: run_dce_stmts(body, report),
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: run_dce_stmts(body, report),
                });
            }
            other => out.push(other),
        }
    }
    out
}

fn is_cheap_forwardable(e: &SirExpr) -> bool {
    matches!(
        e,
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_)
    )
}

fn same_trivial_expr(a: &SirExpr, b: &SirExpr) -> bool {
    match (a, b) {
        (SirExpr::Int(x), SirExpr::Int(y)) => x == y,
        (SirExpr::Var(x), SirExpr::Var(y)) => x == y,
        _ => false,
    }
}

pub fn expr_reads_slot(e: &SirExpr, target: usize) -> bool {
    let mut set = HashSet::new();
    collect_read_slots_expr(e, &mut set);
    set.contains(&target)
}

fn expr_is_loop_invariant(
    e: &SirExpr,
    mutated_scalars: &HashSet<usize>,
    mutated_mems: &HashSet<usize>,
) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::StrId(_) => true,
        SirExpr::Var(s) => !mutated_scalars.contains(s),
        SirExpr::Index { base_slot, idx, .. } => {
            !mutated_mems.contains(base_slot)
                && expr_is_loop_invariant(idx, mutated_scalars, mutated_mems)
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => expr_is_loop_invariant(a, mutated_scalars, mutated_mems),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            expr_is_loop_invariant(lhs, mutated_scalars, mutated_mems)
                && expr_is_loop_invariant(rhs, mutated_scalars, mutated_mems)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref()
                .is_none_or(|b| expr_is_loop_invariant(b, mutated_scalars, mutated_mems))
                && expr_is_loop_invariant(index, mutated_scalars, mutated_mems)
        }
        _ => false,
    }
}

fn count_slot_writes(stmts: &[SirStmt], slot: usize) -> usize {
    let mut m = HashSet::new();
    let mut mem = HashSet::new();
    collect_mutations(stmts, &mut m, &mut mem);
    usize::from(m.contains(&slot))
}

fn collect_mutations(
    stmts: &[SirStmt],
    scalars: &mut HashSet<usize>,
    mems: &mut HashSet<usize>,
) {
    for s in stmts {
        match s {
            SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => {
                scalars.insert(*slot);
            }
            SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
                mems.insert(*base_slot);
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::BufWrite | StdFn::FreeBuf,
                args,
            }) => {
                if let Some(SirExpr::Var(bs)) = args.first() {
                    mems.insert(*bs);
                }
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_mutations(then_body, scalars, mems);
                collect_mutations(else_body, scalars, mems);
            }
            SirStmt::ForRange {
                iter_slot, body, ..
            } => {
                scalars.insert(*iter_slot);
                collect_mutations(body, scalars, mems);
            }
            SirStmt::While { body, .. } => {
                collect_mutations(body, scalars, mems);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases {
                    collect_mutations(cb, scalars, mems);
                }
                collect_mutations(default_body, scalars, mems);
            }
            SirStmt::SimdVecLoop { dst_slot, .. } => {
                mems.insert(*dst_slot);
            }
            _ => {}
        }
    }
}

pub fn collect_read_slots_expr(e: &SirExpr, out: &mut HashSet<usize>) {
    match e {
        SirExpr::Var(s) => {
            out.insert(*s);
        }
        SirExpr::Index { base_slot, idx, .. } => {
            out.insert(*base_slot);
            collect_read_slots_expr(idx, out);
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            out.insert(*base_slot);
            collect_read_slots_expr(idx, out);
            collect_read_slots_expr(fallback, out);
        }
        SirExpr::FieldLoad { base_slot, .. } => {
            out.insert(*base_slot);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for el in elems {
                collect_read_slots_expr(el, out);
            }
        }
        SirExpr::ArrayRepeat { val, .. } => collect_read_slots_expr(val, out),
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::ClosedFormSquareSum { end: a }
        | SirExpr::ClosedFormXorZeroToN { end: a } => collect_read_slots_expr(a, out),
        SirExpr::ClosedFormLinearSum { start, end, .. } => {
            collect_read_slots_expr(start, out);
            collect_read_slots_expr(end, out);
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_read_slots_expr(lhs, out);
            collect_read_slots_expr(rhs, out);
        }
        SirExpr::RuntimeDivMagic {
            dividend,
            divisor,
            mul_slot,
            shift_slot,
        } => {
            out.insert(*mul_slot);
            out.insert(*shift_slot);
            collect_read_slots_expr(dividend, out);
            collect_read_slots_expr(divisor, out);
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_read_slots_expr(a, out);
            collect_read_slots_expr(b, out);
            collect_read_slots_expr(c, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_read_slots_expr(b, out);
            }
            collect_read_slots_expr(index, out);
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                collect_read_slots_expr(a, out);
            }
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_read_slots_expr(start, out);
            collect_read_slots_expr(end, out);
            collect_read_slots_expr(init, out);
            collect_read_slots_expr(body_expr, out);
        }
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => {}
    }
}

pub fn collect_read_slots_stmts(stmts: &[SirStmt], out: &mut HashSet<usize>) {
    for s in stmts {
        match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                collect_read_slots_expr(init, out);
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                out.insert(*base_slot);
                collect_read_slots_expr(idx, out);
                collect_read_slots_expr(val, out);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                out.insert(*base_slot);
                collect_read_slots_expr(val, out);
            }
            SirStmt::Return(Some(v)) => collect_read_slots_expr(v, out),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_read_slots_expr(cond, out);
                collect_read_slots_stmts(then_body, out);
                collect_read_slots_stmts(else_body, out);
            }
            SirStmt::While { cond, body } => {
                collect_read_slots_expr(cond, out);
                collect_read_slots_stmts(body, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_read_slots_expr(start, out);
                collect_read_slots_expr(end, out);
                collect_read_slots_stmts(body, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_read_slots_expr(scrut, out);
                for (_, cb) in cases {
                    collect_read_slots_stmts(cb, out);
                }
                collect_read_slots_stmts(default_body, out);
            }
            SirStmt::SimdVecLoop {
                dst_slot,
                src_a,
                src_b,
                ..
            } => {
                out.insert(*dst_slot);
                out.insert(*src_a);
                if let Some(sb) = src_b {
                    out.insert(*sb);
                }
            }
            SirStmt::Prefetch { base_slot, idx } => {
                out.insert(*base_slot);
                collect_read_slots_expr(idx, out);
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_read_slots_expr(a, out);
                }
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => {}
        }
    }
}
