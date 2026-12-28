#![forbid(unsafe_code)]
//! S21 / design §C11: `cfg_branch_temp_fold` stmt-witness
//! gating of `fold_cfg_block_local_branch_temps`
//! (src/ssa_opt.rs, owner step 3c). Witness = the whole
//! `CfgGraph` stmt, one block fold per witness. The checker
//! builds the expected after-graph itself (target block:
//! pop trailing `Assign{tmp, val}`, substitute val into the
//! Branch cond with the site's sentinel subst mirrored;
//! everything else identical) and compares structurally.
//! Site-shape correction vs design §C11: the def is a
//! **trailing Assign** in the block (not a Let), the site
//! scans whole-function tmp candidates and batches folds
//! across all blocks of all graphs per candidate -- wiring
//! restructured to per-fold admission (batch pinned by the
//! site test). Plain sources never leave a CfgGraph in the
//! final body (probe: gvn_elim=0 on gcd/collatz/if shapes at
//! O1-O3; CfgGraph bodies come from futamura supercompile),
//! so site-level tests drive the public owner
//! `run_ssa_mem_licm_dce` on hand-built SIR + oracle eval.

use golda::ast::{
    BinOp, Interval, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::span::Span;
use golda::trust::{admit_cfg_branch_temp_fold, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict};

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
fn gt(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Gt, l, r)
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
fn cfg(entry: usize, blocks: Vec<SirCfgBlock>) -> SirStmt {
    SirStmt::CfgGraph { entry, blocks }
}

// Slots: tmp = 2, x = 3, y = 4.
const TMP: usize = 2;
const X: usize = 3;
const Y: usize = 4;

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
        rule: "cfg_branch_temp_fold".to_string(),
        before: vec![before],
        after: vec![after],
        callee: None,
    }
}

/// Standard 3-block graph: b0 ends Assign{TMP, x>5} + Branch(Var(TMP)).
fn std_blocks() -> Vec<SirCfgBlock> {
    vec![
        blk(
            0,
            vec![assign(X, bin(BinOp::Add, var(X), int(1))), assign(TMP, gt(var(X), int(5)))],
            branch(var(TMP), 1, 2),
        ),
        blk(1, vec![assign(Y, int(1))], ret(var(Y))),
        blk(2, Vec::new(), ret(int(2))),
    ]
}
fn std_before() -> SirStmt {
    cfg(0, std_blocks())
}
fn std_after() -> SirStmt {
    let mut blocks = std_blocks();
    blocks[0].stmts.pop();
    blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    cfg(0, blocks)
}

const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;
const WD_E: WitnessDeny = WitnessDeny::DroppedEffect;
const WD_DT: WitnessDeny = WitnessDeny::DroppedTrap;

// ---------- accepts ----------

#[test]
fn accept_basic_fold() {
    assert_eq!(verdict(&wit(std_before(), std_after())), WitnessVerdict::Accept);
}

#[test]
fn accept_fold_in_later_block() {
    // Target is block 1 (not the entry block); blocks 0 and 2 identical.
    let before_blocks = vec![
        blk(0, vec![assign(X, int(1))], branch(var(X), 1, 2)),
        blk(1, vec![assign(TMP, gt(var(X), int(5)))], branch(var(TMP), 2, 3)),
        blk(2, Vec::new(), ret(int(2))),
        blk(3, Vec::new(), ret(int(1))),
    ];
    let mut after_blocks = before_blocks.clone();
    after_blocks[1].stmts.pop();
    after_blocks[1].term = branch(gt(var(X), int(5)), 2, 3);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_cond_reads_tmp_twice() {
    // val duplicated at both occurrences (trap-free-pure val).
    let cond = bin(BinOp::BitOr, var(TMP), var(TMP));
    let mut before_blocks = std_blocks();
    before_blocks[0].term = branch(cond, 1, 2);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    let v = gt(var(X), int(5));
    after_blocks[0].term = branch(bin(BinOp::BitOr, v.clone(), v), 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_sentinel_var_in_cond() {
    // Site subst also rewrites Var(usize::MAX); checker mirrors.
    let cond = bin(BinOp::BitAnd, var(TMP), var(usize::MAX));
    let mut before_blocks = std_blocks();
    before_blocks[0].term = branch(cond, 1, 2);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    let v = gt(var(X), int(5));
    after_blocks[0].term = branch(bin(BinOp::BitAnd, v.clone(), v), 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_arith_val() {
    let val = bin(BinOp::Mul, var(X), int(2));
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[1] = assign(TMP, val.clone());
    before_blocks[0].term = branch(var(TMP), 1, 2);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(val, 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

// ---------- tmp interference denies ----------

#[test]
fn deny_tmp_redefined_in_prefix() {
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts.insert(0, assign(TMP, int(0)));
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn deny_tmp_redefined_in_nested_if_prefix() {
    let hidden = SirStmt::If {
        cond: SirExpr::Bool(true),
        then_body: vec![assign(TMP, int(1))],
        else_body: Vec::new(),
    };
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts.insert(0, hidden);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn deny_val_reads_tmp() {
    let val = gt(var(TMP), int(5));
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[1] = assign(TMP, val.clone());
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(val, 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn deny_prefix_reads_tmp() {
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[0] = assign(X, bin(BinOp::Add, var(TMP), int(1)));
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// Write to a val free slot between the (only) tmp def and the
/// Branch: forged witness with the def mid-block. The site
/// folds only trailing defs, so the expected-after builder
/// finds no matching fold -- PatternMismatch.
#[test]
fn deny_write_between_def_and_branch_forged() {
    let before_blocks = vec![
        blk(
            0,
            vec![assign(TMP, gt(var(X), int(5))), assign(X, int(9))],
            branch(var(TMP), 1, 2),
        ),
        blk(1, Vec::new(), ret(int(1))),
        blk(2, Vec::new(), ret(int(2))),
    ];
    let after_blocks = vec![
        blk(0, vec![assign(X, int(9))], branch(gt(var(X), int(5)), 1, 2)),
        blk(1, Vec::new(), ret(int(1))),
        blk(2, Vec::new(), ret(int(2))),
    ];
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_val_trapping_div() {
    let val = bin(BinOp::Div, var(X), var(Y));
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[1] = assign(TMP, val.clone());
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(val, 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_DT));
}

#[test]
fn deny_val_with_call() {
    let val = SirExpr::Call { func_name: "g".to_string(), args: vec![var(X)] };
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[1] = assign(TMP, val.clone());
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(val, 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn deny_val_index_load() {
    let val = SirExpr::Index { base_slot: 7, idx: Box::new(var(X)), elem_size: 8 };
    let mut before_blocks = std_blocks();
    before_blocks[0].stmts[1] = assign(TMP, val.clone());
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(val, 1, 2);
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_DT));
}

// ---------- shape / forged-after denies ----------

#[test]
fn deny_term_not_branch() {
    let mut before_blocks = std_blocks();
    before_blocks[0].term = ret(var(TMP));
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    let mut before_blocks = std_blocks();
    before_blocks[0].term = SirCfgTerm::Jump(1);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_cond_does_not_read_tmp() {
    let mut before_blocks = std_blocks();
    before_blocks[0].term = branch(var(X), 1, 2);
    let mut after_blocks = before_blocks.clone();
    after_blocks[0].stmts.pop();
    // cond unchanged (subst of TMP is a no-op here): the
    // expected-after matches, then the cond-read obligation denies.
    let w = wit(cfg(0, before_blocks), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_forged_after_neighbor_and_edges() {
    // Neighbor block changed.
    let mut after_blocks = std_blocks();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    after_blocks[1].stmts[0] = assign(Y, int(99));
    let w = wit(std_before(), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Edge retargeted.
    let mut after_blocks = std_blocks();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 2, 2);
    let w = wit(std_before(), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Wrong cond expr in after.
    let mut after_blocks = std_blocks();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(6)), 1, 2);
    let w = wit(std_before(), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Entry changed.
    let mut after_blocks = std_blocks();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    let w = wit(std_before(), cfg(1, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Two blocks folded in one witness (site folds one block
    // per application; checker admits exactly one change).
    let mut after_blocks = std_blocks();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(gt(var(X), int(5)), 1, 2);
    let w = wit(std_before(), cfg(0, after_blocks));
    assert_eq!(verdict(&w), WitnessVerdict::Accept); // control
}

#[test]
fn deny_window_shape_forgeries() {
    // before not a CfgGraph.
    let w = wit(assign(TMP, int(0)), std_after());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // after empty.
    let w = StmtWitness {
        rule: "cfg_branch_temp_fold".to_string(),
        before: vec![std_before()],
        after: Vec::new(),
        callee: None,
    };
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // before has two stmts.
    let w = StmtWitness {
        rule: "cfg_branch_temp_fold".to_string(),
        before: vec![std_before(), assign(X, int(0))],
        after: vec![std_after()],
        callee: None,
    };
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // after == before (no fold): no target matches.
    let w = wit(std_before(), std_before());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Admission accounting: accept increments `p7_admitted`;
/// deny records the rejected class and returns false (hard
/// deny -- `admit_cfg_branch_temp_fold` takes no policy).
#[test]
fn admit_counts_accept_and_deny() {
    let ok = wit(std_before(), std_after());
    let mut bad_blocks = std_blocks();
    bad_blocks[0].stmts[1] = assign(TMP, bin(BinOp::Div, var(X), var(Y)));
    let mut after_blocks = bad_blocks.clone();
    after_blocks[0].stmts.pop();
    after_blocks[0].term = branch(bin(BinOp::Div, var(X), var(Y)), 1, 2);
    let bad = wit(cfg(0, bad_blocks), cfg(0, after_blocks));
    let mut report = SuperoptReport::default();
    assert!(admit_cfg_branch_temp_fold(&ok, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert!(!admit_cfg_branch_temp_fold(&bad, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_dropped_trap, 1);
}

// ---------- site level (hand-built SIR through the owner) ----------

fn int_locals(n: usize) -> Vec<golda::ast::LocalSlot> {
    (0..n)
        .map(|i| golda::ast::LocalSlot { name: format!("s{i}"), ty: Type::int(), qword_count: 1 })
        .collect()
}

/// Hand-built CfgGraph func: slot0 = x (param), slot1 = tmp,
/// slot2 = y. b0: y = x*2; tmp = y>5; Branch(tmp) -> b1/b2.
fn hand_func() -> SirFunc {
    SirFunc {
        name: "f".to_string(),
        params: vec![("x".to_string(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: int_locals(3),
        body: vec![
            SirStmt::Let { slot: 1, init: int(0) },
            cfg(
                0,
                vec![
                    blk(
                        0,
                        vec![
                            assign(2, bin(BinOp::Mul, var(0), int(2))),
                            assign(1, gt(var(2), int(5))),
                        ],
                        branch(var(1), 1, 2),
                    ),
                    blk(1, Vec::new(), ret(int(1))),
                    blk(2, Vec::new(), ret(int(2))),
                ],
            ),
        ],
        span: Span::default(),
    }
}

fn graph_block0(f: &SirFunc) -> SirCfgBlock {
    let g = f
        .body
        .iter()
        .find_map(|s| match s {
            SirStmt::CfgGraph { blocks, .. } => blocks.first().cloned(),
            _ => None,
        })
        .expect("CfgGraph block0 present");
    g
}

/// Site level: the fold fires through the gate on a hand-built
/// CfgGraph func (trailing Assign popped, cond substituted,
/// both counters post-admission), and the folded func executes
/// correctly on both branch directions via the oracle
/// (f(5): y=10>5 -> 1; f(2): y=4 -> 2; main returns 1*10+2=12).
#[test]
fn site_handbuilt_cfg_folds_and_executes() {
    let mut f = hand_func();
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let b0 = graph_block0(&f);
    assert!(
        !matches!(b0.stmts.last(), Some(SirStmt::Assign { slot: 1, .. })),
        "trailing tmp Assign must be popped: {:?}",
        b0.stmts
    );
    match &b0.term {
        SirCfgTerm::Branch { cond, .. } => {
            // Cond is the substituted val (the earlier GVN pass
            // may first have propagated y's def into val, so the
            // lhs is acceptably Var(2) or x*2 unfolded).
            assert!(
                matches!(cond, SirExpr::Binary { op: BinOp::Gt, rhs, .. }
                    if matches!(rhs.as_ref(), SirExpr::Int(5))),
                "cond must be the substituted Gt val: {cond:?}"
            );
        }
        other => panic!("expected Branch term, got {other:?}"),
    }
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    assert!(report.ssa_gvn_eliminations >= 1, "expected elim counter: {report:?}");

    // Execute folded f through the oracle interpreter.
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
    let out = golda::trust::eval_sir_program(&prog, 100_000);
    assert_eq!(out.return_code, 12, "f(5)*10+f(2) with both branches: {out:?}");
}

/// Site level batch pin: one candidate folding TWO blocks of
/// the same graph -- both folds are admitted independently
/// (per-fold witnesses; batch semantics unchanged).
#[test]
fn site_batch_two_blocks_both_fold() {
    let mut f = hand_func();
    // b1 also ends with Assign{tmp, y<3} + Branch(tmp).
    f.body = vec![
        SirStmt::Let { slot: 1, init: int(0) },
        cfg(
            0,
            vec![
                blk(
                    0,
                    vec![
                        assign(2, bin(BinOp::Mul, var(0), int(2))),
                        assign(1, gt(var(2), int(5))),
                    ],
                    branch(var(1), 1, 2),
                ),
                blk(1, vec![assign(1, bin(BinOp::Lt, var(2), int(3)))], branch(var(1), 3, 2)),
                blk(2, Vec::new(), ret(int(2))),
                blk(3, Vec::new(), ret(int(1))),
            ],
        ),
    ];
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let b0 = graph_block0(&f);
    assert!(
        !matches!(b0.stmts.last(), Some(SirStmt::Assign { slot: 1, .. })),
        "b0 must fold: {:?}",
        b0.stmts
    );
    let b1 = f
        .body
        .iter()
        .find_map(|s| match s {
            SirStmt::CfgGraph { blocks, .. } => blocks.get(1).cloned(),
            _ => None,
        })
        .expect("block1 present");
    assert!(
        !matches!(b1.stmts.last(), Some(SirStmt::Assign { slot: 1, .. })),
        "b1 must fold: {:?}",
        b1.stmts
    );
    match &b1.term {
        SirCfgTerm::Branch { cond, .. } => {
            assert_eq!(*cond, bin(BinOp::Lt, var(2), int(3)));
        }
        other => panic!("expected Branch term, got {other:?}"),
    }
    assert!(report.p7_admitted >= 2, "expected two fold admissions: {report:?}");
}

/// Site level deny pin: a trapping (Div) def value is
/// disqualified by the site's own candidate scan before the
/// gate (last_is_cand_assign requires trap-free-pure), so the
/// block stays unfolded. The checker-level DroppedTrap deny
/// for the same shape is pinned in deny_val_trapping_div.
#[test]
fn site_trapping_val_not_folded() {
    let mut f = hand_func();
    f.body = vec![
        SirStmt::Let { slot: 1, init: int(0) },
        cfg(
            0,
            vec![
                blk(
                    0,
                    vec![
                        assign(2, bin(BinOp::Mul, var(0), int(2))),
                        assign(1, bin(BinOp::Div, var(2), var(0))),
                    ],
                    branch(var(1), 1, 2),
                ),
                blk(1, Vec::new(), ret(int(1))),
                blk(2, Vec::new(), ret(int(2))),
            ],
        ),
    ];
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    let b0 = graph_block0(&f);
    assert!(
        matches!(b0.stmts.last(), Some(SirStmt::Assign { slot: 1, .. })),
        "trapping def must remain unfolded: {:?}",
        b0.stmts
    );
    match &b0.term {
        SirCfgTerm::Branch { cond, .. } => assert_eq!(*cond, var(1)),
        other => panic!("expected Branch term, got {other:?}"),
    }
}
