#![forbid(unsafe_code)]
//! S23 / design §C13: `cfg_branch_load_hoist` stmt-witness
//! gating of branch-chain load hoisting
//! (`hoist_cfg_branch_chain_loads`, src/ssa_opt.rs GVN-walker
//! CfgGraph arm). Witness = whole CfgGraph, one hoist per
//! admission. The checker re-derives the extractable load
//! (helper mirrored arm-for-arm incl. the mutated-base scan),
//! the root-skip rule and the chain walk, builds the expected
//! after itself (append Assign at root stmt end + exact
//! subexpr replacement in root/chain conds) and compares
//! structurally. Trap exposure is the core obligation:
//! `Index` (VM unchecked load) and `StrByteAt` (-1 sentinel)
//! are total; `SliceGet` (VM panic 102) needs a BCE in-bounds
//! proof from dominating guard edges re-derived in the
//! witness. Window write-scan (F4-lite rules) over base+index
//! reads incl. root/chain conds; destination freshness for
//! the site's shared `__cfg_ch` slot. The site batches all
//! hoists per graph; wiring admits per application -- denied
//! chains stay untouched, admitted neighbours unaffected
//! (batch pinned by site test). Plain sources never leave a
//! CfgGraph in the final body (probe, cf. S21/S22), so site
//! tests drive the public owner `run_ssa_mem_licm_dce` on
//! hand-built SIR + oracle execution.

use golda::ast::{
    BinOp, Interval, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::span::Span;
use golda::stdlib::StdFn;
use golda::trust::{
    admit_cfg_branch_load_hoist, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict,
};

fn iv_full() -> Interval {
    Interval::full_i64()
}
fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: iv_full(), rhs_iv: iv_full() }
}
fn eq(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Eq, a, b)
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn blk(id: usize, stmts: Vec<SirStmt>, term: SirCfgTerm) -> SirCfgBlock {
    SirCfgBlock { id, stmts, term }
}
fn branch(cond: SirExpr, then_bb: usize, else_bb: usize) -> SirCfgTerm {
    SirCfgTerm::Branch { cond, then_bb, else_bb }
}
fn ret(e: SirExpr) -> SirCfgTerm {
    SirCfgTerm::Return(Some(e))
}
fn jump(t: usize) -> SirCfgTerm {
    SirCfgTerm::Jump(t)
}
fn cfg(entry: usize, blocks: Vec<SirCfgBlock>) -> SirStmt {
    SirStmt::CfgGraph { entry, blocks }
}
fn str_byte_at(base: usize, idx: SirExpr) -> SirExpr {
    SirExpr::StdCall { func: StdFn::StrByteAt, args: vec![var(base), idx] }
}
fn slice_get(base: usize, idx: SirExpr) -> SirExpr {
    SirExpr::StdCall {
        func: StdFn::SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: false },
        args: vec![var(base), idx],
    }
}
fn slice_len(base: usize) -> SirExpr {
    SirExpr::StdCall { func: StdFn::SliceLen, args: vec![var(base)] }
}
fn index_load(base: usize, idx: SirExpr) -> SirExpr {
    SirExpr::Index { base_slot: base, idx: Box::new(idx), elem_size: 8 }
}

fn func() -> SirFunc {
    SirFunc {
        name: "f".to_string(),
        params: Vec::new(),
        ret_ty: Type::Int(iv_full()),
        is_pure: false,
        is_async: false,
        locals: Vec::new(),
        body: Vec::new(),
        span: Span::default(),
    }
}
fn verdict(w: &StmtWitness) -> WitnessVerdict {
    check_stmt_witness(w, &func())
}
fn wit(before: SirStmt, after: SirStmt) -> StmtWitness {
    StmtWitness {
        rule: "cfg_branch_load_hoist".to_string(),
        before: vec![before],
        after: vec![after],
        callee: None,
    }
}

/// Flagship before-graph: root b0 tests `load == 97`; the
/// chain walk tries else first, so b2 (holds the 99 test) is
/// the chain continuation while b1 (98 test on the then-arm)
/// stays unsubstituted. Exits b3/b4 shared.
fn flagship_blocks(load: &SirExpr) -> Vec<SirCfgBlock> {
    vec![
        blk(0, vec![], branch(eq(load.clone(), int(97)), 1, 2)),
        blk(1, vec![], branch(eq(load.clone(), int(98)), 3, 4)),
        blk(2, vec![], branch(eq(load.clone(), int(99)), 3, 4)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(0))),
    ]
}

/// Hand-built site after for the flagship graph with `dest`.
fn flagship_after(load: &SirExpr, dest: usize) -> Vec<SirCfgBlock> {
    vec![
        blk(0, vec![assign(dest, load.clone())], branch(eq(var(dest), int(97)), 1, 2)),
        blk(1, vec![], branch(eq(load.clone(), int(98)), 3, 4)),
        blk(2, vec![], branch(eq(var(dest), int(99)), 3, 4)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(0))),
    ]
}

// ---------- checker: accepts ----------

#[test]
fn accept_strbyte_chain_else_first() {
    let load = str_byte_at(0, var(1));
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, flagship_after(&load, 9)));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_index_chain() {
    // DFA shape: then-arms exit, else-arms continue the
    // chain (the walk tries else first), so both chain
    // blocks are substituted.
    let load = index_load(5, var(6));
    let before = vec![
        blk(0, vec![], branch(eq(load.clone(), int(97)), 3, 1)),
        blk(1, vec![], branch(eq(load.clone(), int(98)), 4, 2)),
        blk(2, vec![], branch(eq(load.clone(), int(99)), 5, 6)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(2))),
        blk(5, vec![], ret(int(3))),
        blk(6, vec![], ret(int(0))),
    ];
    let after = vec![
        blk(0, vec![assign(9, load.clone())], branch(eq(var(9), int(97)), 3, 1)),
        blk(1, vec![], branch(eq(var(9), int(98)), 4, 2)),
        blk(2, vec![], branch(eq(var(9), int(99)), 5, 6)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(2))),
        blk(5, vec![], ret(int(3))),
        blk(6, vec![], ret(int(0))),
    ];
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Guarded SliceGet graph (shared by several tests):
/// b0 lo-guard `i >= 0`, b1 hi-guard `i < len`, b2 root,
/// b3 chain block. `between` optionally inserts a block with
/// `between_stmts` on the b1 -> b2 path.
fn guarded_slicegget_graph(between_stmts: Vec<SirStmt>) -> (Vec<SirCfgBlock>, Vec<SirCfgBlock>) {
    let load = slice_get(0, var(1));
    let mk = |hoisted: bool| -> Vec<SirCfgBlock> {
        let use_load = |k: i64| if hoisted { eq(var(9), int(k)) } else { eq(load.clone(), int(k)) };
        let mut v = vec![
            blk(0, vec![], branch(bin(BinOp::Ge, var(1), int(0)), 1, 6)),
            blk(1, vec![], branch(bin(BinOp::Lt, var(1), slice_len(0)), 2, 6)),
        ];
        if between_stmts.is_empty() {
            v.push(blk(2, vec![], branch(use_load(97), 4, 3)));
            v.push(blk(3, vec![], branch(use_load(98), 4, 6)));
        } else {
            v.push(blk(2, between_stmts.clone(), jump(3)));
            v.push(blk(3, vec![], branch(use_load(97), 4, 5)));
            v.push(blk(5, vec![], branch(use_load(98), 4, 6)));
            v.push(blk(4, vec![], ret(int(1))));
            v.push(blk(6, vec![], ret(int(0))));
            return v;
        }
        v.push(blk(4, vec![], ret(int(1))));
        v.push(blk(6, vec![], ret(int(0))));
        v
    };
    let _ = &load;
    (mk(false), mk(true))
}

#[test]
fn accept_slicegget_guarded() {
    let (before, after) = guarded_slicegget_graph(vec![]);
    // Fix up root stmts in the after graph (builder left them
    // to the caller): root is block id 2.
    let mut after = after;
    after[2].stmts.push(assign(9, slice_get(0, var(1))));
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_slicegget_literal_index_interval_lower_bound() {
    let load = slice_get(0, int(0));
    let before = vec![
        blk(0, vec![], branch(bin(BinOp::Lt, int(0), slice_len(0)), 1, 4)),
        blk(1, vec![], branch(eq(load.clone(), int(97)), 2, 3)),
        blk(3, vec![], branch(eq(load.clone(), int(98)), 2, 4)),
        blk(2, vec![], ret(int(1))),
        blk(4, vec![], ret(int(0))),
    ];
    let after = vec![
        blk(0, vec![], branch(bin(BinOp::Lt, int(0), slice_len(0)), 1, 4)),
        blk(1, vec![assign(9, load.clone())], branch(eq(var(9), int(97)), 2, 3)),
        blk(3, vec![], branch(eq(var(9), int(98)), 2, 4)),
        blk(2, vec![], ret(int(1))),
        blk(4, vec![], ret(int(0))),
    ];
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

// ---------- checker: denies ----------

#[test]
fn deny_slicegget_unproven() {
    let load = slice_get(0, var(1));
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, flagship_after(&load, 9)));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
}

#[test]
fn deny_slicegget_partial_guard() {
    // Only the lower-bound guard exists; `idx < len` unproven.
    let load = slice_get(0, var(1));
    let before = vec![
        blk(0, vec![], branch(bin(BinOp::Ge, var(1), int(0)), 1, 5)),
        blk(1, vec![], branch(eq(load.clone(), int(97)), 4, 3)),
        blk(3, vec![], branch(eq(load.clone(), int(98)), 4, 5)),
        blk(4, vec![], ret(int(1))),
        blk(5, vec![], ret(int(0))),
    ];
    let after = vec![
        blk(0, vec![], branch(bin(BinOp::Ge, var(1), int(0)), 1, 5)),
        blk(1, vec![assign(9, load.clone())], branch(eq(var(9), int(97)), 4, 3)),
        blk(3, vec![], branch(eq(var(9), int(98)), 4, 5)),
        blk(4, vec![], ret(int(1))),
        blk(5, vec![], ret(int(0))),
    ];
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
}

#[test]
fn deny_slicegget_store_between_guards() {
    // Full guards, but an ArrayRepeat store into the base
    // sits between the hi-guard and the root: the guard
    // facts are invalidated by the expr-store scan (the
    // F4-lite write scan cannot see the store).
    let store = vec![SirStmt::Expr(SirExpr::ArrayRepeat {
        slot: 0,
        val: Box::new(int(7)),
        len: 3,
    })];
    let (before, mut after) = guarded_slicegget_graph(store);
    after[3].stmts.push(assign(9, slice_get(0, var(1))));
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
}

#[test]
fn deny_base_written_in_chain_block() {
    let load = str_byte_at(0, var(1));
    let mut before = flagship_blocks(&load);
    before[2].stmts = vec![SirStmt::IndexAssign { base_slot: 0, idx: var(1), val: int(0) }];
    let mut after = flagship_after(&load, 9);
    // The forged after still substitutes the (non-empty)
    // chain block; the mutated-base scan kills the extract.
    after[2].stmts = before[2].stmts.clone();
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_mutated_base_elsewhere() {
    let load = str_byte_at(0, var(1));
    let mut before = flagship_blocks(&load);
    before[4].stmts = vec![SirStmt::IndexAssign { base_slot: 0, idx: var(1), val: int(0) }];
    let mut after = flagship_after(&load, 9);
    after[4].stmts = before[4].stmts.clone();
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_call_in_root_cond() {
    // `g(text) == byte_at(text, pos)`: the call may write the
    // base slot before the load operand evaluates in the
    // before-graph; the hoist would freeze the pre-call value.
    let load = str_byte_at(0, var(1));
    let call = SirExpr::Call { func_name: "g".to_string(), args: vec![var(0)] };
    let before = vec![
        blk(0, vec![], branch(bin(BinOp::Eq, call.clone(), load.clone()), 1, 2)),
        blk(2, vec![], branch(eq(load.clone(), int(99)), 3, 4)),
        blk(1, vec![], ret(int(1))),
        blk(3, vec![], ret(int(3))),
        blk(4, vec![], ret(int(0))),
    ];
    let after = vec![
        blk(0, vec![assign(9, load.clone())], branch(bin(BinOp::Eq, call, var(9)), 1, 2)),
        blk(2, vec![], branch(eq(var(9), int(99)), 3, 4)),
        blk(1, vec![], ret(int(1))),
        blk(3, vec![], ret(int(3))),
        blk(4, vec![], ret(int(0))),
    ];
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_nondroppable_index() {
    let load = str_byte_at(0, bin(BinOp::Div, var(1), var(2)));
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, flagship_after(&load, 9)));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
}

#[test]
fn deny_forged_wrong_insert_block() {
    let load = str_byte_at(0, var(1));
    let mut after = flagship_after(&load, 9);
    // Move the Assign from the root to exit block b3.
    after[0].stmts = vec![];
    after[3].stmts = vec![assign(9, load.clone())];
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_no_substitution() {
    let load = str_byte_at(0, var(1));
    let mut after = flagship_after(&load, 9);
    after[0].term = flagship_blocks(&load)[0].term.clone();
    after[2].term = flagship_blocks(&load)[2].term.clone();
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_extra_changed_block() {
    let load = str_byte_at(0, var(1));
    let mut after = flagship_after(&load, 9);
    after[4].term = ret(int(1));
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_substitutes_nonchain_block() {
    // b1 is NOT in the site chain (else-first walk took b2);
    // substituting it too must deny.
    let load = str_byte_at(0, var(1));
    let mut after = flagship_after(&load, 9);
    after[1].term = branch(eq(var(9), int(98)), 3, 4);
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_root_skip_witness() {
    // Hoist claimed at the chain block b2 instead of the
    // true root b0: the site's root-skip rule forbids it.
    let load = str_byte_at(0, var(1));
    let mut after = flagship_blocks(&load);
    after[2].stmts = vec![assign(9, load.clone())];
    after[2].term = branch(eq(var(9), int(99)), 3, 4);
    let w = wit(cfg(0, flagship_blocks(&load)), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_freshness_shared_slot() {
    // Exit block b4 already reads Var(9) (an earlier hoist's
    // shared slot); overwriting slot 9 at the root would
    // change that read's value on the root's paths.
    let load = str_byte_at(0, var(1));
    let mut before = flagship_blocks(&load);
    before[4].term = ret(var(9));
    let mut after = flagship_after(&load, 9);
    after[4].term = ret(var(9));
    let w = wit(cfg(0, before), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn admit_counts_accept_and_deny() {
    let load = str_byte_at(0, var(1));
    let w_ok = wit(cfg(0, flagship_blocks(&load)), cfg(0, flagship_after(&load, 9)));
    let mut report = SuperoptReport::default();
    assert!(admit_cfg_branch_load_hoist(&w_ok, &mut report));
    assert_eq!(report.p7_admitted, 1);
    let sload = slice_get(0, var(1));
    let w_bad = wit(cfg(0, flagship_blocks(&sload)), cfg(0, flagship_after(&sload, 9)));
    assert!(!admit_cfg_branch_load_hoist(&w_bad, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_dropped_trap, 1);
}

// ---------- site level (hand-built SIR through the owner) ----------

fn int_locals(n: usize) -> Vec<golda::ast::LocalSlot> {
    (0..n)
        .map(|i| golda::ast::LocalSlot { name: format!("s{i}"), ty: Type::int(), qword_count: 1 })
        .collect()
}

fn graph_of(f: &SirFunc) -> (usize, Vec<SirCfgBlock>) {
    f.body
        .iter()
        .find_map(|s| match s {
            SirStmt::CfgGraph { entry, blocks } => Some((*entry, blocks.clone())),
            _ => None,
        })
        .expect("CfgGraph present")
}

fn block_by_id(blocks: &[SirCfgBlock], id: usize) -> &SirCfgBlock {
    blocks.iter().find(|b| b.id == id).expect("block id present")
}

fn cond_of(blocks: &[SirCfgBlock], id: usize) -> SirExpr {
    match &block_by_id(blocks, id).term {
        SirCfgTerm::Branch { cond, .. } => cond.clone(),
        t => panic!("expected Branch at {id}: {t:?}"),
    }
}

fn hoist_assign_at(blocks: &[SirCfgBlock], id: usize) -> Option<(usize, SirExpr)> {
    block_by_id(blocks, id).stmts.iter().find_map(|s| match s {
        SirStmt::Assign { slot, val } => Some((*slot, val.clone())),
        _ => None,
    })
}

fn eval_out(f: SirFunc, strings: Vec<String>, args: Vec<SirExpr>) -> golda::trust::InterpOutput {
    let main_fn = SirFunc {
        name: "main".to_string(),
        params: Vec::new(),
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: Vec::new(),
        body: vec![SirStmt::Return(Some(SirExpr::Call {
            func_name: "f".to_string(),
            args,
        }))],
        span: Span::default(),
    };
    let prog = golda::ast::CompiledProgram {
        funcs: vec![f, main_fn],
        strings,
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    };
    golda::trust::eval_sir_program(&prog, 100_000)
}

fn eval_with(f: SirFunc, strings: Vec<String>, args: Vec<SirExpr>) -> i64 {
    eval_out(f, strings, args).return_code
}

/// StrByteAt DFA chain: root tests 'a', else-chain tests
/// 'b' then 'c'. The hoist must fire and execution must match
/// the original on every position (incl. OOB pos -> 0).
#[test]
fn site_strbyte_chain_hoists_and_executes() {
    let load = str_byte_at(0, var(1));
    // NOTE: block ids are dense and equal vec positions --
    // the oracle dispatches CfgGraph targets positionally.
    let blocks = vec![
        blk(0, vec![], branch(eq(load.clone(), int(97)), 3, 1)),
        blk(1, vec![], branch(eq(load.clone(), int(98)), 4, 2)),
        blk(2, vec![], branch(eq(load.clone(), int(99)), 5, 6)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(2))),
        blk(5, vec![], ret(int(3))),
        blk(6, vec![], ret(int(0))),
    ];
    let mut locals = int_locals(4);
    locals[0] = golda::ast::LocalSlot { name: "text".to_string(), ty: Type::Str, qword_count: 1 };
    let mut f = SirFunc {
        name: "f".to_string(),
        params: vec![("text".to_string(), Type::Str, 0), ("pos".to_string(), Type::int(), 1)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals,
        body: vec![SirStmt::Let { slot: 3, init: int(0) }, cfg(0, blocks)],
        span: Span::default(),
    };
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_e, blocks) = graph_of(&f);
    let (dest, val) = hoist_assign_at(&blocks, 0).expect("hoist Assign at root");
    assert_eq!(val, load, "hoisted value must be the extracted load");
    assert_eq!(cond_of(&blocks, 0), eq(var(dest), int(97)));
    assert_eq!(cond_of(&blocks, 1), eq(var(dest), int(98)));
    assert_eq!(cond_of(&blocks, 2), eq(var(dest), int(99)));
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    let strings = vec!["abc".to_string()];
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(0)]), 1);
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(1)]), 2);
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(2)]), 3);
    assert_eq!(eval_with(f, strings, vec![int(0), int(9)]), 0);
}

/// Index DFA chain over a literal array (total form).
#[test]
fn site_index_chain_hoists_and_executes() {
    let load = index_load(2, var(0));
    // Let-init ArrayLit is how the oracle materializes the
    // base array into its slot (Expr(ArrayLit) is a no-op).
    let array_lit = SirStmt::Let {
        slot: 2,
        init: SirExpr::ArrayLit { slot: 2, elems: vec![int(97), int(98), int(99)] },
    };
    let blocks = vec![
        blk(0, vec![array_lit], branch(eq(load.clone(), int(97)), 3, 1)),
        blk(1, vec![], branch(eq(load.clone(), int(98)), 4, 2)),
        blk(2, vec![], branch(eq(load.clone(), int(99)), 5, 6)),
        blk(3, vec![], ret(int(1))),
        blk(4, vec![], ret(int(2))),
        blk(5, vec![], ret(int(3))),
        blk(6, vec![], ret(int(0))),
    ];
    let mut f = SirFunc {
        name: "f".to_string(),
        params: vec![("i".to_string(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: int_locals(5),
        body: vec![SirStmt::Let { slot: 3, init: int(0) }, cfg(0, blocks)],
        span: Span::default(),
    };
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_e, blocks) = graph_of(&f);
    let (dest, val) = hoist_assign_at(&blocks, 0).expect("hoist Assign at root");
    assert_eq!(val, load);
    assert_eq!(cond_of(&blocks, 1), eq(var(dest), int(98)));
    assert_eq!(cond_of(&blocks, 2), eq(var(dest), int(99)));
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    assert_eq!(eval_with(f.clone(), vec![], vec![int(0)]), 1);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(1)]), 2);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(2)]), 3);
    // Pin shift (evaluator slice 1, bounds table), measured: idx 9 is
    // OOB for the len-5 array. The pre-slice trust oracle fabricated 0
    // for OOB Index, taking the miss branch to a 0 return; Index OOB is
    // now EvalError::Bounds (as in reference/memory), so the run errors
    // (return_code -1, error Bounds) before any branch result.
    let out = eval_out(f, vec![], vec![int(9)]);
    assert_eq!(out.return_code, -1);
    assert_eq!(out.error, Some(golda::reference_eval::EvalError::Bounds));
}

/// SliceGet graph shapes shared by the guarded (accept) and
/// unguarded (deny) site tests. `hi_guard` inserts the
/// `i < len` guard block between the lo-guard and the root.
fn slicegget_site_graph(hi_guard: bool) -> SirFunc {
    let load = slice_get(2, var(0));
    // Oracle slice materialization: SliceFromArray(ArrayLit)
    // allocates a slice-heap handle into the base slot
    // (SliceGet(Var(Array)) would read the first element).
    let array_lit = SirStmt::Let {
        slot: 2,
        init: SirExpr::StdCall {
            func: StdFn::SliceFromArray,
            args: vec![SirExpr::ArrayLit {
                slot: 2,
                elems: vec![int(97), int(98), int(99)],
            }],
        },
    };
    // Dense ids == vec positions (oracle positional dispatch).
    let blocks = if hi_guard {
        vec![
            blk(0, vec![array_lit], jump(1)),
            blk(1, vec![], branch(bin(BinOp::Ge, var(0), int(0)), 2, 6)),
            blk(2, vec![], branch(bin(BinOp::Lt, var(0), slice_len(2)), 3, 6)),
            blk(3, vec![], branch(eq(load.clone(), int(97)), 4, 5)),
            blk(4, vec![], ret(int(11))),
            blk(5, vec![], branch(eq(load.clone(), int(98)), 7, 6)),
            blk(6, vec![], ret(int(0))),
            blk(7, vec![], ret(int(12))),
        ]
    } else {
        vec![
            blk(0, vec![array_lit], jump(1)),
            blk(1, vec![], branch(bin(BinOp::Ge, var(0), int(0)), 2, 5)),
            blk(2, vec![], branch(eq(load.clone(), int(97)), 3, 4)),
            blk(3, vec![], ret(int(11))),
            blk(4, vec![], branch(eq(load.clone(), int(98)), 6, 5)),
            blk(5, vec![], ret(int(0))),
            blk(6, vec![], ret(int(12))),
        ]
    };
    SirFunc {
        name: "f".to_string(),
        params: vec![("i".to_string(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: int_locals(4),
        body: vec![SirStmt::Let { slot: 1, init: int(0) }, cfg(0, blocks)],
        span: Span::default(),
    }
}

/// Guarded SliceGet (BCE-proven) hoists at the site and
/// executes correctly on both matched branches and on the
/// guard-skipping paths (outputs pinned to the original).
#[test]
fn site_slicegget_guarded_hoists_and_executes() {
    let mut f = slicegget_site_graph(true);
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_e, blocks) = graph_of(&f);
    let (dest, val) = hoist_assign_at(&blocks, 3).expect("hoist Assign at root");
    assert_eq!(val, slice_get(2, var(0)));
    assert_eq!(cond_of(&blocks, 3), eq(var(dest), int(97)));
    assert_eq!(cond_of(&blocks, 5), eq(var(dest), int(98)));
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    assert_eq!(eval_with(f.clone(), vec![], vec![int(0)]), 11);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(1)]), 12);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(2)]), 0);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(-1)]), 0);
    assert_eq!(eval_with(f, vec![], vec![int(9)]), 0);
}

/// Unguarded SliceGet: the gate denies (no BCE proof), the
/// chain stays byte-identical, and execution preserves the
/// original semantics -- including the skipping path
/// (negative index branches away before any load use).
#[test]
fn site_slicegget_unproven_denied_original_preserved() {
    let mut f = slicegget_site_graph(false);
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_e, blocks) = graph_of(&f);
    assert!(
        block_by_id(&blocks, 2).stmts.is_empty(),
        "denied hoist must leave the root untouched: {:?}",
        block_by_id(&blocks, 2).stmts
    );
    assert_eq!(cond_of(&blocks, 2), eq(slice_get(2, var(0)), int(97)));
    assert_eq!(cond_of(&blocks, 4), eq(slice_get(2, var(0)), int(98)));
    assert!(
        report.p7_rejected_dropped_trap >= 1,
        "expected BCE deny counter: {report:?}"
    );
    assert_eq!(eval_with(f.clone(), vec![], vec![int(0)]), 11);
    assert_eq!(eval_with(f.clone(), vec![], vec![int(1)]), 12);
    assert_eq!(eval_with(f, vec![], vec![int(-1)]), 0);
}

/// Batch pin: one graph, two independent chains. The
/// StrByteAt chain (total form) hoists; the SliceGet chain
/// (no BCE proof) is denied and left untouched -- per-
/// application admission, no rollback of the admitted
/// neighbour (batch semantics change vs. the site pinned
/// here).
#[test]
fn site_batch_strbyte_accepts_slicegget_denies() {
    let sload = str_byte_at(0, var(1));
    let gload = slice_get(8, var(1));
    let array_lit = SirStmt::Let {
        slot: 8,
        init: SirExpr::StdCall {
            func: StdFn::SliceFromArray,
            args: vec![SirExpr::ArrayLit {
                slot: 8,
                elems: vec![int(97), int(98), int(99)],
            }],
        },
    };
    let blocks = vec![
        blk(0, vec![], branch(eq(var(2), int(0)), 1, 6)),
        blk(1, vec![], branch(eq(sload.clone(), int(97)), 3, 2)),
        blk(2, vec![], branch(eq(sload.clone(), int(98)), 4, 5)),
        blk(3, vec![], ret(int(11))),
        blk(4, vec![], ret(int(12))),
        blk(5, vec![], ret(int(0))),
        blk(6, vec![array_lit], branch(eq(gload.clone(), int(97)), 8, 7)),
        blk(7, vec![], branch(eq(gload.clone(), int(98)), 9, 10)),
        blk(8, vec![], ret(int(21))),
        blk(9, vec![], ret(int(22))),
        blk(10, vec![], ret(int(0))),
    ];
    let mut locals = int_locals(10);
    locals[0] = golda::ast::LocalSlot { name: "text".to_string(), ty: Type::Str, qword_count: 1 };
    let mut f = SirFunc {
        name: "f".to_string(),
        params: vec![
            ("text".to_string(), Type::Str, 0),
            ("pos".to_string(), Type::int(), 1),
            ("flag".to_string(), Type::int(), 2),
        ],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals,
        body: vec![SirStmt::Let { slot: 3, init: int(0) }, cfg(0, blocks)],
        span: Span::default(),
    };
    let strings = vec!["abc".to_string()];
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_e, blocks) = graph_of(&f);
    let (dest, val) = hoist_assign_at(&blocks, 1).expect("hoist Assign at StrByteAt root");
    assert_eq!(val, sload);
    assert_eq!(cond_of(&blocks, 2), eq(var(dest), int(98)));
    assert!(
        !block_by_id(&blocks, 6).stmts.iter().any(|s| matches!(s, SirStmt::Assign { val, .. } if *val == gload)),
        "denied SliceGet chain must stay untouched: {:?}",
        block_by_id(&blocks, 6).stmts
    );
    assert_eq!(cond_of(&blocks, 7), eq(gload.clone(), int(98)));
    assert!(report.p7_admitted >= 1, "expected admission for StrByteAt chain: {report:?}");
    assert!(
        report.p7_rejected_dropped_trap >= 1,
        "expected BCE deny for SliceGet chain: {report:?}"
    );
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(0), int(0)]), 11);
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(1), int(0)]), 12);
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(0), int(1)]), 21);
    assert_eq!(eval_with(f.clone(), strings.clone(), vec![int(0), int(1), int(1)]), 22);
    // Pin shift (evaluator slice 1, bounds table), measured: SliceGet
    // idx 5 is OOB. The pre-slice trust oracle fabricated 0, yielding a
    // 0 return; SliceGet OOB is now EvalError::Bounds in every
    // evaluator, so the run errors (return_code -1, error Bounds). The
    // in-bounds executions above (11/12/21/22) are unchanged.
    let out = eval_out(f, strings, vec![int(0), int(5), int(1)]);
    assert_eq!(out.return_code, -1);
    assert_eq!(out.error, Some(golda::reference_eval::EvalError::Bounds));
}
