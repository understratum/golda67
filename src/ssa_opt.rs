use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, Interval, LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    SuperoptReport, Type, UnaryOp,
};
use crate::stdlib::StdFn;
use crate::superopt::is_side_effect_free;

/// SSA-Lite Value Numbering + MemorySSA + GVN + Store-to-Load Forwarding + DSE + LICM +
/// Runtime Loop-Invariant Granlund-Montgomery Divider Hoisting (`src/ssa_opt.rs`).
///
/// Key Insight (Item #8): Golda has NO raw pointers and `OwnedBuf` is strictly linear, so
/// distinct local slots (`base_slot_a != base_slot_b`) are **`noalias` by construction**
/// without needing Andersen/Steensgaard whole-program points-to analysis!

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// Value numbering table: maps canonical `ValueKey` ->
    /// `(defining_slot, ver, provenance)` where provenance is the
    /// (post-rewrite) defining statement — the S17 gvn_available
    /// witness gate locates it in the current block slice to
    /// build the window (phase-3 load_forwarding precedent).
    gvn_available: HashMap<ValueKey, (usize, u32, SirStmt)>,
    /// Known scalar constants at current SSA version
    const_val: HashMap<(usize, u32), SirExpr>,
    /// SSA scalar copy-propagation table:
    /// `(slot, ver) -> (src_slot, src_ver, provenance-defining-let)`
    copy_alias: HashMap<(usize, u32), (usize, u32, SirStmt)>,
    /// MemorySSA Store-to-Load table:
    /// `(base_slot, mem_ver, idx_key) -> (stored pure SirExpr, provenance)`
    /// where provenance is the (post-rewrite) store statement that
    /// recorded the entry — the load_forwarding witness gate
    /// (hook-expansion phase 3) builds its statement window from it.
    store_forward: HashMap<(usize, u32, ValueKey), (SirExpr, SirStmt)>,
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
            .retain(|_, (expr, _prov)| !expr_reads_slot(expr, slot));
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
                // A total structural order canonicalizes commutative operands
                // without allocating Debug strings or relying on their format.
                if matches!(
                    op,
                    BinOp::Add | BinOp::Mul | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Eq | BinOp::Ne
                ) && lk > rk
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
    // P7 witness checkers consult only `locals`; this pass holds `&mut`
    // slices of the body, so thread a locals-only view (see trust.rs).
    let func_view = crate::trust::locals_only_view(func);
    // Frame snapshot for the function-wide dead_unread_store checker
    // (S7): entry body+params. Later bodies only drop/substitute
    // statements derived from this snapshot, so its read set is a
    // superset of every later body's (fail-closed). The other DSE
    // checkers consult only `locals`/the witness window, so sharing
    // the fuller view does not change their verdicts.
    let mut frame_view = func_view.clone();
    frame_view.params = func.params.clone();
    frame_view.body = func.body.clone();
    run_dse_block(&mut func.body, &frame_view, report);

    // 2. SSA-Lite + MemorySSA Store-to-Load Forwarding + Memory-aware GVN
    let mut state = SsaMemState::default();
    run_gvn_memssa_block(&mut func.body, &mut func.locals, &func_view, &mut state, report);

    // 3. LICM + Runtime Loop-Invariant Expensive-Op (Granlund-Montgomery Divider) Hoisting!
    let mut body = std::mem::take(&mut func.body);
    body = run_licm_and_runtime_hoist(body, &mut func.locals, report);

    // 3b. Zero-register `len(text)` rematerialization for immutable `str` param 0 (`rsi` in leaf DFAs!)
    if let Some((_, Type::Str, p0)) = func.params.first() {
        let p0 = *p0;
        if count_slot_writes(&body, p0) == 0 {
            // S24/C16 gate frame snapshot (checker reads params only).
            let frame_snapshot = func.clone();
            for idx in 0..body.len() {
                let cand = match &body[idx] {
                    SirStmt::Let {
                        slot,
                        init:
                            SirExpr::StdCall {
                                func: StdFn::StrLen,
                                args,
                            },
                    } if args.len() == 1 && args[0] == SirExpr::Var(p0) => {
                        Some((*slot, SirExpr::StdCall {
                            func: StdFn::StrLen,
                            args: vec![SirExpr::Var(p0)],
                        }))
                    }
                    _ => None,
                };
                if let Some((n_slot, repl)) = cand {
                    if count_slot_writes(&body[(idx + 1)..], n_slot) == 0 {
                        // S24/C16 gate: per-application admission
                        // on the live body slice from the defining
                        // Let; the applied rewrite is the site's
                        // own two passes for this one candidate.
                        let after_slice = {
                            let mut v = body[idx..].to_vec();
                            replace_slot_with_expr_in_stmts(&mut v[1..], n_slot, &repl);
                            v
                        };
                        let witness = crate::trust::StmtWitness {
                            rule: "len_rematerialization".to_string(),
                            before: body[idx..].to_vec(),
                            after: after_slice,
                            callee: Some(Box::new(frame_snapshot.clone())),
                        };
                        if crate::trust::admit_len_rematerialization(&witness, report) {
                            replace_slot_with_expr_in_stmts(
                                &mut body[(idx + 1)..],
                                n_slot,
                                &repl,
                            );
                        }
                    }
                }
            }
        }
    }

    // 3c. Single-block `CfgGraph` branch-temp forwarding (`tmp = expr; Branch(cond(tmp))` -> `Branch(cond(expr))`):
    //     eliminates temporary VM scratch registers (e.g. `regs[2]` in Collatz/GCD) so pure leaves fit in
    //     volatile `r8, r9` with zero callee-saves and zero stack frame on both Linux ELF64 and Windows PE32+!
    fold_cfg_block_local_branch_temps(&mut body, func.params.len(), &func.locals, report);

    // 4. Whole-function dead scalar slot pruning (`Let` + `Assign` on slots with 0 reads anywhere)
    //    + adjacent `Let s = 0; Assign s = val` collapse + recursive DCE!
    let param_slots: HashSet<usize> = func.params.iter().map(|(_, _, ps)| *ps).collect();
    for _ in 0..3 {
        let mut global_reads = HashSet::new();
        collect_read_slots_stmts(&body, &mut global_reads);
        let mut changed = false;
        body = prune_unread_and_collapse_stmts(body, &global_reads, &param_slots, report, &mut changed, &frame_view);
        if !changed {
            break;
        }
    }
    body = run_dce_stmts(body, report, &frame_view);
    func.body = body;
}

fn expr_is_trap_free_pure(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => expr_is_trap_free_pure(a),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            !matches!(op, BinOp::Div | BinOp::Rem)
                && expr_is_trap_free_pure(lhs)
                && expr_is_trap_free_pure(rhs)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| expr_is_trap_free_pure(b)) && expr_is_trap_free_pure(index)
        }
        _ => false,
    }
}

fn stmt_reads_slot(s: &SirStmt, target: usize) -> bool {
    let mut r = HashSet::new();
    collect_read_slots_stmts(std::slice::from_ref(s), &mut r);
    r.contains(&target)
}

fn fold_cfg_block_local_branch_temps(
    body: &mut [SirStmt],
    num_params: usize,
    locals: &[crate::ast::LocalSlot],
    report: &mut SuperoptReport,
) {
    let has_cfg = body.iter().any(|s| matches!(s, SirStmt::CfgGraph { .. }));
    if !has_cfg {
        return;
    }
    for cand in num_params..locals.len() {
        if locals[cand].qword_count != 1 || locals[cand].ty.is_fat_ptr() {
            continue;
        }
        let mut ok = true;
        let mut found_fold = false;
        for st in body.iter() {
            match st {
                SirStmt::Let {
                    slot,
                    init: SirExpr::Int(_) | SirExpr::Bool(_),
                } if *slot == cand => {}
                SirStmt::CfgGraph { blocks, .. } => {
                    for b in blocks {
                        let n = b.stmts.len();
                        let last_is_cand_assign = n > 0
                            && matches!(
                                &b.stmts[n - 1],
                                SirStmt::Assign { slot, val }
                                    if *slot == cand
                                        && !stmt_reads_slot(&SirStmt::Expr(val.clone()), cand)
                                        && expr_is_trap_free_pure(val)
                            );
                        let prefix_end = if last_is_cand_assign { n - 1 } else { n };
                        for ps in &b.stmts[..prefix_end] {
                            if stmt_reads_slot(ps, cand) || count_slot_writes(std::slice::from_ref(ps), cand) > 0 {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                        if last_is_cand_assign {
                            match &b.term {
                                SirCfgTerm::Branch { cond, .. }
                                    if stmt_reads_slot(&SirStmt::Expr(cond.clone()), cand) =>
                                {
                                    found_fold = true;
                                }
                                _ => {
                                    ok = false;
                                    break;
                                }
                            }
                        } else {
                            let term_reads = match &b.term {
                                SirCfgTerm::Branch { cond: e, .. }
                                | SirCfgTerm::Return(Some(e)) => {
                                    stmt_reads_slot(&SirStmt::Expr(e.clone()), cand)
                                }
                                _ => false,
                            };
                            if term_reads {
                                ok = false;
                                break;
                            }
                        }
                    }
                }
                other => {
                    if stmt_reads_slot(other, cand)
                        || count_slot_writes(std::slice::from_ref(other), cand) > 0
                    {
                        ok = false;
                    }
                }
            }
            if !ok {
                break;
            }
        }
        if ok && found_fold {
            // S21/C11 gate: admission per fold -- one witness per
            // block application (before/after = the whole
            // CfgGraph at that moment). A denied fold leaves its
            // block untouched without rolling back already
            // admitted neighbor folds; batch semantics otherwise
            // unchanged (same candidate scan, same blocks).
            for st in body.iter_mut() {
                if let SirStmt::CfgGraph { entry, blocks } = st {
                    for bi in 0..blocks.len() {
                        let should_pop = matches!(
                            blocks[bi].stmts.last(),
                            Some(SirStmt::Assign { slot, .. }) if *slot == cand
                        );
                        if !should_pop {
                            continue;
                        }
                        let before = SirStmt::CfgGraph {
                            entry: *entry,
                            blocks: blocks.clone(),
                        };
                        let mut after_blocks = blocks.clone();
                        let popped = after_blocks[bi].stmts.pop();
                        let Some(SirStmt::Assign { val, .. }) = popped else {
                            continue;
                        };
                        if let SirCfgTerm::Branch { cond, .. } = &mut after_blocks[bi].term {
                            subst_var_sentinel_expr(cond, cand, &val);
                        }
                        let after = SirStmt::CfgGraph {
                            entry: *entry,
                            blocks: after_blocks,
                        };
                        let witness = crate::trust::StmtWitness {
                            rule: "cfg_branch_temp_fold".to_string(),
                            before: vec![before],
                            after: vec![after],
                            callee: None,
                        };
                        if crate::trust::admit_cfg_branch_temp_fold(&witness, report) {
                            if let Some(SirStmt::Assign { val, .. }) = blocks[bi].stmts.pop() {
                                if let SirCfgTerm::Branch { cond, .. } = &mut blocks[bi].term {
                                    subst_var_sentinel_expr(cond, cand, &val);
                                    report.ssa_gvn_eliminations += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn replace_slot_with_expr_in_stmts(stmts: &mut [SirStmt], slot: usize, repl: &SirExpr) {
    let target = SirExpr::Var(slot);
    for s in stmts.iter_mut() {
        match s {
            SirStmt::Let { init: e, .. }
            | SirStmt::Assign { val: e, .. }
            | SirStmt::FieldAssign { val: e, .. }
            | SirStmt::Expr(e)
            | SirStmt::Return(Some(e)) => replace_exact_subexpr(e, &target, usize::MAX),
            _ => {}
        }
        subst_var_sentinel_stmt(s, slot, repl);
    }
}

fn subst_var_sentinel_expr(e: &mut SirExpr, slot: usize, repl: &SirExpr) {
    if matches!(e, SirExpr::Var(v) if *v == slot || *v == usize::MAX) {
        *e = repl.clone();
        return;
    }
    match e {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::Index { idx: a, .. }
        | SirExpr::ArrayRepeat { val: a, .. } => subst_var_sentinel_expr(a, slot, repl),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            subst_var_sentinel_expr(lhs, slot, repl);
            subst_var_sentinel_expr(rhs, slot, repl);
        }
        SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        }
        | SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c) => {
            subst_var_sentinel_expr(a, slot, repl);
            subst_var_sentinel_expr(b, slot, repl);
            subst_var_sentinel_expr(c, slot, repl);
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                subst_var_sentinel_expr(a, slot, repl);
            }
        }
        _ => {}
    }
}

fn subst_var_sentinel_stmt(s: &mut SirStmt, slot: usize, repl: &SirExpr) {
    match s {
        SirStmt::Let { init: e, .. }
        | SirStmt::Assign { val: e, .. }
        | SirStmt::FieldAssign { val: e, .. }
        | SirStmt::Expr(e)
        | SirStmt::Return(Some(e)) => subst_var_sentinel_expr(e, slot, repl),
        SirStmt::IndexAssign { idx, val, .. } => {
            subst_var_sentinel_expr(idx, slot, repl);
            subst_var_sentinel_expr(val, slot, repl);
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            subst_var_sentinel_expr(cond, slot, repl);
            for x in then_body {
                subst_var_sentinel_stmt(x, slot, repl);
            }
            for x in else_body {
                subst_var_sentinel_stmt(x, slot, repl);
            }
        }
        SirStmt::While { cond, body } => {
            subst_var_sentinel_expr(cond, slot, repl);
            for x in body {
                subst_var_sentinel_stmt(x, slot, repl);
            }
        }
        SirStmt::ForRange {
            start, end, body, ..
        } => {
            subst_var_sentinel_expr(start, slot, repl);
            subst_var_sentinel_expr(end, slot, repl);
            for x in body {
                subst_var_sentinel_stmt(x, slot, repl);
            }
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            subst_var_sentinel_expr(scrut, slot, repl);
            for (_, b) in cases {
                for x in b {
                    subst_var_sentinel_stmt(x, slot, repl);
                }
            }
            for x in default_body {
                subst_var_sentinel_stmt(x, slot, repl);
            }
        }
        SirStmt::CfgGraph { blocks, .. } => {
            for b in blocks {
                for x in &mut b.stmts {
                    subst_var_sentinel_stmt(x, slot, repl);
                }
                match &mut b.term {
                    SirCfgTerm::Branch { cond, .. } => subst_var_sentinel_expr(cond, slot, repl),
                    SirCfgTerm::Return(Some(e)) => subst_var_sentinel_expr(e, slot, repl),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn run_dse_block(stmts: &mut Vec<SirStmt>, func_view: &SirFunc, report: &mut SuperoptReport) {
    for s in stmts.iter_mut() {
        match s {
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                run_dse_block(then_body, func_view, report);
                run_dse_block(else_body, func_view, report);
            }
            SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                run_dse_block(body, func_view, report);
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases.iter_mut() {
                    run_dse_block(cb, func_view, report);
                }
                run_dse_block(default_body, func_view, report);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks.iter_mut() {
                    run_dse_block(&mut b.stmts, func_view, report);
                }
            }
            _ => {}
        }
    }

    // Eliminate overwritten stores `arr[idx] = v1; ... arr[idx] = v2` with no intervening read of `arr`!
    // The adjacent IndexAssign overwrite is the P7 `dead_store_overwrite`
    // rule's site (generalized to FieldAssign in the remainder package),
    // and the scalar Assign overwrite is the (generalized)
    // `dead_local_store` rule's site: all three go through
    // `admit_stmt_witness` below.
    #[derive(PartialEq)]
    enum DseKill { Keep, IndexOverwrite, FieldOverwrite, LocalOverwrite }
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
                DseKill::IndexOverwrite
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
                DseKill::FieldOverwrite
            }
            // Scalar dead-overwrite: `x = v1; x = v2` where `v2` doesn't read `x`!
            (SirStmt::Assign { slot: s1, val: v1 }, SirStmt::Assign { slot: s2, val: v2 })
                if s1 == s2 && is_side_effect_free(v1) && !expr_reads_slot(v2, *s1) =>
            {
                DseKill::LocalOverwrite
            }
            _ => DseKill::Keep,
        };

        if kill_current != DseKill::Keep {
            // P7 gate for the IndexAssign overwrite: the pass guard
            // (`is_side_effect_free`) admits trapping operands such as
            // `10 / x`; the checker denies dropping them. Certified
            // keeps the first store; Legacy applies and records.
            let admitted = match kill_current {
                DseKill::IndexOverwrite => {
                    let witness = crate::trust::StmtWitness {
                        rule: "dead_store_overwrite".to_string(),
                        before: vec![stmts[idx].clone(), stmts[idx + 1].clone()],
                        after: vec![stmts[idx + 1].clone()],
                        callee: None,
                    };
                    crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report)
                }
                // P7 gate for the field overwrite (`s.f = v1; s.f = v2`,
                // generalized dead_store_overwrite): same rule name,
                // the checker carries (base_slot, offset_slots) identity
                // from the witness stmts and requires the dropped value
                // droppable; Certified keeps the first store on deny.
                DseKill::FieldOverwrite => {
                    let witness = crate::trust::StmtWitness {
                        rule: "dead_store_overwrite".to_string(),
                        before: vec![stmts[idx].clone(), stmts[idx + 1].clone()],
                        after: vec![stmts[idx + 1].clone()],
                        callee: None,
                    };
                    crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report)
                }
                // P7 gate for the scalar overwrite (`x = v1; x = v2`):
                // the dead_local_store checker (generalized to
                // Assign-first) requires the dropped first RHS to be
                // droppable; Certified keeps it on deny (e.g. trap RHS).
                DseKill::LocalOverwrite => {
                    let witness = crate::trust::StmtWitness {
                        rule: "dead_local_store".to_string(),
                        before: vec![stmts[idx].clone(), stmts[idx + 1].clone()],
                        after: vec![stmts[idx + 1].clone()],
                        callee: None,
                    };
                    crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report)
                }
                _ => true,
            };
            if admitted {
                stmts.remove(idx);
                report.dse_eliminations += 1;
                report.estimated_cycles_saved += 6;
            } else {
                idx += 1;
            }
        } else {
            idx += 1;
        }
    }

    // Eliminate block-local trailing dead scalar assignments (`let mut x = ...; ...; x = 0` with no read of `x` after `idx`)!
    let mut local_lets = HashSet::new();
    let mut i = 0;
    while i < stmts.len() {
        if let SirStmt::Let { slot, .. } = &stmts[i] {
            local_lets.insert(*slot);
            i += 1;
            continue;
        }
        if let SirStmt::Assign { slot, val } = &stmts[i] {
            if local_lets.contains(slot) && is_side_effect_free(val) {
                let mut later_reads = HashSet::new();
                collect_read_slots_stmts(&stmts[i + 1..], &mut later_reads);
                if !later_reads.contains(slot) {
                    // P7 gate (S7): dead_unread_store (the checker
                    // re-derives function-wide unreadness; the site's
                    // block-local later-reads test alone is not enough
                    // under Certified).
                    let witness = crate::trust::StmtWitness {
                        rule: "dead_unread_store".to_string(),
                        before: vec![stmts[i].clone()],
                        after: Vec::new(),
                        callee: None,
                    };
                    if crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report) {
                        stmts.remove(i);
                        report.dse_eliminations += 1;
                        report.estimated_cycles_saved += 6;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
}

/// Phase-3 interception candidate: a whole-expr `Index` load in the
/// last statement of `window` whose store-forward entry carries a
/// provenance statement present earlier in the same slice. The
/// witness window is the honest slice `window[j..=last]` (current IR
/// forms: the load stmt is pre-rewrite, intervening stmts already
/// GVN-rewritten -- the forms that will execute); `after` is the same
/// window with the load replaced by the stored expr. No candidate
/// (cross-block provenance, nested load, BufRead, no entry) -> the
/// generic path decides (fail-closed under Certified).
struct LoadForwardCandidate {
    witness: crate::trust::StmtWitness,
    stored: SirExpr,
}

fn load_forward_candidate(window: &[SirStmt], state: &SsaMemState) -> Option<LoadForwardCandidate> {
    let last = window.last()?;
    let load_expr = match last {
        SirStmt::Let { init, .. } => init,
        SirStmt::Assign { val, .. } => val,
        _ => return None,
    };
    let SirExpr::Index { base_slot, idx, .. } = load_expr else { return None };
    let ik = state.value_key(idx)?;
    let (stored, prov) = state
        .store_forward
        .get(&(*base_slot, state.mem_version(*base_slot), ik))?;
    let j = window[..window.len() - 1].iter().position(|s| s == prov)?;
    let before: Vec<SirStmt> = window[j..].to_vec();
    let mut after = before.clone();
    match after.last_mut() {
        Some(SirStmt::Let { init, .. }) => *init = stored.clone(),
        Some(SirStmt::Assign { val, .. }) => *val = stored.clone(),
        _ => return None,
    }
    Some(LoadForwardCandidate {
        witness: crate::trust::StmtWitness {
            rule: "load_forwarding".to_string(),
            before,
            after,
            callee: None,
        },
        stored: stored.clone(),
    })
}

fn run_gvn_memssa_block(
    stmts: &mut [SirStmt],
    locals: &mut Vec<LocalSlot>,
    func_view: &SirFunc,
    state: &mut SsaMemState,
    report: &mut SuperoptReport,
) {
    // Phase-2 fail-closed (hook expansion): the generic expr-level
    // store-forward substitution has no statement context, hence no
    // provenance/witness. Under Certified it is skipped everywhere;
    // whole-expr loads with same-block provenance are instead handled
    // by the stmt-level interception below (phase 3), gated by
    // admit_stmt_witness. Legacy keeps the generic behavior.
    let sf_ok = !report.p7_policy.is_certified();
    let mut stmt_idx = 0;
    let mut gvn_path: Vec<usize> = Vec::new();
    while stmt_idx < stmts.len() {
        let cur = stmt_idx;
        stmt_idx += 1;
        // Phase-3 interception pre-check (immutable access): candidate
        // whole-expr Index load whose provenance store sits earlier in
        // this same block slice. Built before the &mut borrow; the
        // admit decision runs inside the Let/Assign arms.
        let intercept = load_forward_candidate(&stmts[..=cur], state);
        // S17/C8: split the block slice so the gate can hold an
        // immutable window view while the current statement is
        // borrowed mutably. The snapshot (pre-rewrite use stmt for
        // witnesses) is cloned only when a GVN table could fire.
        let (win, tail) = stmts.split_at_mut(cur);
        let mut gate = GvnGate {
            window: win,
            snapshot: if state.copy_alias.is_empty() && state.gvn_available.is_empty() {
                None
            } else {
                Some(tail[0].clone())
            },
            root: 0,
            func_view,
        };
        let stmt = &mut tail[0];
        match stmt {
            SirStmt::Let { slot, init } => {
                // Phase-3 interception: admitted -> substitute here and
                // skip the generic rewrite for this expr; denied
                // (Certified) -> generic path with store-forward off
                // (load stays, other GVN still runs).
                let mut intercepted = false;
                if let Some(cand) = &intercept {
                    if crate::trust::admit_stmt_witness(&cand.witness, func_view, report.p7_policy, report) {
                        *init = cand.stored.clone();
                        report.memory_ssa_forwards += 1;
                        report.estimated_cycles_saved += 6;
                        intercepted = true;
                    }
                }
                if !intercepted {
                    rewrite_expr_gvn_mem(init, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                }
                let mut expr_mems = HashSet::new();
                collect_expr_mem_mutations(init, locals.len(), &mut expr_mems);
                for m in expr_mems {
                    state.bump_mem(m);
                }
                let vk = state.value_key(init);
                let new_ver = state.bump_scalar(*slot);
                if matches!(init, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)) {
                    state.const_val.insert((*slot, new_ver), init.clone());
                } else if let SirExpr::Var(src) = init {
                    if *src != *slot
                        && locals[*slot].ty == locals[*src].ty
                        && matches!(
                            locals[*slot].ty,
                            Type::Int(_)
                                | Type::BitInt { .. }
                                | Type::Bool
                                | Type::Enum(_)
                                | Type::Float(_)
                                | Type::F32
                        )
                    {
                        state.copy_alias.insert(
                            (*slot, new_ver),
                            (
                                *src,
                                state.ver(*src),
                                SirStmt::Let { slot: *slot, init: init.clone() },
                            ),
                        );
                    }
                } else if let Some(k) = vk {
                    // Record non-trivial available expression for GVN!
                    if !matches!(k, ValueKey::SlotVer(_, _))
                        && !matches!(
                            locals[*slot].ty,
                            Type::Array(_, _) | Type::Struct(_) | Type::Str | Type::Slice { .. }
                        )
                    {
                        state.gvn_available.insert(
                            k,
                            (*slot, new_ver, SirStmt::Let { slot: *slot, init: init.clone() }),
                        );
                    }
                }
            }
            SirStmt::Assign { slot, val } => {
                let mut intercepted = false;
                if let Some(cand) = &intercept {
                    if crate::trust::admit_stmt_witness(&cand.witness, func_view, report.p7_policy, report) {
                        *val = cand.stored.clone();
                        report.memory_ssa_forwards += 1;
                        report.estimated_cycles_saved += 6;
                        intercepted = true;
                    }
                }
                if !intercepted {
                    rewrite_expr_gvn_mem(val, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                }
                let mut expr_mems = HashSet::new();
                collect_expr_mem_mutations(val, locals.len(), &mut expr_mems);
                for m in expr_mems {
                    state.bump_mem(m);
                }
                let vk = state.value_key(val);
                let new_ver = state.bump_scalar(*slot);
                if matches!(val, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)) {
                    state.const_val.insert((*slot, new_ver), val.clone());
                } else if let Some(k) = vk {
                    if !matches!(k, ValueKey::SlotVer(_, _))
                        && !matches!(
                            locals[*slot].ty,
                            Type::Array(_, _) | Type::Struct(_) | Type::Str | Type::Slice { .. }
                        )
                    {
                        state.gvn_available.insert(
                            k,
                            (*slot, new_ver, SirStmt::Assign { slot: *slot, val: val.clone() }),
                        );
                    }
                }
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                rewrite_expr_gvn_mem(idx, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                gate.root = 1;
                rewrite_expr_gvn_mem(val, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                let new_mver = state.bump_mem(*base_slot);
                if is_cheap_forwardable(val) {
                    if let Some(ik) = state.value_key(idx) {
                        let provenance = SirStmt::IndexAssign {
                            base_slot: *base_slot,
                            idx: idx.clone(),
                            val: val.clone(),
                        };
                        state
                            .store_forward
                            .insert((*base_slot, new_mver, ik), (val.clone(), provenance));
                    }
                }
            }
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::BufWrite,
                args,
            }) if args.len() == 3 => {
                for (ai, a) in args.iter_mut().enumerate() {
                    gate.root = ai;
                    rewrite_expr_gvn_mem(a, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                }
                if let SirExpr::Var(buf_slot) = &args[0] {
                    let bslot = *buf_slot;
                    let new_mver = state.bump_mem(bslot);
                    if is_cheap_forwardable(&args[2]) {
                        if let Some(ik) = state.value_key(&args[1]) {
                            let provenance = SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::BufWrite,
                                args: args.clone(),
                            });
                            state
                                .store_forward
                                .insert((bslot, new_mver, ik), (args[2].clone(), provenance));
                        }
                    }
                }
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                rewrite_expr_gvn_mem(val, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                state.bump_mem(*base_slot);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                rewrite_expr_gvn_mem(e, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                let mut expr_mems = HashSet::new();
                collect_expr_mem_mutations(e, locals.len(), &mut expr_mems);
                for m in expr_mems {
                    state.bump_mem(m);
                }
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                rewrite_expr_gvn_mem(cond, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                let mut then_st = state.clone();
                let mut else_st = state.clone();
                run_gvn_memssa_block(then_body, locals, func_view, &mut then_st, report);
                run_gvn_memssa_block(else_body, locals, func_view, &mut else_st, report);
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
                body, ..
            } => {
                rewrite_expr_gvn_mem(start, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                gate.root = 1;
                rewrite_expr_gvn_mem(end, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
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
                run_gvn_memssa_block(body, locals, func_view, &mut loop_state, report);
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
                rewrite_expr_gvn_mem(cond, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                let mut loop_state = state.clone();
                run_gvn_memssa_block(body, locals, func_view, &mut loop_state, report);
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
                rewrite_expr_gvn_mem(scrut, state, sf_ok, report, func_view, &mut Some(&mut gate), &mut gvn_path);
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                for (_, cb) in cases.iter_mut() {
                    let mut arm_st = state.clone();
                    run_gvn_memssa_block(cb, locals, func_view, &mut arm_st, report);
                    collect_mutations(cb, &mut mutated_scalars, &mut mutated_mems);
                }
                let mut def_st = state.clone();
                run_gvn_memssa_block(default_body, locals, func_view, &mut def_st, report);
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
            SirStmt::CfgGraph { entry, blocks } => {
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                for b in blocks.iter() {
                    collect_mutations(&b.stmts, &mut mutated_scalars, &mut mutated_mems);
                }
                for &s in &mutated_scalars {
                    state.bump_scalar(s);
                }
                for &m in &mutated_mems {
                    state.bump_mem(m);
                }
                for b in blocks.iter_mut() {
                    let mut blk_st = state.clone();
                    run_gvn_memssa_block(&mut b.stmts, locals, func_view, &mut blk_st, report);
                    match &mut b.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            // S17: no gate context for CfgGraph terms
                            // in this slice (fires deny fail-closed).
                            rewrite_expr_gvn_mem(cond, &blk_st, sf_ok, report, func_view, &mut None, &mut gvn_path);
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            rewrite_expr_gvn_mem(e, &blk_st, sf_ok, report, func_view, &mut None, &mut gvn_path);
                        }
                        _ => {}
                    }
                }
                hoist_cfg_branch_chain_loads(*entry, blocks, locals, &mutated_mems, report);
                dedup_identical_cfg_blocks(entry, blocks, report);
            }
            _ => {}
        }
    }
}

/// Tail-merging / Identical Basic Block ICF on `SirStmt::CfgGraph`:
/// Collapses duplicate trampoline/exit blocks with identical `(stmts, term)` into a single block,
/// preferring the candidate that immediately precedes its `Jump(t)` target so `Jump(t)` falls through!
fn dedup_identical_cfg_blocks(
    entry: &mut usize,
    blocks: &mut Vec<SirCfgBlock>,
    report: &mut SuperoptReport,
) {
    // S22/C12 gate: admission per group application (one
    // witness per merge; whole-graph before/after built from
    // the live blocks at that moment). A denied group stays
    // unmerged without rolling back already admitted neighbor
    // groups. Iteration/batch semantics otherwise preserved:
    // snapshot signatures per pass (first-occurrence order),
    // groups whose signature changed under earlier merges wait
    // for the next pass, at most 4 passes, stop when nothing
    // was admitted in a pass.
    for _ in 0..4 {
        let mut groups: HashMap<(Vec<SirStmt>, SirCfgTerm), Vec<usize>> = HashMap::new();
        let mut sigs: Vec<(Vec<SirStmt>, SirCfgTerm)> = Vec::new();
        for (idx, b) in blocks.iter().enumerate() {
            let key = (b.stmts.clone(), b.term.clone());
            if !groups.contains_key(&key) {
                sigs.push(key.clone());
            }
            groups.entry(key).or_default().push(idx);
        }
        let mut any_admitted = false;
        for sig in &sigs {
            if groups.get(sig).map(|g| g.len()).unwrap_or(0) < 2 {
                continue;
            }
            // Locate the group in the CURRENT blocks by signature.
            let members: Vec<usize> = blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| b.stmts == sig.0 && b.term == sig.1)
                .map(|(i, _)| i)
                .collect();
            if members.len() < 2 {
                continue;
            }
            let remap = cfg_merge_group_remap(blocks, &members);
            let (after_entry, after_blocks) = {
                let mut e = *entry;
                let mut bs = blocks.clone();
                cfg_merge_apply_live(&mut e, &mut bs, &remap);
                (e, bs)
            };
            let witness = crate::trust::StmtWitness {
                rule: "cfg_block_merge".to_string(),
                before: vec![SirStmt::CfgGraph {
                    entry: *entry,
                    blocks: blocks.clone(),
                }],
                after: vec![SirStmt::CfgGraph {
                    entry: after_entry,
                    blocks: after_blocks,
                }],
                callee: None,
            };
            if crate::trust::admit_cfg_block_merge(&witness, report) {
                let before_len = blocks.len();
                cfg_merge_apply_live(entry, blocks, &remap);
                report.ssa_gvn_eliminations += before_len.saturating_sub(blocks.len());
                any_admitted = true;
            }
        }
        if !any_admitted {
            break;
        }
    }
}

/// Site representative + remap for one identical-block group,
/// mirrored by the checker (`cf_cfg_merge_canon`): first
/// member, except `Jump(t)` terms prefer the member whose
/// immediate next block has id `t` (fallthrough).
fn cfg_merge_group_remap(
    blocks: &[SirCfgBlock],
    members: &[usize],
) -> HashMap<usize, usize> {
    let mut canon_idx = members[0];
    if let SirCfgTerm::Jump(t) = &blocks[members[0]].term {
        for &idx in members {
            if blocks.get(idx + 1).is_some_and(|nb| nb.id == *t) {
                canon_idx = idx;
                break;
            }
        }
    }
    let canon_id = blocks[canon_idx].id;
    let mut remap = HashMap::new();
    for &idx in members {
        if idx != canon_idx {
            remap.insert(blocks[idx].id, canon_id);
        }
    }
    remap
}

/// Apply one group's remap to (entry, blocks): retarget
/// entry + every Jump/Branch edge, drop merged-away blocks,
/// dense-reindex so `blocks[i].id == i` with entry and all
/// edge targets remapped consistently (site ops, unchanged).
fn cfg_merge_apply_live(
    entry: &mut usize,
    blocks: &mut Vec<SirCfgBlock>,
    remap: &HashMap<usize, usize>,
) {
    if let Some(&new_e) = remap.get(entry) {
        *entry = new_e;
    }
    for b in blocks.iter_mut() {
        match &mut b.term {
            SirCfgTerm::Jump(t) => {
                if let Some(&nt) = remap.get(t) {
                    *t = nt;
                }
            }
            SirCfgTerm::Branch {
                then_bb, else_bb, ..
            } => {
                if let Some(&nt) = remap.get(then_bb) {
                    *then_bb = nt;
                }
                if let Some(&ne) = remap.get(else_bb) {
                    *else_bb = ne;
                }
            }
            _ => {}
        }
    }
    blocks.retain(|b| !remap.contains_key(&b.id));
    // Maintain strict `blocks[idx].id == idx` invariant required by `codegen` & `trust`!
    let mut dense_map: HashMap<usize, usize> = HashMap::with_capacity(blocks.len());
    for (new_idx, b) in blocks.iter_mut().enumerate() {
        dense_map.insert(b.id, new_idx);
        b.id = new_idx;
    }
    if let Some(&ne) = dense_map.get(entry) {
        *entry = ne;
    }
    for b in blocks.iter_mut() {
        match &mut b.term {
            SirCfgTerm::Jump(t) => {
                if let Some(&nt) = dense_map.get(t) {
                    *t = nt;
                }
            }
            SirCfgTerm::Branch {
                then_bb, else_bb, ..
            } => {
                if let Some(&nt) = dense_map.get(then_bb) {
                    *then_bb = nt;
                }
                if let Some(&ne) = dense_map.get(else_bb) {
                    *else_bb = ne;
                }
            }
            _ => {}
        }
    }
}

fn extract_pure_cfg_load_in_cmp(cond: &SirExpr, mutated_mems: &HashSet<usize>) -> Option<SirExpr> {
    let check = |e: &SirExpr| -> Option<SirExpr> {
        match e {
            SirExpr::StdCall {
                func: StdFn::StrByteAt | StdFn::SliceGet { .. },
                args,
            } if args.len() == 2 => {
                if let SirExpr::Var(s) = &args[0] {
                    if !mutated_mems.contains(s) && is_side_effect_free(&args[1]) {
                        return Some(e.clone());
                    }
                }
                None
            }
            SirExpr::Index { base_slot, idx, .. } => {
                if !mutated_mems.contains(base_slot) && is_side_effect_free(idx) {
                    Some(e.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    if let SirExpr::Binary {
        op: BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge,
        lhs,
        rhs,
        ..
    } = cond
    {
        check(lhs).or_else(|| check(rhs))
    } else {
        None
    }
}

fn expr_contains_exact_subexpr(expr: &SirExpr, target: &SirExpr) -> bool {
    if expr == target {
        return true;
    }
    match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => expr_contains_exact_subexpr(a, target),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            expr_contains_exact_subexpr(lhs, target) || expr_contains_exact_subexpr(rhs, target)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            expr_contains_exact_subexpr(cond, target)
                || expr_contains_exact_subexpr(then_val, target)
                || expr_contains_exact_subexpr(else_val, target)
        }
        _ => false,
    }
}

fn replace_exact_subexpr(expr: &mut SirExpr, target: &SirExpr, slot: usize) {
    if expr == target {
        *expr = SirExpr::Var(slot);
        return;
    }
    match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => replace_exact_subexpr(a, target, slot),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            replace_exact_subexpr(lhs, target, slot);
            replace_exact_subexpr(rhs, target, slot);
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            replace_exact_subexpr(cond, target, slot);
            replace_exact_subexpr(then_val, target, slot);
            replace_exact_subexpr(else_val, target, slot);
        }
        _ => {}
    }
}

/// Dominated single-predecessor branch-chain load CSE for `SirStmt::CfgGraph`
/// (e.g. `3rd Futamura Projection` regex/lexer DFAs testing `str_byte_at(text, pos)` against
/// `'a'`, `'b'`, `'c'` across single-pred empty-stmt decision states): hoists the byte/element
/// load once into a register-allocated local at the chain head!
fn hoist_cfg_branch_chain_loads(
    entry: usize,
    blocks: &mut [SirCfgBlock],
    locals: &mut Vec<LocalSlot>,
    mutated_mems: &HashSet<usize>,
    report: &mut SuperoptReport,
) {
    let mut id_to_idx: HashMap<usize, usize> = HashMap::with_capacity(blocks.len());
    let mut pred_count: HashMap<usize, usize> = HashMap::with_capacity(blocks.len() + 1);
    let mut unique_pred_idx: HashMap<usize, usize> = HashMap::with_capacity(blocks.len());
    *pred_count.entry(entry).or_insert(0) += 1;
    for (idx, b) in blocks.iter().enumerate() {
        id_to_idx.insert(b.id, idx);
        match &b.term {
            SirCfgTerm::Jump(t) => {
                *pred_count.entry(*t).or_insert(0) += 1;
                unique_pred_idx.insert(*t, idx);
            }
            SirCfgTerm::Branch {
                then_bb, else_bb, ..
            } => {
                *pred_count.entry(*then_bb).or_insert(0) += 1;
                unique_pred_idx.insert(*then_bb, idx);
                *pred_count.entry(*else_bb).or_insert(0) += 1;
                unique_pred_idx.insert(*else_bb, idx);
            }
            _ => {}
        }
    }

    let mut shared_ch_slot: Option<usize> = None;
    for i in 0..blocks.len() {
        let Some(load_expr) = (match &blocks[i].term {
            SirCfgTerm::Branch { cond, .. } => extract_pure_cfg_load_in_cmp(cond, mutated_mems),
            _ => None,
        }) else {
            continue;
        };

        // Only start at the true chain root (skip if `blocks[i]` is itself a single-pred empty
        // continuation of an upstream block testing the exact same `load_expr`).
        let my_id = blocks[i].id;
        if blocks[i].stmts.is_empty() && pred_count.get(&my_id) == Some(&1) {
            if let Some(&p_idx) = unique_pred_idx.get(&my_id) {
                if p_idx != i {
                    if let SirCfgTerm::Branch { cond: p_cond, .. } = &blocks[p_idx].term {
                        if expr_contains_exact_subexpr(p_cond, &load_expr) {
                            continue;
                        }
                    }
                }
            }
        }

        let mut chain: Vec<usize> = Vec::new();
        let mut cur_idx = i;
        for _ in 0..blocks.len() {
            let (then_bb, else_bb) = match &blocks[cur_idx].term {
                SirCfgTerm::Branch {
                    then_bb, else_bb, ..
                } => (*then_bb, *else_bb),
                _ => break,
            };
            let mut next_found = None;
            for cand_id in [else_bb, then_bb] {
                if pred_count.get(&cand_id) == Some(&1) {
                    if let Some(&c_idx) = id_to_idx.get(&cand_id) {
                        if c_idx != i
                            && !chain.contains(&c_idx)
                            && blocks[c_idx].stmts.is_empty()
                            && matches!(
                                &blocks[c_idx].term,
                                SirCfgTerm::Branch { cond, .. }
                                    if expr_contains_exact_subexpr(cond, &load_expr)
                            )
                        {
                            next_found = Some(c_idx);
                            break;
                        }
                    }
                }
            }
            if let Some(nxt) = next_found {
                chain.push(nxt);
                cur_idx = nxt;
            } else {
                break;
            }
        }

        if !chain.is_empty() {
            let slot = *shared_ch_slot.get_or_insert_with(|| {
                let s = locals.len();
                locals.push(LocalSlot {
                    name: format!("__cfg_ch_{s}"),
                    ty: Type::int(),
                    qword_count: 1,
                });
                s
            });
            // S23/C13 gate: per-application admission on the
            // live graph (S21/S22 pattern). The witness after
            // is built with the site's own operations for this
            // one hoist; on admit the same operations apply to
            // the live blocks, on deny the chain stays
            // untouched and later candidates are unaffected.
            let after_blocks = {
                let mut bs = blocks.to_vec();
                bs[i].stmts.push(SirStmt::Assign {
                    slot,
                    val: load_expr.clone(),
                });
                if let SirCfgTerm::Branch { cond, .. } = &mut bs[i].term {
                    replace_exact_subexpr(cond, &load_expr, slot);
                }
                for &c_idx in &chain {
                    if let SirCfgTerm::Branch { cond, .. } = &mut bs[c_idx].term {
                        replace_exact_subexpr(cond, &load_expr, slot);
                    }
                }
                bs
            };
            let witness = crate::trust::StmtWitness {
                rule: "cfg_branch_load_hoist".to_string(),
                before: vec![SirStmt::CfgGraph {
                    entry,
                    blocks: blocks.to_vec(),
                }],
                after: vec![SirStmt::CfgGraph { entry, blocks: after_blocks }],
                callee: None,
            };
            if crate::trust::admit_cfg_branch_load_hoist(&witness, report) {
                blocks[i].stmts.push(SirStmt::Assign {
                    slot,
                    val: load_expr.clone(),
                });
                if let SirCfgTerm::Branch { cond, .. } = &mut blocks[i].term {
                    replace_exact_subexpr(cond, &load_expr, slot);
                }
                for &c_idx in &chain {
                    if let SirCfgTerm::Branch { cond, .. } = &mut blocks[c_idx].term {
                        replace_exact_subexpr(cond, &load_expr, slot);
                    }
                }
                report.ssa_gvn_eliminations += chain.len();
                report.estimated_cycles_saved += (chain.len() as u64) * 6;
            }
        }
    }
}

/// S17/C8 gate context for the copy_alias / gvn_available fires
/// inside rewrite_expr_gvn_mem: the current block slice (window
/// provenance is searched block-locally, phase-3 precedent —
/// cross-block defs find no provenance and the fire denies
/// fail-closed), a pre-rewrite snapshot of the current statement
/// (the witness use stmt), and the index of the expr root being
/// rewritten within that statement.
struct GvnGate<'a> {
    window: &'a [SirStmt],
    snapshot: Option<SirStmt>,
    root: usize,
    func_view: &'a SirFunc,
}

fn gvn_gate_consult(
    gate: &GvnGate,
    rule: &str,
    prov: &SirStmt,
    repl: &SirExpr,
    path: &[usize],
    report: &mut SuperoptReport,
) -> bool {
    let Some(snapshot) = &gate.snapshot else {
        return false;
    };
    let win = gate.window;
    let Some(j) = win.iter().position(|s| s == prov) else {
        return false;
    };
    let mut before: Vec<SirStmt> = win[j..].to_vec();
    before.push(snapshot.clone());
    let mut after = before.clone();
    let applied = match after.last_mut() {
        Some(last) => gvn_replace_in_stmt(last, gate.root, path, repl),
        None => false,
    };
    if !applied {
        return false;
    }
    let witness = crate::trust::StmtWitness {
        rule: rule.to_string(),
        before,
        after,
        callee: None,
    };
    crate::trust::admit_gvn_window(&witness, gate.func_view, report)
}

/// Apply a replacement at `path` inside the snapshot statement's
/// expr root `root` (0 = the arm's first rewritten expr, 1 = the
/// second for IndexAssign/ForRange, arg index for BufWrite).
/// Descent mirrors rewrite_expr_gvn_mem's traversal ordinals
/// exactly (the path arithmetic is site-internal bookkeeping;
/// the checker re-derives the occurrence by exhaustive search).
fn gvn_replace_in_stmt(stmt: &mut SirStmt, root: usize, path: &[usize], repl: &SirExpr) -> bool {
    let target: Option<&mut SirExpr> = match stmt {
        SirStmt::Let { init, .. } if root == 0 => Some(init),
        SirStmt::Assign { val, .. } if root == 0 => Some(val),
        SirStmt::Expr(SirExpr::StdCall { func: StdFn::BufWrite, args }) => args.get_mut(root),
        SirStmt::Expr(e) if root == 0 => Some(e),
        SirStmt::Return(Some(e)) if root == 0 => Some(e),
        SirStmt::IndexAssign { idx, val, .. } => match root {
            0 => Some(idx),
            1 => Some(val),
            _ => None,
        },
        SirStmt::FieldAssign { val, .. } if root == 0 => Some(val),
        SirStmt::If { cond, .. } if root == 0 => Some(cond),
        SirStmt::While { cond, .. } if root == 0 => Some(cond),
        SirStmt::ForRange { start, end, .. } => match root {
            0 => Some(start),
            1 => Some(end),
            _ => None,
        },
        SirStmt::Switch { scrut, .. } if root == 0 => Some(scrut),
        _ => None,
    };
    match target {
        Some(e) => gvn_replace_in_expr(e, path, repl),
        None => false,
    }
}

fn gvn_replace_in_expr(e: &mut SirExpr, path: &[usize], repl: &SirExpr) -> bool {
    if path.is_empty() {
        *e = repl.clone();
        return true;
    }
    let step = path[0];
    let rest = &path[1..];
    match e {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => {
            if step == 0 {
                gvn_replace_in_expr(a, rest, repl)
            } else {
                false
            }
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs) => match step {
            0 => gvn_replace_in_expr(lhs, rest, repl),
            1 => gvn_replace_in_expr(rhs, rest, repl),
            _ => false,
        },
        SirExpr::Fma { a, b, c } | SirExpr::Clamp(a, b, c) | SirExpr::Select { cond: a, then_val: b, else_val: c } => {
            match step {
                0 => gvn_replace_in_expr(a, rest, repl),
                1 => gvn_replace_in_expr(b, rest, repl),
                2 => gvn_replace_in_expr(c, rest, repl),
                _ => false,
            }
        }
        SirExpr::Lea { base, index, .. } => {
            let index_ord = usize::from(base.is_some());
            match (step, base) {
                (0, Some(b)) => gvn_replace_in_expr(b, rest, repl),
                (s, _) if s == index_ord => gvn_replace_in_expr(index, rest, repl),
                _ => false,
            }
        }
        SirExpr::Index { idx, .. } => {
            if step == 0 {
                gvn_replace_in_expr(idx, rest, repl)
            } else {
                false
            }
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => match args.get_mut(step) {
            Some(a) => gvn_replace_in_expr(a, rest, repl),
            None => false,
        },
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn rewrite_expr_gvn_mem(
    expr: &mut SirExpr,
    state: &SsaMemState,
    store_forward_ok: bool,
    report: &mut SuperoptReport,
    func_view: &SirFunc,
    gate: &mut Option<&mut GvnGate<'_>>,
    path: &mut Vec<usize>,
) {
    // An address operand denotes storage identity, not its current value.
    if matches!(expr,SirExpr::StdCall {func:StdFn::SharedBorrow,..}){return;}
    // Bottom-up rewrite children first
    match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => {
            path.push(0);
            rewrite_expr_gvn_mem(a, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            path.push(0);
            rewrite_expr_gvn_mem(lhs, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
            path.push(1);
            rewrite_expr_gvn_mem(rhs, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
        }
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            path.push(0);
            rewrite_expr_gvn_mem(a, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
            path.push(1);
            rewrite_expr_gvn_mem(b, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
            path.push(2);
            rewrite_expr_gvn_mem(c, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
        }
        SirExpr::Lea { base, index, .. } => {
            let index_ord = usize::from(base.is_some());
            if let Some(b) = base {
                path.push(0);
                rewrite_expr_gvn_mem(b, state, store_forward_ok, report, func_view, gate, path);
                path.pop();
            }
            path.push(index_ord);
            rewrite_expr_gvn_mem(index, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
        }
        SirExpr::Index { idx, .. } => {
            path.push(0);
            rewrite_expr_gvn_mem(idx, state, store_forward_ok, report, func_view, gate, path);
            path.pop();
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for (i, a) in args.iter_mut().enumerate() {
                path.push(i);
                rewrite_expr_gvn_mem(a, state, store_forward_ok, report, func_view, gate, path);
                path.pop();
            }
        }
        _ => {}
    }

    // 0. Algebraic `(ptr, len)` scalarization identity:
    //    `FatPtrRawPtr(FatPtrMake(p, l))` -> `p`
    //    `FatPtrRawLen|StrLen|SliceLen(FatPtrMake(p, l))` -> `l`
    if let SirExpr::StdCall { func, args } = expr {
        if args.len() == 1 {
            if let SirExpr::StdCall {
                func: StdFn::FatPtrMake,
                args: inner,
            } = &args[0]
            {
                if inner.len() == 2 {
                    match func {
                        StdFn::FatPtrRawPtr if is_side_effect_free(&inner[1]) => {
                            // P7 gate (S7): fatptr_projection. The
                            // dropped component must be droppable; a
                            // trapping one keeps the projection under
                            // Certified.
                            let projected = inner[0].clone();
                            let witness = crate::trust::RewriteWitness {
                                rule: "fatptr_projection".to_string(),
                                before: expr.clone(),
                                after: projected.clone(),
                            };
                            if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
                                *expr = projected;
                                report.ssa_gvn_eliminations += 1;
                                report.estimated_cycles_saved += 2;
                                return;
                            }
                        }
                        StdFn::FatPtrRawLen | StdFn::StrLen | StdFn::SliceLen
                            if is_side_effect_free(&inner[0]) =>
                        {
                            let projected = inner[1].clone();
                            let witness = crate::trust::RewriteWitness {
                                rule: "fatptr_projection".to_string(),
                                before: expr.clone(),
                                after: projected.clone(),
                            };
                            if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
                                *expr = projected;
                                report.ssa_gvn_eliminations += 1;
                                report.estimated_cycles_saved += 2;
                                return;
                            }
                        }
                        _ => {}
                    }
                }
            }
        } else if args.len() == 2 {
            if let (SirExpr::Int(a), SirExpr::Int(b)) = (&args[0], &args[1]) {
                match func {
                    // P7 witness gate (S8/B5): const_fold extended to
                    // MulHi64/UMulHi64 -- the checker recomputes the hi
                    // word (i128/u128) instead of trusting the site.
                    StdFn::MulHi64 => {
                        let folded = SirExpr::Int((((*a as i128) * (*b as i128)) >> 64) as i64);
                        let witness = crate::trust::RewriteWitness {
                            rule: crate::trust::RewriteRule::ConstFold.name().to_string(),
                            before: expr.clone(),
                            after: folded.clone(),
                        };
                        if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
                            *expr = folded;
                            report.ssa_gvn_eliminations += 1;
                            return;
                        }
                    }
                    StdFn::UMulHi64 => {
                        let folded = SirExpr::Int(
                            ((((*a as u64) as u128) * ((*b as u64) as u128)) >> 64) as i64,
                        );
                        let witness = crate::trust::RewriteWitness {
                            rule: crate::trust::RewriteRule::ConstFold.name().to_string(),
                            before: expr.clone(),
                            after: folded.clone(),
                        };
                        if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
                            *expr = folded;
                            report.ssa_gvn_eliminations += 1;
                            return;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // 1. MemorySSA Store-to-Load Forwarding (`arr[idx]` or `buf_read(buf, idx)`)!
    // Gated by `store_forward_ok`: under Certified the generic path
    // never substitutes (fail-closed; provenance-bearing whole-stmt
    // loads are handled by stmt-level interception instead).
    match expr {
        SirExpr::Index { base_slot, idx, .. } => {
            if store_forward_ok {
                let mver = state.mem_version(*base_slot);
                if let Some(ik) = state.value_key(idx) {
                    if let Some((forwarded, _prov)) = state.store_forward.get(&(*base_slot, mver, ik)) {
                        *expr = forwarded.clone();
                        report.memory_ssa_forwards += 1;
                        report.estimated_cycles_saved += 6;
                        return;
                    }
                }
            }
        }
        SirExpr::StdCall {
            func: StdFn::BufRead,
            args,
        } if args.len() == 2 => {
            if store_forward_ok {
                if let SirExpr::Var(bslot) = &args[0] {
                    let mver = state.mem_version(*bslot);
                    if let Some(ik) = state.value_key(&args[1]) {
                        if let Some((forwarded, _prov)) = state.store_forward.get(&(*bslot, mver, ik)) {
                            *expr = forwarded.clone();
                            report.memory_ssa_forwards += 1;
                            report.estimated_cycles_saved += 8;
                            return;
                        }
                    }
                }
            }
        }
        _ => {}
    }

    // 1b. SSA Scalar Copy-Propagation (`let x = src` -> replace `Var(x)` with `Var(src)` when `src` still has `src_ver`)!
    // S17/C8 gate: the single_use/copy_alias windowed checker
    // re-derives version stability by position; deny (or no gate
    // context — CfgGraph terms, unit tests) leaves the Var intact.
    if let SirExpr::Var(s) = expr {
        let cur_v = state.ver(*s);
        if let Some(&(src_slot, src_ver, ref prov)) = state.copy_alias.get(&(*s, cur_v)) {
            if state.ver(src_slot) == src_ver {
                let admitted = match gate {
                    Some(g) => gvn_gate_consult(*g, "copy_alias", prov, &SirExpr::Var(src_slot), path, report),
                    None => false,
                };
                if admitted {
                    *expr = SirExpr::Var(src_slot);
                    report.ssa_gvn_eliminations += 1;
                    report.estimated_cycles_saved += 2;
                }
                return;
            }
        }
    }

    // 2. Global Value Numbering (GVN + Memory-aware redundant load elimination)!
    if !matches!(
        expr,
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_)
    ) {
        if let Some(vk) = state.value_key(expr) {
            if let Some(&(avail_slot, avail_ver, ref prov)) = state.gvn_available.get(&vk) {
                if state.ver(avail_slot) == avail_ver {
                    // S17/C8 gate (see 1b): checker replays the
                    // window by position; deny leaves expr intact.
                    let admitted = match gate {
                        Some(g) => gvn_gate_consult(*g, "gvn_available", prov, &SirExpr::Var(avail_slot), path, report),
                        None => false,
                    };
                    if admitted {
                        *expr = SirExpr::Var(avail_slot);
                        report.ssa_gvn_eliminations += 1;
                        report.estimated_cycles_saved += 4;
                    }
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
                is_parallel,
            } => {
                let mut inner = run_licm_and_runtime_hoist(body, locals, report);
                let mut mutated_scalars = HashSet::new();
                let mut mutated_mems = HashSet::new();
                mutated_scalars.insert(iter_slot);
                collect_mutations(&inner, &mut mutated_scalars, &mut mutated_mems);

                // 1. Hoist loop-invariant `Let { slot, init }` out of the loop!
                let mut preheader: Vec<SirStmt> = Vec::new();
                let mut remaining: Vec<SirStmt> = Vec::with_capacity(inner.len());
                let mut hoist_idx = 0;
                while hoist_idx < inner.len() {
                    let cur = hoist_idx;
                    hoist_idx += 1;
                    // Placeholder swap keeps the unprocessed tail
                    // addressable for the C9 checker (its body view
                    // is remaining ++ current ++ tail; placeholders
                    // in the processed prefix are never scanned).
                    let s = std::mem::replace(&mut inner[cur], SirStmt::Break);
                    let mut hoisted_slot: Option<usize> = None;
                    if let SirStmt::Let { slot, init } = &s {
                        let slot = *slot;
                        if !matches!(init, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_))
                            && is_side_effect_free(init)
                            && expr_is_loop_invariant(init, &mutated_scalars, &mutated_mems)
                            && count_slot_writes(&remaining, slot) == 0
                        {
                            // C9 facility (part 1): the checker
                            // re-derives invariance + droppable +
                            // written-exactly-once over the current
                            // body BEFORE the hoist (fail-closed:
                            // Certified keeps the Let in the body;
                            // the zero-trip trap case -- a trapping
                            // init the site filter admits -- denies
                            // here).
                            let mut full_body: Vec<SirStmt> = remaining.clone();
                            full_body.push(s.clone());
                            full_body.extend(inner[hoist_idx..].iter().cloned());
                            if crate::trust::admit_licm_let_hoist(
                                &full_body, slot, init, report.p7_policy, report,
                            ) {
                                hoisted_slot = Some(slot);
                            }
                        }
                    }
                    match hoisted_slot {
                        Some(slot) => {
                            preheader.push(s);
                            mutated_scalars.remove(&slot);
                            report.licm_hoists += 1;
                            report.estimated_cycles_saved += 32;
                        }
                        None => remaining.push(s),
                    }
                }
                inner = remaining;

                // 2. A repeated fixed-array sum is invariant when the loop body only
                // accumulates it and does not mutate that array. Compute it once in
                // the preheader instead of re-reducing the same array on every trip.
                if !is_parallel
                    && matches!(start, SirExpr::Int(0))
                    && matches!(end, SirExpr::Int(_) | SirExpr::Var(_))
                    && inner.len() == 1
                {
                    let invariant_sum = match &inner[0] {
                        SirStmt::Assign {
                            slot,
                            val:
                                SirExpr::Binary {
                                    op: BinOp::Add,
                                    lhs,
                                    rhs,
                                    ..
                                },
                        } if matches!(lhs.as_ref(), SirExpr::Var(s) if s == slot) => {
                            match rhs.as_ref() {
                                SirExpr::StdCall {
                                    func: StdFn::ArraySum,
                                    args,
                                } if args.len() == 1 => match args[0] {
                                    SirExpr::Var(base_slot)
                                        if base_slot != *slot
                                            && base_slot != iter_slot
                                            && !mutated_scalars.contains(&base_slot)
                                            && !mutated_mems.contains(&base_slot)
                                            && matches!(locals.get(base_slot).map(|l| &l.ty), Some(Type::Array(_, _))) =>
                                    {
                                        Some((rhs.clone(), base_slot))
                                    }
                                    _ => None,
                                },
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some((sum_expr, base_slot)) = invariant_sum {
                        // C9 facility (part 2): the checker
                        // re-derives that the base slot is unwritten
                        // over the whole preheader-to-loop span
                        // BEFORE the sum slot allocates (fail-closed:
                        // Certified keeps the in-loop ArraySum; an
                        // aliasing write in the span denies).
                        let mut span: Vec<SirStmt> = preheader.clone();
                        span.extend(inner.iter().cloned());
                        if crate::trust::admit_arraysum_hoist(
                            &span, base_slot, report.p7_policy, report,
                        ) {
                            let sum_slot = locals.len();
                            locals.push(LocalSlot {
                                name: format!("__licm_array_sum_{sum_slot}"),
                                ty: Type::int(),
                                qword_count: 1,
                            });
                            preheader.push(SirStmt::Let {
                                slot: sum_slot,
                                init: *sum_expr,
                            });
                            if let SirStmt::Assign {
                                val: SirExpr::Binary { rhs, .. },
                                ..
                            } = &mut inner[0]
                            {
                                *rhs = Box::new(SirExpr::Var(sum_slot));
                            }
                            report.licm_hoists += 1;
                            report.estimated_cycles_saved += 32;
                        }
                    }
                }

                // 3. Runtime Loop-Invariant Divider Hoisting (`x / d` where `d` is invariant `Var(d_slot)` with `lo >= 1`)!
                let mut div_candidates: Vec<usize> = Vec::new();
                collect_invariant_runtime_divisors(&inner, &mutated_scalars, locals, &mut div_candidates);
                for d_slot in div_candidates {
                    // C9 divider facility: divisor invariance is
                    // re-derived by the checker from the body before
                    // anything materializes (fail-closed: on deny no
                    // slots are allocated and no preheader is
                    // inserted -- the loop body stays byte-identical
                    // under Certified). The per-site frame proof
                    // (S9) still gates each Div inside the rewrite.
                    if !crate::trust::admit_divisor_invariant(&inner, d_slot, report.p7_policy, report) {
                        continue;
                    }
                    // Slots allocate lazily inside the rewrite on the
                    // first admitted Div, so a Certified frame deny
                    // leaves no dead preheader behind.
                    let mut slots: Option<(usize, usize)> = None;
                    let count = rewrite_div_to_runtime_magic(&mut inner, d_slot, &mut slots, locals, report);
                    if count > 0 {
                        let (mul_slot, sh_slot) = slots.expect("rewrite allocates slots on first admitted Div");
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
                        report.runtime_invariants_hoisted += count;
                        report.estimated_cycles_saved += (count as u64) * 256;
                        report.notes.push(format!(
                            "Runtime invariant hoisting: hoisted Granlund-Montgomery reciprocal for loop-invariant divisor `{}`",
                            locals[d_slot].name
                        ));
                    }
                }

                let reduced_array_loop = canonicalize_full_array_reduction(
                    &start,
                    &end,
                    iter_slot,
                    &inner,
                    is_parallel,
                    locals,
                );

                out.extend(preheader);
                // S20/C10 gate: the canonicalization extractor
                // is a claim; admission requires the
                // full_array_reduction checker to re-derive the
                // exact serial-reduction shape (locals mirror
                // included). Hard deny at any policy -- on deny
                // the ForRange is emitted untouched below.
                let mut admitted_reduced = None;
                if let Some(reduced) = &reduced_array_loop {
                    let witness = crate::trust::StmtWitness {
                        rule: "full_array_reduction".to_string(),
                        before: vec![SirStmt::ForRange {
                            iter_slot,
                            start: start.clone(),
                            end: end.clone(),
                            body: inner.clone(),
                            is_parallel,
                        }],
                        after: vec![reduced.clone()],
                        callee: None,
                    };
                    if crate::trust::admit_full_array_reduction(&witness, locals, report) {
                        admitted_reduced = Some(reduced.clone());
                    }
                }
                if let Some(reduced) = admitted_reduced {
                    out.push(reduced);
                } else {
                    out.push(SirStmt::ForRange {
                        iter_slot,
                        start,
                        end,
                        body: inner,
                        is_parallel,
                    });
                }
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

/// Convert an exact serial `0..N` integer-array reduction into one `array_sum` call.
/// Requiring the entire loop body to be the accumulator update rules out writes to
/// the array and any additional per-iteration effects.
fn canonicalize_full_array_reduction(
    start: &SirExpr,
    end: &SirExpr,
    iter_slot: usize,
    body: &[SirStmt],
    is_parallel: bool,
    locals: &[LocalSlot],
) -> Option<SirStmt> {
    if is_parallel || !matches!(start, SirExpr::Int(0)) {
        return None;
    }
    let range_len = match end {
        SirExpr::Int(len) if *len >= 0 => usize::try_from(*len).ok()?,
        _ => return None,
    };
    let [SirStmt::Assign {
        slot,
        val: SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        },
    }] = body
    else {
        return None;
    };
    if !matches!(lhs.as_ref(), SirExpr::Var(lhs_slot) if lhs_slot == slot) {
        return None;
    }
    let (base_slot, index_slot) = match rhs.as_ref() {
        SirExpr::Index {
            base_slot,
            idx,
            elem_size: 8,
        } => match idx.as_ref() {
            SirExpr::Var(index_slot) => (*base_slot, *index_slot),
            _ => return None,
        },
        _ => return None,
    };
    if base_slot == *slot || base_slot == iter_slot || index_slot != iter_slot {
        return None;
    }
    if !matches!(
        locals.get(base_slot).map(|local| &local.ty),
        Some(Type::Array(elem, len))
            if *len == range_len && matches!(elem.as_ref(), Type::Int(_))
    ) {
        return None;
    }

    Some(SirStmt::Assign {
        slot: *slot,
        val: SirExpr::Binary {
            op: BinOp::Add,
            lhs: Box::new(SirExpr::Var(*slot)),
            rhs: Box::new(SirExpr::StdCall {
                func: StdFn::ArraySum,
                args: vec![SirExpr::Var(base_slot)],
            }),
            lhs_iv: Interval::full_i64(),
            rhs_iv: Interval::full_i64(),
        },
    })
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
    slots: &mut Option<(usize, usize)>,
    locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
) -> usize {
    fn rw_expr(
        e: &mut SirExpr,
        d_slot: usize,
        slots: &mut Option<(usize, usize)>,
        locals: &mut Vec<LocalSlot>,
        report: &mut SuperoptReport,
    ) -> usize {
        let mut c = 0;
        match e {
            SirExpr::Binary { lhs, rhs, .. } => {
                c += rw_expr(lhs, d_slot, slots, locals, report);
                c += rw_expr(rhs, d_slot, slots, locals, report);
            }
            SirExpr::Unary { expr: a, .. } => c += rw_expr(a, d_slot, slots, locals, report),
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                c += rw_expr(cond, d_slot, slots, locals, report);
                c += rw_expr(then_val, d_slot, slots, locals, report);
                c += rw_expr(else_val, d_slot, slots, locals, report);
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
            // P7 witness gate (S9/C2): runtime magic admission. The
            // checker re-derives the frame proof (divisor slot
            // interval >= 2, dividend >= 0) from the locals; on deny
            // the plain Div -- with its trap semantics -- is kept
            // under Certified (Legacy rewrites with the deny
            // recorded). The LICM collection guard stays as a
            // pre-filter; this checker is the authority.
            if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == d_slot)
                && lhs_iv.lo >= 0
                && crate::trust::admit_runtime_magic(locals, d_slot, lhs_iv, report.p7_policy, report)
            {
                // Lazy slot allocation (C9 divider facility): the
                // mul/sh slots exist only once a Div has actually
                // been admitted, so Certified frame denies leave
                // no dead locals/preheader behind.
                let (mul_slot, sh_slot) = *slots.get_or_insert_with(|| {
                    let m = locals.len();
                    locals.push(LocalSlot {
                        name: format!("__hoist_div_mul_{d_slot}"),
                        ty: Type::int(),
                        qword_count: 1,
                    });
                    let sh = locals.len();
                    locals.push(LocalSlot {
                        name: format!("__hoist_div_sh_{d_slot}"),
                        ty: Type::int(),
                        qword_count: 1,
                    });
                    (m, sh)
                });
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
                total += rw_expr(init, d_slot, slots, locals, report);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                total += rw_expr(idx, d_slot, slots, locals, report);
                total += rw_expr(val, d_slot, slots, locals, report);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                total += rw_expr(cond, d_slot, slots, locals, report);
                total += rewrite_div_to_runtime_magic(then_body, d_slot, slots, locals, report);
                total += rewrite_div_to_runtime_magic(else_body, d_slot, slots, locals, report);
            }
            _ => {}
        }
    }
    total
}

fn prune_unread_and_collapse_stmts(
    stmts: Vec<SirStmt>,
    global_reads: &HashSet<usize>,
    param_slots: &HashSet<usize>,
    report: &mut SuperoptReport,
    changed: &mut bool,
    func_view: &SirFunc,
) -> Vec<SirStmt> {
    let mut out: Vec<SirStmt> = Vec::with_capacity(stmts.len());
    for s in stmts {
        match s {
            SirStmt::Let { slot, ref init }
                if !param_slots.contains(&slot)
                    && !global_reads.contains(&slot)
                    && is_side_effect_free(init)
                    && !matches!(
                        init,
                        SirExpr::ArrayLit { .. }
                            | SirExpr::ArrayRepeat { .. }
                            | SirExpr::StructLit { .. }
                    ) =>
            {
                // P7 gate (S7): dead_unread_store.
                let witness = crate::trust::StmtWitness {
                    rule: "dead_unread_store".to_string(),
                    before: vec![SirStmt::Let { slot, init: init.clone() }],
                    after: Vec::new(),
                    callee: None,
                };
                if crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report) {
                    report.dce_eliminations += 1;
                    *changed = true;
                } else {
                    out.push(SirStmt::Let { slot, init: init.clone() });
                }
            }
            SirStmt::Assign { slot, ref val }
                if !param_slots.contains(&slot)
                    && !global_reads.contains(&slot)
                    && is_side_effect_free(val)
                    && !matches!(
                        val,
                        SirExpr::ArrayLit { .. }
                            | SirExpr::ArrayRepeat { .. }
                            | SirExpr::StructLit { .. }
                    ) =>
            {
                // P7 gate (S7): dead_unread_store.
                let witness = crate::trust::StmtWitness {
                    rule: "dead_unread_store".to_string(),
                    before: vec![SirStmt::Assign { slot, val: val.clone() }],
                    after: Vec::new(),
                    callee: None,
                };
                if crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report) {
                    report.dce_eliminations += 1;
                    *changed = true;
                } else {
                    out.push(SirStmt::Assign { slot, val: val.clone() });
                }
            }
            SirStmt::Assign { slot, val } => {
                // Collapse adjacent `Let { slot: s, init: pure_0 }; Assign { slot: s, val }` -> `Let { slot: s, init: val }`!
                let can_collapse = match out.last() {
                    Some(SirStmt::Let {
                        slot: prev_slot,
                        init: prev_init,
                    }) => {
                        *prev_slot == slot
                            && is_side_effect_free(prev_init)
                            && !matches!(
                                prev_init,
                                SirExpr::ArrayLit { .. }
                                    | SirExpr::ArrayRepeat { .. }
                                    | SirExpr::StructLit { .. }
                            )
                            && count_slot_reads_expr(&val, slot) == 0
                    }
                    _ => false,
                };
                // P7 gate (S7): let_assign_collapse. The dropped
                // initializer must be droppable (a trapping one keeps
                // both statements under Certified).
                let collapse_ok = can_collapse && {
                    let prev = match out.last() {
                        Some(SirStmt::Let { slot: ps, init: pi }) => SirStmt::Let { slot: *ps, init: pi.clone() },
                        _ => unreachable!(),
                    };
                    let witness = crate::trust::StmtWitness {
                        rule: "let_assign_collapse".to_string(),
                        before: vec![prev, SirStmt::Assign { slot, val: val.clone() }],
                        after: vec![SirStmt::Let { slot, init: val.clone() }],
                        callee: None,
                    };
                    crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report)
                };
                if collapse_ok {
                    out.pop();
                    out.push(SirStmt::Let { slot, init: val });
                    *changed = true;
                } else {
                    out.push(SirStmt::Assign { slot, val });
                }
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: prune_unread_and_collapse_stmts(
                    then_body,
                    global_reads,
                    param_slots,
                    report,
                    changed,
                    func_view,
                ),
                else_body: prune_unread_and_collapse_stmts(
                    else_body,
                    global_reads,
                    param_slots,
                    report,
                    changed,
                    func_view,
                ),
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
                body: prune_unread_and_collapse_stmts(
                    body,
                    global_reads,
                    param_slots,
                    report,
                    changed,
                    func_view,
                ),
                is_parallel,
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: prune_unread_and_collapse_stmts(
                    body,
                    global_reads,
                    param_slots,
                    report,
                    changed,
                func_view,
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
                    .map(|(vs, cb)| {
                        (
                            vs,
                            prune_unread_and_collapse_stmts(
                                cb,
                                global_reads,
                                param_slots,
                                report,
                                changed,
                            func_view,
                            ),
                        )
                    })
                    .collect(),
                default_body: prune_unread_and_collapse_stmts(
                    default_body,
                    global_reads,
                    param_slots,
                    report,
                    changed,
                func_view,
                ),
            }),
            SirStmt::CfgGraph { entry, blocks } => out.push(SirStmt::CfgGraph {
                entry,
                blocks: blocks
                    .into_iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: prune_unread_and_collapse_stmts(
                            b.stmts,
                            global_reads,
                            param_slots,
                            report,
                            changed,
                        func_view,
                        ),
                        term: b.term,
                    })
                    .collect(),
            }),
            other => out.push(other),
        }
    }
    out
}

fn run_dce_stmts(stmts: Vec<SirStmt>, report: &mut SuperoptReport, func_view: &SirFunc) -> Vec<SirStmt> {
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
                // P7 gate (S7): dead_unread_store.
                let witness = crate::trust::StmtWitness {
                    rule: "dead_unread_store".to_string(),
                    before: vec![SirStmt::Let { slot, init: init.clone() }],
                    after: Vec::new(),
                    callee: None,
                };
                if crate::trust::admit_stmt_witness(&witness, func_view, report.p7_policy, report) {
                    report.dce_eliminations += 1;
                } else {
                    out.push(SirStmt::Let { slot, init: init.clone() });
                }
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push(SirStmt::If {
                    cond,
                    then_body: run_dce_stmts(then_body, report, func_view),
                    else_body: run_dce_stmts(else_body, report, func_view),
                });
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
                    body: run_dce_stmts(body, report, func_view),
                    is_parallel,
                });
            }
            SirStmt::While { cond, body } => {
                out.push(SirStmt::While {
                    cond,
                    body: run_dce_stmts(body, report, func_view),
                });
            }
            other => out.push(other),
        }
    }
    forward_single_use_lets(out, report, func_view)
}

fn is_pure_scalar_forwardable(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::Var(_) => true,
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => is_pure_scalar_forwardable(a),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs) => {
            is_pure_scalar_forwardable(lhs) && is_pure_scalar_forwardable(rhs)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_none_or(|b| is_pure_scalar_forwardable(b))
                && is_pure_scalar_forwardable(index)
        }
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
            is_pure_scalar_forwardable(cond)
                && is_pure_scalar_forwardable(then_val)
                && is_pure_scalar_forwardable(else_val)
        }
        _ => false,
    }
}

fn count_slot_reads_expr(e:&SirExpr,target:usize)->usize{
    let implicit=match e{
        SirExpr::Var(slot)|SirExpr::Index {base_slot:slot,..}|SirExpr::SafeGetOr {base_slot:slot,..}|SirExpr::FieldLoad {base_slot:slot,..}=>usize::from(*slot==target),
        SirExpr::RuntimeDivMagic {mul_slot,shift_slot,..}=>usize::from(*mul_slot==target)+usize::from(*shift_slot==target),
        _=>0,
    };
    implicit+crate::sir_verify::expr_children(e).map(|child|count_slot_reads_expr(child,target)).sum::<usize>()
}

fn count_slot_reads_stmt(s: &SirStmt, target: usize) -> usize {
    match s {
        SirStmt::Let { init, .. }
        | SirStmt::Assign { val: init, .. }
        | SirStmt::Expr(init)
        | SirStmt::Return(Some(init)) => count_slot_reads_expr(init, target),
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => {
            usize::from(*base_slot == target)
                + count_slot_reads_expr(idx, target)
                + count_slot_reads_expr(val, target)
        }
        SirStmt::FieldAssign { base_slot, val, .. } => {
            usize::from(*base_slot == target) + count_slot_reads_expr(val, target)
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            count_slot_reads_expr(cond, target)
                + then_body.iter().map(|x| count_slot_reads_stmt(x, target)).sum::<usize>()
                + else_body.iter().map(|x| count_slot_reads_stmt(x, target)).sum::<usize>()
        }
        SirStmt::While { cond, body } => {
            count_slot_reads_expr(cond, target)
                + body.iter().map(|x| count_slot_reads_stmt(x, target)).sum::<usize>()
        }
        SirStmt::ForRange {
            start, end, body, ..
        } => {
            count_slot_reads_expr(start, target)
                + count_slot_reads_expr(end, target)
                + body.iter().map(|x| count_slot_reads_stmt(x, target)).sum::<usize>()
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            count_slot_reads_expr(scrut, target)
                + cases
                    .iter()
                    .flat_map(|(_, cb)| cb.iter())
                    .map(|x| count_slot_reads_stmt(x, target))
                    .sum::<usize>()
                + default_body
                    .iter()
                    .map(|x| count_slot_reads_stmt(x, target))
                    .sum::<usize>()
        }
        SirStmt::TailCallSelf { args } => {
            args.iter().map(|a| count_slot_reads_expr(a, target)).sum()
        }
        SirStmt::SimdVecLoop {
            kind,
            dst_slot,
            src_a,
            src_b,
            ..
        } => {
            usize::from(*dst_slot == target)
                + usize::from(*src_a == target)
                + src_b.map_or(0, |b| usize::from(b == target))
                + kind.dyn_len_slot().map_or(0, |l| usize::from(l == target))
        }
        SirStmt::Prefetch { base_slot, idx } => {
            usize::from(*base_slot == target) + count_slot_reads_expr(idx, target)
        }
        SirStmt::CfgGraph { blocks, .. } => blocks
            .iter()
            .map(|b| {
                b.stmts
                    .iter()
                    .map(|st| count_slot_reads_stmt(st, target))
                    .sum::<usize>()
                    + match &b.term {
                        SirCfgTerm::Branch { cond, .. } => count_slot_reads_expr(cond, target),
                        SirCfgTerm::Return(Some(e)) => count_slot_reads_expr(e, target),
                        _ => 0,
                    }
            })
            .sum(),
        SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => 0,
    }
}

fn subst_slot_in_expr(e: &mut SirExpr, target: usize, repl: &SirExpr) {
    match e {
        SirExpr::Var(s) if *s == target => *e = repl.clone(),
        SirExpr::Index { idx, .. } => subst_slot_in_expr(idx, target, repl),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            subst_slot_in_expr(idx, target, repl);
            subst_slot_in_expr(fallback, target, repl);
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
        | SirExpr::ClosedFormXorZeroToN { end: a } => subst_slot_in_expr(a, target, repl),
        SirExpr::ClosedFormLinearSum { start, end, .. } => {
            subst_slot_in_expr(start, target, repl);
            subst_slot_in_expr(end, target, repl);
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            subst_slot_in_expr(lhs, target, repl);
            subst_slot_in_expr(rhs, target, repl);
        }
        SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        }
        | SirExpr::Fma { a, b, c } => {
            subst_slot_in_expr(a, target, repl);
            subst_slot_in_expr(b, target, repl);
            subst_slot_in_expr(c, target, repl);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                subst_slot_in_expr(b, target, repl);
            }
            subst_slot_in_expr(index, target, repl);
        }
        SirExpr::ArrayRepeat {val,..}=>subst_slot_in_expr(val,target,repl),
        SirExpr::RuntimeDivMagic {dividend,divisor,..}=>{subst_slot_in_expr(dividend,target,repl);subst_slot_in_expr(divisor,target,repl);},
        SirExpr::Clamp(a,b,c)=>{subst_slot_in_expr(a,target,repl);subst_slot_in_expr(b,target,repl);subst_slot_in_expr(c,target,repl);},
        SirExpr::ParReduce {iter_slot,start,end,init,body_expr,..}=>{subst_slot_in_expr(start,target,repl);subst_slot_in_expr(end,target,repl);subst_slot_in_expr(init,target,repl);if *iter_slot!=target{subst_slot_in_expr(body_expr,target,repl);}},
        SirExpr::ArrayLit {elems:args,..}|SirExpr::StructLit {fields:args,..}|SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                subst_slot_in_expr(a, target, repl);
            }
        }
        _ => {}
    }
}

fn subst_slot_in_stmt_nonloop(s: &mut SirStmt, target: usize, repl: &SirExpr) -> bool {
    match s {
        SirStmt::Let { init, .. }
        | SirStmt::Assign { val: init, .. }
        | SirStmt::Expr(init)
        | SirStmt::Return(Some(init)) => {
            if crate::sir_verify::takes_shared_address(init){return false;}
            subst_slot_in_expr(init, target, repl);
            true
        }
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } if *base_slot != target => {
            if crate::sir_verify::takes_shared_address(idx)||crate::sir_verify::takes_shared_address(val){return false;}
            subst_slot_in_expr(idx, target, repl);
            subst_slot_in_expr(val, target, repl);
            true
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            if then_body
                .iter()
                .chain(else_body.iter())
                .any(|x| {
                    matches!(
                        x,
                        SirStmt::ForRange { .. } | SirStmt::While { .. } | SirStmt::CfgGraph { .. }
                    )
                })
            {
                return false;
            }
            if crate::sir_verify::takes_shared_address(cond){return false;}
            subst_slot_in_expr(cond, target, repl);
            for x in then_body {
                if !subst_slot_in_stmt_nonloop(x, target, repl) {
                    return false;
                }
            }
            for x in else_body {
                if !subst_slot_in_stmt_nonloop(x, target, repl) {
                    return false;
                }
            }
            true
        }
        SirStmt::TailCallSelf { args } => {
            if args.iter().any(crate::sir_verify::takes_shared_address){return false;}
            for a in args {
                subst_slot_in_expr(a, target, repl);
            }
            true
        }
        _ => false,
    }
}

fn forward_single_use_lets(
    mut stmts: Vec<SirStmt>,
    report: &mut SuperoptReport,
    func_view: &SirFunc,
) -> Vec<SirStmt> {
    let mut i = 0;
    while i < stmts.len() {
        let candidate = match &stmts[i] {
            SirStmt::Let { slot, init }
                if is_pure_scalar_forwardable(init) && !expr_reads_slot(init, *slot) =>
            {
                Some((*slot, init.clone()))
            }
            _ => None,
        };
        if let Some((slot, init)) = candidate {
            let rest = &stmts[i + 1..];
            let mut written_after = HashSet::new();
            let mut mem_unused = HashSet::new();
            collect_mutations(rest, &mut written_after, &mut mem_unused);
            let total_reads: usize = rest.iter().map(|s| count_slot_reads_stmt(s, slot)).sum();
            if !written_after.contains(&slot) && total_reads == 1 {
                let mut deps = HashSet::new();
                collect_read_slots_expr(&init, &mut deps);
                if let Some(rel_use) = rest.iter().position(|s| count_slot_reads_stmt(s, slot) == 1)
                {
                    let mut between_writes = HashSet::new();
                    let mut between_mems = HashSet::new();
                    collect_mutations(&rest[..rel_use], &mut between_writes, &mut between_mems);
                    let can_subst = deps.is_disjoint(&between_writes)
                        && !matches!(
                            rest[rel_use],
                            SirStmt::ForRange { .. }
                                | SirStmt::While { .. }
                                | SirStmt::Switch { .. }
                                | SirStmt::CfgGraph { .. }
                        );
                    if can_subst {
                        let target_idx = i + 1 + rel_use;
                        let mut trial = stmts[target_idx].clone();
                        if subst_slot_in_stmt_nonloop(&mut trial, slot, &init)&&count_slot_reads_stmt(&trial,slot)==0 {
                            // S16/C14 gate: the single_use_forward
                            // checker re-derives the whole window
                            // (recount, interference, substitution)
                            // before any mutation; deny keeps the
                            // Let and applies nothing.
                            let mut before_w = Vec::with_capacity(rel_use + 2);
                            before_w.push(stmts[i].clone());
                            before_w.extend(rest[..rel_use].iter().cloned());
                            before_w.push(stmts[target_idx].clone());
                            let mut after_w: Vec<SirStmt> = before_w[1..].to_vec();
                            *after_w.last_mut().expect("window has a use stmt") = trial.clone();
                            let witness = crate::trust::StmtWitness {
                                rule: "single_use_forward".to_string(),
                                before: before_w,
                                after: after_w,
                                callee: None,
                            };
                            if crate::trust::admit_single_use_forward(&witness, func_view, report) {
                                stmts[target_idx] = trial;
                                stmts.remove(i);
                                report.dce_eliminations += 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    stmts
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

fn collect_expr_mem_mutations(e: &SirExpr, num_locals: usize, mems: &mut HashSet<usize>) {
    match e {
        SirExpr::StdCall {
            func:
                StdFn::BufWrite
                | StdFn::BufFill
                | StdFn::BufCopy
                | StdFn::DmaWrite
                | StdFn::DmaSubmit
                | StdFn::DmaComplete
                | StdFn::DmaFree
                | StdFn::AtomicStore
                | StdFn::AtomicFetchAdd
                | StdFn::AtomicCas
                | StdFn::ArraySort
                | StdFn::ArrayReverse
                | StdFn::FreeBuf,
            args,
        } => {
            if let Some(SirExpr::Var(bs)) = args.first() {
                mems.insert(*bs);
            }
            for a in args {
                collect_expr_mem_mutations(a, num_locals, mems);
            }
        }
        SirExpr::StdCall {
            func: StdFn::TryResizeBuf | StdFn::MapPages | StdFn::ProtectPages | StdFn::UnmapPages | StdFn::HostClockRead | StdFn::HostFstat | StdFn::HostLstat | StdFn::HostReadDir | StdFn::HostRead | StdFn::SretStore { .. } | StdFn::SliceSet { .. },
            args,
        } => {
            // Mutating through a slice variable may alias any local array/buffer in scope!
            for s in 0..num_locals {
                mems.insert(s);
            }
            for a in args {
                collect_expr_mem_mutations(a, num_locals, mems);
            }
        }
        SirExpr::Call { args, .. } => {
            for a in args {
                match a {
                    SirExpr::StdCall {
                        func: StdFn::SretBorrow | StdFn::SliceFromArray | StdFn::SliceFromBuf,
                        args: sargs,
                    } => {
                        if let Some(SirExpr::Var(bs)) = sargs.first() {
                            mems.insert(*bs);
                        }
                    }
                    SirExpr::Var(_) | SirExpr::Select {..} | SirExpr::Call {..} |
                    SirExpr::StdCall {func:StdFn::SliceSubslice {..}|StdFn::FatPtrMake,args:_} => {
                        // A slice variable, reborrow/subslice or returned view
                        // may alias backing storage, not just its pointer slot.
                        for s in 0..num_locals {
                            mems.insert(s);
                        }
                    }
                    _ => {}
                }
                collect_expr_mem_mutations(a, num_locals, mems);
            }
        }
        SirExpr::StdCall { args, .. } => {
            for a in args {
                collect_expr_mem_mutations(a, num_locals, mems);
            }
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_expr_mem_mutations(lhs, num_locals, mems);
            collect_expr_mem_mutations(rhs, num_locals, mems);
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_expr_mem_mutations(a, num_locals, mems),
        SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c } => {
            collect_expr_mem_mutations(a, num_locals, mems);
            collect_expr_mem_mutations(b, num_locals, mems);
            collect_expr_mem_mutations(c, num_locals, mems);
        }
        _ => {}
    }
}

fn collect_mutations(
    stmts: &[SirStmt],
    scalars: &mut HashSet<usize>,
    mems: &mut HashSet<usize>,
) {
    for s in stmts {
        match s {
            SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                scalars.insert(*slot);
                collect_expr_mem_mutations(init, 64, mems);
            }
            SirStmt::IndexAssign { base_slot, idx, val } => {
                mems.insert(*base_slot);
                collect_expr_mem_mutations(idx, 64, mems);
                collect_expr_mem_mutations(val, 64, mems);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                mems.insert(*base_slot);
                collect_expr_mem_mutations(val, 64, mems);
            }
            SirStmt::Expr(e) | SirStmt::Return(Some(e)) => {
                collect_expr_mem_mutations(e, 64, mems);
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
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_mutations(&b.stmts, scalars, mems);
                }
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
        SirExpr::Await { future_slot } => {
            out.insert(*future_slot);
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
                kind,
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
                if let Some(ls) = kind.dyn_len_slot() {
                    out.insert(ls);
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
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_read_slots_stmts(&b.stmts, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => collect_read_slots_expr(cond, out),
                        SirCfgTerm::Return(Some(v)) => collect_read_slots_expr(v, out),
                        _ => {}
                    }
                }
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => {}
        }
    }
}

/// Post-EGraph/STOKE scalar codegen preparation:
/// 1. Re-stamps proven non-negative `Interval` (`[0, i64::MAX]`) onto `SirExpr::Binary` operands
///    derived from `ForRange` induction variables (`start >= 0`), unlocking 3-instruction hoisted
///    unsigned Granlund-Montgomery `mul r8`/`mul r9` and 2x scalar loop unrolling!
/// 2. Reassociates `(acc + a) + b` -> `acc + (a + b)` on self-accumulating `Assign` statements
///    so `acc` updates in-place (`add <hw_reg>, rax`) while keeping `a` at `scratch_depth == 0`!
pub fn finalize_scalar_codegen_prep(func: &mut SirFunc, report: &mut crate::ast::SuperoptReport) {
    let mut nonneg = HashSet::new();
    // Locals-only view for witness checkers (the prep walk holds
    // &mut body slices, so the full &SirFunc cannot be threaded).
    let func_view = crate::trust::locals_only_view(func);
    prep_stmts(&mut func.body, &mut nonneg, &func_view, report);
}

fn expr_proven_nonneg(e: &SirExpr, nonneg_slots: &HashSet<usize>) -> bool {
    match e {
        SirExpr::Int(v) => *v >= 0,
        SirExpr::Bool(_) => true,
        SirExpr::Var(s) => nonneg_slots.contains(s),
        SirExpr::Popcnt(_) | SirExpr::Tzcnt(_) | SirExpr::Lzcnt(_) => true,
        SirExpr::Binary {
            op: BinOp::BitAnd,
            lhs,
            rhs,
            ..
        } => expr_proven_nonneg(lhs, nonneg_slots) || expr_proven_nonneg(rhs, nonneg_slots),
        SirExpr::Binary {
            op: BinOp::Div | BinOp::Rem | BinOp::Shr,
            lhs,
            rhs,
            ..
        } => expr_proven_nonneg(lhs, nonneg_slots) && expr_proven_nonneg(rhs, nonneg_slots),
        SirExpr::Select {
            then_val, else_val, ..
        } => expr_proven_nonneg(then_val, nonneg_slots) && expr_proven_nonneg(else_val, nonneg_slots),
        _ => false,
    }
}

fn stamp_nonneg_expr(e: &mut SirExpr, nonneg_slots: &HashSet<usize>) {
    match e {
        SirExpr::Binary {
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
            ..
        } => {
            stamp_nonneg_expr(lhs, nonneg_slots);
            stamp_nonneg_expr(rhs, nonneg_slots);
            if lhs_iv.lo < 0 && expr_proven_nonneg(lhs, nonneg_slots) {
                *lhs_iv = Interval::range(0, i128::from(i64::MAX));
            }
            if rhs_iv.lo < 0 && expr_proven_nonneg(rhs, nonneg_slots) {
                *rhs_iv = Interval::range(0, i128::from(i64::MAX));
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
        | SirExpr::Index { idx: a, .. } => stamp_nonneg_expr(a, nonneg_slots),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            stamp_nonneg_expr(idx, nonneg_slots);
            stamp_nonneg_expr(fallback, nonneg_slots);
        }
        SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            stamp_nonneg_expr(lhs, nonneg_slots);
            stamp_nonneg_expr(rhs, nonneg_slots);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                stamp_nonneg_expr(b, nonneg_slots);
            }
            stamp_nonneg_expr(index, nonneg_slots);
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        }
        | SirExpr::Fma {
            a: cond,
            b: then_val,
            c: else_val,
        }
        | SirExpr::Clamp(cond, then_val, else_val) => {
            stamp_nonneg_expr(cond, nonneg_slots);
            stamp_nonneg_expr(then_val, nonneg_slots);
            stamp_nonneg_expr(else_val, nonneg_slots);
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            for a in args {
                stamp_nonneg_expr(a, nonneg_slots);
            }
        }
        _ => {}
    }
}

fn extract_left_acc_add(e: &SirExpr, slot: usize) -> Option<SirExpr> {
    match e {
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot) {
                Some((**rhs).clone())
            } else if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == slot) {
                Some((**lhs).clone())
            } else if let Some(rem_l) = extract_left_acc_add(lhs, slot) {
                Some(SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(rem_l),
                    rhs: rhs.clone(),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn try_reassociate_acc_add(
    slot: usize,
    val: &mut SirExpr,
    func_view: &SirFunc,
    report: &mut crate::ast::SuperoptReport,
) {
    // Recursively flatten `(((Var(slot) + a) + b) + c)` -> `Var(slot) + ((a + b) + c)`
    // (exact 2's complement associativity) so `SirStmt::Assign` hits 1-cycle `add <hw>, rax`!
    // P7 witness gate (S8/B6): add_reassociate_right. The checker
    // recomputes the acc-stripped spine, requires before != after,
    // int-typed acc, and no acc read inside the rest; on deny the
    // value keeps its original nesting (Legacy still flattens with
    // the deny recorded).
    let candidate = if let SirExpr::Binary {
        op: BinOp::Add,
        lhs,
        rhs,
        ..
    } = val
    {
        if !matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot) {
            extract_left_acc_add(lhs, slot).map(|rem_l| {
                let rhs_cloned = (**rhs).clone();
                SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(SirExpr::Var(slot)),
                    rhs: Box::new(SirExpr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(rem_l),
                        rhs: Box::new(rhs_cloned),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    }),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                }
            })
        } else {
            None
        }
    } else {
        None
    };
    if let Some(candidate) = candidate {
        let witness = crate::trust::RewriteWitness {
            rule: crate::trust::RewriteRule::AddReassociateRight.name().to_string(),
            before: val.clone(),
            after: candidate.clone(),
        };
        if crate::trust::admit_rewrite(&witness, func_view, report.p7_policy, report) {
            *val = candidate;
        }
    }
}

fn collect_written_slots_stmt(s: &SirStmt, out: &mut HashSet<usize>) {
    match s {
        SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => {
            out.insert(*slot);
        }
        SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
            out.insert(*base_slot);
        }
        SirStmt::SimdVecLoop { dst_slot, .. } => {
            out.insert(*dst_slot);
        }
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            for bs in then_body {
                collect_written_slots_stmt(bs, out);
            }
            for bs in else_body {
                collect_written_slots_stmt(bs, out);
            }
        }
        SirStmt::While { body, .. } => {
            for bs in body {
                collect_written_slots_stmt(bs, out);
            }
        }
        SirStmt::ForRange {
            iter_slot, body, ..
        } => {
            out.insert(*iter_slot);
            for bs in body {
                collect_written_slots_stmt(bs, out);
            }
        }
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            for (_, cb) in cases {
                for bs in cb {
                    collect_written_slots_stmt(bs, out);
                }
            }
            for bs in default_body {
                collect_written_slots_stmt(bs, out);
            }
        }
        SirStmt::CfgGraph { blocks, .. } => {
            for b in blocks {
                for bs in &b.stmts {
                    collect_written_slots_stmt(bs, out);
                }
            }
        }
        _ => {}
    }
}

fn prep_stmts(stmts: &mut [SirStmt], nonneg_slots: &mut HashSet<usize>, func_view: &SirFunc, report: &mut crate::ast::SuperoptReport) {
    // Collect any slot mutated anywhere in this block so we never mark mutated locals non-negative
    let mut mutated = HashSet::new();
    for s in stmts.iter() {
        collect_written_slots_stmt(s, &mut mutated);
    }
    for s in stmts.iter_mut() {
        match s {
            SirStmt::Let { slot, init } => {
                stamp_nonneg_expr(init, nonneg_slots);
                if !mutated.contains(slot) && expr_proven_nonneg(init, nonneg_slots) {
                    nonneg_slots.insert(*slot);
                } else {
                    nonneg_slots.remove(slot);
                }
            }
            SirStmt::Assign { slot, val } => {
                nonneg_slots.remove(slot);
                try_reassociate_acc_add(*slot, val, func_view, report);
                stamp_nonneg_expr(val, nonneg_slots);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                stamp_nonneg_expr(idx, nonneg_slots);
                stamp_nonneg_expr(val, nonneg_slots);
            }
            SirStmt::FieldAssign { val, .. } | SirStmt::Expr(val) => {
                stamp_nonneg_expr(val, nonneg_slots);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                stamp_nonneg_expr(cond, nonneg_slots);
                let mut t_set = nonneg_slots.clone();
                let mut e_set = nonneg_slots.clone();
                prep_stmts(then_body, &mut t_set, func_view, report);
                prep_stmts(else_body, &mut e_set, func_view, report);
            }
            SirStmt::While { cond, body } => {
                let mut body_mut = HashSet::new();
                for bs in body.iter() {
                    collect_written_slots_stmt(bs, &mut body_mut);
                }
                let mut inner_set: HashSet<usize> = nonneg_slots
                    .iter()
                    .copied()
                    .filter(|sl| !body_mut.contains(sl))
                    .collect();
                stamp_nonneg_expr(cond, &inner_set);
                prep_stmts(body, &mut inner_set, func_view, report);
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                stamp_nonneg_expr(start, nonneg_slots);
                stamp_nonneg_expr(end, nonneg_slots);
                let mut body_mut = HashSet::new();
                for bs in body.iter() {
                    collect_written_slots_stmt(bs, &mut body_mut);
                }
                let mut inner_set: HashSet<usize> = nonneg_slots
                    .iter()
                    .copied()
                    .filter(|sl| !body_mut.contains(sl))
                    .collect();
                if !body_mut.contains(iter_slot) && expr_proven_nonneg(start, nonneg_slots) {
                    inner_set.insert(*iter_slot);
                }
                prep_stmts(body, &mut inner_set, func_view, report);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                stamp_nonneg_expr(scrut, nonneg_slots);
                for (_, cb) in cases {
                    let mut c_set = nonneg_slots.clone();
                    prep_stmts(cb, &mut c_set, func_view, report);
                }
                let mut d_set = nonneg_slots.clone();
                prep_stmts(default_body, &mut d_set, func_view, report);
            }
            SirStmt::Return(Some(e)) => stamp_nonneg_expr(e, nonneg_slots),
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    stamp_nonneg_expr(a, nonneg_slots);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                let mut body_mut = HashSet::new();
                for b in blocks.iter() {
                    for bs in &b.stmts {
                        collect_written_slots_stmt(bs, &mut body_mut);
                    }
                }
                let inner_base: HashSet<usize> = nonneg_slots
                    .iter()
                    .copied()
                    .filter(|sl| !body_mut.contains(sl))
                    .collect();
                for b in blocks.iter_mut() {
                    let mut b_set = inner_base.clone();
                    prep_stmts(&mut b.stmts, &mut b_set, func_view, report);
                    match &mut b.term {
                        SirCfgTerm::Branch { cond, .. } => stamp_nonneg_expr(cond, &b_set),
                        SirCfgTerm::Return(Some(e)) => stamp_nonneg_expr(e, &b_set),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}


#[cfg(test)]
mod value_key_tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn binary(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
        SirExpr::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs),
            lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
    }

    fn hash(key: &ValueKey) -> u64 {
        let mut h = DefaultHasher::new();
        key.hash(&mut h);
        h.finish()
    }

    #[test]
    fn structural_order_is_total_and_consistent_with_equality_and_hashing() {
        let x = || Box::new(ValueKey::SlotVer(7, 2));
        let values = vec![
            ValueKey::Int(-1), ValueKey::Int(10), ValueKey::FloatBits(u64::MAX),
            ValueKey::Bool(false), ValueKey::Str(8), ValueKey::SlotVer(7, 2),
            ValueKey::SlotVer(7, 3), ValueKey::Unary(UnaryOp::Neg, x()),
            ValueKey::Bin(BinOp::Add, x(), Box::new(ValueKey::Int(2))),
            ValueKey::AndNot(x(), Box::new(ValueKey::Int(0))), ValueKey::Blsr(x()),
            ValueKey::Blsi(x()), ValueKey::Popcnt(x()), ValueKey::Lea(None, x(), 2, -1),
            ValueKey::Lea(Some(x()), x(), 2, -1), ValueKey::MemLoad(1, 2, x()),
            ValueKey::BufLoad(1, 2, x()),
        ];
        for a in &values { for b in &values {
            assert_eq!(a.cmp(b), b.cmp(a).reverse());
            assert_eq!(a.cmp(b).is_eq(), a == b);
            if a == b { assert_eq!(hash(a), hash(b)); }
            for c in &values {
                if a <= b && b <= c { assert!(a <= c); }
            }
        }}
    }

    #[test]
    fn commutative_keys_match_recursively_but_ordered_operations_do_not() {
        let state = SsaMemState::default();
        let a = binary(BinOp::Sub, SirExpr::Var(10), SirExpr::Int(-4));
        let b = binary(BinOp::BitXor, SirExpr::Var(2), SirExpr::Int(100));
        for op in [BinOp::Add, BinOp::Mul, BinOp::BitAnd, BinOp::BitOr,
            BinOp::BitXor, BinOp::Eq, BinOp::Ne] {
            let lhs = state.value_key(&binary(op, a.clone(), b.clone())).unwrap();
            let rhs = state.value_key(&binary(op, b.clone(), a.clone())).unwrap();
            assert_eq!(lhs, rhs, "{op:?}");
            assert_eq!(hash(&lhs), hash(&rhs));
        }
        for op in [BinOp::Sub, BinOp::Shl, BinOp::Shr, BinOp::Lt, BinOp::Le,
            BinOp::Gt, BinOp::Ge, BinOp::SafeDiv] {
            assert_ne!(state.value_key(&binary(op, a.clone(), b.clone())),
                       state.value_key(&binary(op, b.clone(), a.clone())), "{op:?}");
        }
        for op in [BinOp::And, BinOp::Or, BinOp::Div, BinOp::Rem] {
            assert!(state.value_key(&binary(op, a.clone(), b.clone())).is_none());
        }
    }

    #[test]
    fn gvn_reuses_commuted_expression_but_not_after_scalar_redefinition() {
        let mut locals = vec![LocalSlot { name: "x".into(), ty: Type::int(), qword_count: 1 }; 6];
        let mut body = vec![
            SirStmt::Let { slot: 2, init: binary(BinOp::Add, SirExpr::Var(0), SirExpr::Var(1)) },
            SirStmt::Let { slot: 3, init: binary(BinOp::Add, SirExpr::Var(1), SirExpr::Var(0)) },
            SirStmt::Assign { slot: 0, val: SirExpr::Int(9) },
            SirStmt::Let { slot: 4, init: binary(BinOp::Add, SirExpr::Var(1), SirExpr::Var(0)) },
        ];
        let mut report = SuperoptReport::default();
        // S17: the gate's checker consults func_view.locals for
        // the avail-slot type mirror, so the view must carry this
        // body's locals (previously any func_view worked).
        let func_view = SirFunc {
            name: "f".into(),
            params: Vec::new(),
            ret_ty: Type::int(),
            is_pure: false,
            is_async: false,
            locals: locals.clone(),
            body: Vec::new(),
            span: crate::span::Span::default(),
        };
        run_gvn_memssa_block(&mut body, &mut locals, &func_view, &mut SsaMemState::default(), &mut report);
        assert!(matches!(&body[1], SirStmt::Let { init: SirExpr::Var(2), .. }));
        assert!(!matches!(&body[3], SirStmt::Let { init: SirExpr::Var(2), .. }));
        assert!(report.ssa_gvn_eliminations > 0);
    }

    #[test]
    fn gvn_does_not_move_or_eliminate_effectful_operands() {
        let mut state = SsaMemState::default();
        let effect = || SirExpr::StdCall { func: StdFn::Exit, args: vec![SirExpr::Int(101)] };
        let mut expr = binary(BinOp::Mul, effect(), SirExpr::Int(0));
        let original = expr.clone();
        let mut report = SuperoptReport::default();
        assert!(state.value_key(&expr).is_none());
        let func_view = crate::compile_to_sir_with_tier("fn main() -> int { return 7 }", crate::ast::OptTier::O0).unwrap().funcs.remove(0);
        rewrite_expr_gvn_mem(&mut expr, &state, true, &mut report, &func_view, &mut None, &mut Vec::new());
        assert_eq!(expr, original);
        state.bump_mem(0);
        for func in [StdFn::ScopedExecute {worker:0},StdFn::ScopedRun {worker:0},StdFn::ScopedWordCreate,StdFn::ScopedWordDrop,StdFn::ScopedWordLoad,StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake] {
            let effect=SirExpr::StdCall {func,args:vec![SirExpr::Var(0);func.signature().arguments.len()]};
            let mut expr=binary(BinOp::Mul,effect,SirExpr::Int(0));
            let original=expr.clone();
            assert!(state.value_key(&expr).is_none(),"{func:?}");
            rewrite_expr_gvn_mem(&mut expr,&state,true,&mut report,&func_view,&mut None,&mut Vec::new());
            assert_eq!(expr,original,"{func:?}");
        }
    }

    #[test]
    fn versions_and_memory_objects_are_distinct_even_when_nested_in_commutative_keys() {
        let mut state = SsaMemState::default();
        let load = || SirExpr::StdCall { func: StdFn::BufRead, args: vec![SirExpr::Var(7), SirExpr::Var(4)] };
        let expr = || binary(BinOp::Add, load(), SirExpr::Var(3));
        let first = state.value_key(&expr()).unwrap();
        state.bump_mem(7);
        let second = state.value_key(&expr()).unwrap();
        state.bump_scalar(3);
        let third = state.value_key(&expr()).unwrap();
        assert_ne!(first, second);
        assert_ne!(second, third);
        assert_ne!(ValueKey::MemLoad(7, 1, Box::new(ValueKey::Int(0))),
                   ValueKey::BufLoad(7, 1, Box::new(ValueKey::Int(0))));
    }
}
