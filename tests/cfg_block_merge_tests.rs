#![forbid(unsafe_code)]
//! S22 / design §C12: `cfg_block_merge` stmt-witness gating
//! of identical-block merging (`dedup_identical_cfg_blocks`,
//! src/ssa_opt.rs GVN-walker CfgGraph arm). Witness = whole
//! CfgGraph, one group merge per admission. The checker
//! re-derives the identical-block partition by literal
//! (stmts, term) equality (term ids compared literally --
//! distinct self-loops never group), mirrors the
//! representative choice (first member, except Jump(t)
//! terms prefer the member whose next block falls through
//! to t), builds the expected after-graph itself (entry +
//! edge remap, retain, dense reindex) and compares
//! structurally. The site batches all groups per pass (max
//! 4 passes); wiring admits per group application -- denied
//! groups stay unmerged, admitted neighbors unaffected
//! (batch pinned by site test). Plain sources never leave a
//! CfgGraph in the final body (probe, cf. S21: CfgGraph
//! bodies come from futamura supercompilation), so site
//! tests drive the public owner `run_ssa_mem_licm_dce` on
//! hand-built SIR + oracle execution.

use golda::ast::{
    BinOp, Interval, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::span::Span;
use golda::trust::{admit_cfg_block_merge, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict};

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
        rule: "cfg_block_merge".to_string(),
        before: vec![before],
        after: vec![after],
        callee: None,
    }
}

const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;

/// G1: b0 branches to duplicate exit blocks b1/b2 (identical
/// stmts+term). Canon = b1 (Return term: first member).
fn g1_blocks() -> Vec<SirCfgBlock> {
    vec![
        blk(0, vec![assign(5, bin(BinOp::Add, var(0), int(1)))], branch(var(0), 1, 2)),
        blk(1, vec![assign(5, int(1))], ret(var(5))),
        blk(2, vec![assign(5, int(1))], ret(var(5))),
    ]
}
fn g1_after_blocks() -> Vec<SirCfgBlock> {
    vec![
        blk(0, vec![assign(5, bin(BinOp::Add, var(0), int(1)))], branch(var(0), 1, 1)),
        blk(1, vec![assign(5, int(1))], ret(var(5))),
    ]
}

// ---------- accepts ----------

#[test]
fn accept_basic_duplicate_merge() {
    let w = wit(cfg(0, g1_blocks()), cfg(0, g1_after_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_entry_remapped_to_representative() {
    // Entry is the removed duplicate (id 2); site remaps entry
    // to the representative (id 1), dense index also 1 here.
    let w = wit(cfg(2, g1_blocks()), cfg(1, g1_after_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Fallthrough preference: Jump(t) group prefers the member
/// whose next block falls through to t. G2: b1 and b2 both
/// `S; Jump(2)`; b1's next block is b2 (id 2 == t) -> canon b1.
fn g2_blocks() -> Vec<SirCfgBlock> {
    vec![
        blk(0, Vec::new(), jump(2)),
        blk(1, vec![assign(5, int(7))], jump(2)),
        blk(2, vec![assign(5, int(7))], jump(2)),
        blk(3, Vec::new(), ret(var(5))),
    ]
}

#[test]
fn accept_fallthrough_representative() {
    // Remap {2->1}; edges: b0 Jump(2)->1, b1 Jump(2)->1;
    // retain [b0,b1,b3]; dense: b3 id 3->2.
    let after = vec![
        blk(0, Vec::new(), jump(1)),
        blk(1, vec![assign(5, int(7))], jump(1)),
        blk(2, Vec::new(), ret(var(5))),
    ];
    let w = wit(cfg(0, g2_blocks()), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_three_duplicates() {
    let mut blocks = g1_blocks();
    blocks.push(blk(3, vec![assign(5, int(1))], ret(var(5))));
    blocks[0].term = branch(var(0), 1, 3);
    let mut after = g1_after_blocks();
    after[0].term = branch(var(0), 1, 1);
    let w = wit(cfg(0, blocks), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

// ---------- denies ----------

/// Distinct self-loops: terms Jump(1) vs Jump(2) differ
/// literally, so no group exists -- any merged after denies,
/// and the identity after denies (no group to admit).
#[test]
fn deny_distinct_self_loops() {
    let blocks = vec![
        blk(0, Vec::new(), branch(var(0), 1, 2)),
        blk(1, vec![assign(5, int(1))], jump(1)),
        blk(2, vec![assign(5, int(1))], jump(2)),
    ];
    let w = wit(cfg(0, blocks.clone()), cfg(0, blocks.clone()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    let merged = vec![
        blk(0, Vec::new(), branch(var(0), 1, 1)),
        blk(1, vec![assign(5, int(1))], jump(1)),
    ];
    let w = wit(cfg(0, blocks), cfg(0, merged));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_equal_stmts_different_term_targets() {
    let blocks = vec![
        blk(0, Vec::new(), branch(var(0), 1, 2)),
        blk(1, vec![assign(5, int(1))], jump(3)),
        blk(2, vec![assign(5, int(1))], jump(4)),
        blk(3, Vec::new(), ret(int(1))),
        blk(4, Vec::new(), ret(int(2))),
    ];
    let merged = vec![
        blk(0, Vec::new(), branch(var(0), 1, 1)),
        blk(1, vec![assign(5, int(1))], jump(3)),
        blk(2, Vec::new(), ret(int(1))),
        blk(3, Vec::new(), ret(int(2))),
    ];
    let w = wit(cfg(0, blocks), cfg(0, merged));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_forged_partial_edge_rewrite() {
    // b2 removed but else edge still points at stale id 2.
    let mut after = g1_after_blocks();
    after[0].term = branch(var(0), 1, 2);
    let w = wit(cfg(0, g1_blocks()), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_forged_wrong_representative() {
    // G2 forged with canon = b2 (remap {1->2}): b0 Jump->2,
    // retain [b0,b2,b3], dense b2->1 with Jump(2)->dense 1.
    let forged = vec![
        blk(0, Vec::new(), jump(2)),
        blk(1, vec![assign(5, int(7))], jump(1)),
        blk(2, Vec::new(), ret(var(5))),
    ];
    let w = wit(cfg(0, g2_blocks()), cfg(0, forged));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_forged_entry_and_extra_block() {
    // Entry not remapped as the site does it.
    let w = wit(cfg(2, g1_blocks()), cfg(0, g1_after_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // Entry points at the removed block id 2 (stale).
    let w = wit(cfg(2, g1_blocks()), cfg(2, g1_after_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Extra block changed in after.
    let mut after = g1_after_blocks();
    after[1].stmts[0] = assign(5, int(99));
    let w = wit(cfg(0, g1_blocks()), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_two_groups_in_one_witness() {
    // Two duplicate pairs; after merges BOTH. Checker admits
    // exactly one group application per witness.
    let blocks = vec![
        blk(0, Vec::new(), branch(var(0), 1, 3)),
        blk(1, vec![assign(5, int(1))], ret(var(5))),
        blk(2, vec![assign(5, int(1))], ret(var(5))),
        blk(3, vec![assign(5, int(2))], ret(var(5))),
        blk(4, vec![assign(5, int(2))], ret(var(5))),
    ];
    let after = vec![
        blk(0, Vec::new(), branch(var(0), 1, 1)),
        blk(1, vec![assign(5, int(1))], ret(var(5))),
        blk(2, vec![assign(5, int(2))], ret(var(5))),
    ];
    let w = wit(cfg(0, blocks), cfg(0, after));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_noop_and_shape_forgeries() {
    let w = wit(cfg(0, g1_blocks()), cfg(0, g1_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    let w = wit(assign(5, int(0)), cfg(0, g1_after_blocks()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    let w = StmtWitness {
        rule: "cfg_block_merge".to_string(),
        before: vec![cfg(0, g1_blocks())],
        after: Vec::new(),
        callee: None,
    };
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Admission accounting: accept increments `p7_admitted`;
/// deny records PatternMismatch and returns false.
#[test]
fn admit_counts_accept_and_deny() {
    let ok = wit(cfg(0, g1_blocks()), cfg(0, g1_after_blocks()));
    let mut bad_after = g1_after_blocks();
    bad_after[0].term = branch(var(0), 1, 2);
    let bad = wit(cfg(0, g1_blocks()), cfg(0, bad_after));
    let mut report = SuperoptReport::default();
    assert!(admit_cfg_block_merge(&ok, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert!(!admit_cfg_block_merge(&bad, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_pattern_mismatch, 1);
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

fn dup_exit_graph(entry: usize, extra_pair: bool) -> SirFunc {
    // slot0=x(param), slot1=tmp, slot2=y, slot3=r.
    // b0 branches: then -> duplicate pair A (b1,b2, return 1),
    // else -> block B (b3, return 2); extra_pair adds b4, a
    // duplicate of B, for the two-pair batch test.
    let mut blocks = vec![
        blk(
            0,
            vec![
                assign(2, bin(BinOp::Mul, var(0), int(2))),
                assign(1, bin(BinOp::Gt, var(2), int(5))),
            ],
            branch(var(1), 1, 3),
        ),
        blk(1, vec![assign(3, int(1))], ret(var(3))),
        blk(2, vec![assign(3, int(1))], ret(var(3))),
        blk(3, vec![assign(3, int(2))], ret(var(3))),
    ];
    if extra_pair {
        blocks.push(blk(4, vec![assign(3, int(2))], ret(var(3))));
    }
    SirFunc {
        name: "f".to_string(),
        params: vec![("x".to_string(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: int_locals(4),
        body: vec![SirStmt::Let { slot: 1, init: int(0) }, cfg(entry, blocks)],
        span: Span::default(),
    }
}

fn eval_f(f: SirFunc) -> i64 {
    let main_fn = SirFunc {
        name: "main".to_string(),
        params: Vec::new(),
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: Vec::new(),
        body: vec![SirStmt::Return(Some(bin(
            BinOp::Add,
            bin(BinOp::Mul, SirExpr::Call { func_name: "f".to_string(), args: vec![int(5)] }, int(10)),
            SirExpr::Call { func_name: "f".to_string(), args: vec![int(2)] },
        )))],
        span: Span::default(),
    };
    let prog = golda::ast::CompiledProgram {
        funcs: vec![f, main_fn],
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    };
    golda::trust::eval_sir_program(&prog, 100_000).return_code
}

/// Site level: duplicate exit blocks merge through the gate
/// (block count drops) and the folded func executes correctly
/// on both branch directions via the oracle (12).
#[test]
fn site_duplicates_merge_and_execute() {
    let mut f = dup_exit_graph(0, false);
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_entry, blocks) = graph_of(&f);
    assert_eq!(blocks.len(), 3, "duplicate exit blocks must merge: {blocks:?}");
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    assert!(report.ssa_gvn_eliminations >= 1, "expected elim counter: {report:?}");
    assert_eq!(eval_f(f), 12);
}

/// Site level: entry points at the duplicate that gets merged
/// away -- entry is remapped to the representative and
/// execution stays correct (entry starts inside the duplicate
/// exit block, so f always returns 1: 1*10+1 = 11).
#[test]
fn site_entry_duplicate_merges_and_executes() {
    let mut f = dup_exit_graph(2, false);
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (entry, blocks) = graph_of(&f);
    assert_eq!(blocks.len(), 3, "duplicate blocks must merge: {blocks:?}");
    assert!(entry < blocks.len(), "entry remapped to a surviving block: entry={entry}");
    assert_eq!(eval_f(f), 11);
}

/// Batch pin: two independent duplicate pairs in one graph
/// both merge (per-group admissions; batch semantics
/// preserved).
#[test]
fn site_batch_two_pairs_both_merge() {
    let mut f = dup_exit_graph(0, true);
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_entry, blocks) = graph_of(&f);
    assert_eq!(blocks.len(), 3, "both duplicate pairs must merge: {blocks:?}");
    assert!(report.p7_admitted >= 2, "expected >=2 gate admissions: {report:?}");
    assert_eq!(eval_f(f), 12);
}

/// Site level deny pin: distinct self-loop blocks (equal
/// stmts, Jump(self) with different ids) are NOT merged --
/// block count unchanged. (Not executed: self-loops diverge.)
#[test]
fn site_distinct_selfloops_not_merged() {
    let mut f = dup_exit_graph(0, false);
    f.body = vec![
        SirStmt::Let { slot: 1, init: int(0) },
        cfg(
            0,
            vec![
                blk(0, vec![assign(2, bin(BinOp::Mul, var(0), int(2)))], branch(var(0), 1, 2)),
                blk(1, vec![assign(3, int(1))], jump(1)),
                blk(2, vec![assign(3, int(1))], jump(2)),
            ],
        ),
    ];
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let (_entry, blocks) = graph_of(&f);
    assert_eq!(blocks.len(), 3, "distinct self-loops must not merge: {blocks:?}");
    assert!(matches!(blocks[1].term, SirCfgTerm::Jump(1)), "b1 self-loop intact: {:?}", blocks[1]);
    assert!(matches!(blocks[2].term, SirCfgTerm::Jump(2)), "b2 self-loop intact: {:?}", blocks[2]);
}
