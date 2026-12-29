#![forbid(unsafe_code)]
//! S24 / design §C16: `len_rematerialization` stmt-witness
//! gating of owner step 3b (`len(text)` rematerialization,
//! src/ssa_opt.rs `run_ssa_mem_licm_dce`). Witness = body
//! slice from the defining `Let{n, StrLen[Var(p0)]}`; the
//! frame snapshot rides in `callee`. The checker re-derives
//! the precondition (`params.first() == (Str, p0)`, n != p0),
//! mirrors the site's two passes (sentinel marking +
//! subst incl. nested bodies and CfgGraph terms; Let kept)
//! into a self-built expected-after and compares
//! structurally (Q1: judged on the slice only). Window
//! obligations are F4-lite (Q2): neither n nor p0 written /
//! call-killed / mem-written / expr-stored in the window --
//! strictly stronger than the site's `count_slot_writes`
//! guard (a Call mentioning Var(p0) between Let and use is
//! site-admitted but checker-denied: pinned behavioral
//! delta, identical semantics). The site IS reachable from
//! plain sources (probe: repeated `len(text)` at O1/O2), so
//! site tests drive the public owner on hand-built SIR +
//! oracle execution.

use golda::ast::{
    BinOp, Interval, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::span::Span;
use golda::stdlib::StdFn;
use golda::trust::{
    admit_len_rematerialization, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict,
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
fn add(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Add, a, b)
}
fn strlen_of(p0: usize) -> SirExpr {
    SirExpr::StdCall { func: StdFn::StrLen, args: vec![var(p0)] }
}
fn let_stmt(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn call_g(arg: SirExpr) -> SirExpr {
    SirExpr::Call { func_name: "g".to_string(), args: vec![arg] }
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

fn frame(params: Vec<(String, Type, usize)>) -> SirFunc {
    SirFunc {
        name: "f".to_string(),
        params,
        ret_ty: Type::Int(iv_full()),
        is_pure: false,
        is_async: false,
        locals: Vec::new(),
        body: Vec::new(),
        span: Span::default(),
    }
}
fn str_frame() -> SirFunc {
    frame(vec![("text".to_string(), Type::Str, 0)])
}
fn dummy_func() -> SirFunc {
    frame(Vec::new())
}
fn verdict(w: &StmtWitness) -> WitnessVerdict {
    check_stmt_witness(w, &dummy_func())
}
fn wit(before: Vec<SirStmt>, after: Vec<SirStmt>, callee: Option<SirFunc>) -> StmtWitness {
    StmtWitness {
        rule: "len_rematerialization".to_string(),
        before,
        after,
        callee: callee.map(Box::new),
    }
}
fn ret_stmt(e: SirExpr) -> SirStmt {
    SirStmt::Return(Some(e))
}

// ---------- checker: accepts ----------

#[test]
fn accept_basic() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(var(1), strlen_of(0))),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(strlen_of(0), strlen_of(0))),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_nested_if_indexassign_and_cfggraph_terms() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::If {
            cond: bin(BinOp::Gt, var(1), int(2)),
            then_body: vec![assign(2, var(1))],
            else_body: vec![],
        },
        SirStmt::IndexAssign { base_slot: 4, idx: var(1), val: var(1) },
        SirStmt::CfgGraph {
            entry: 0,
            blocks: vec![
                blk(0, vec![assign(3, var(1))], branch(bin(BinOp::Eq, var(1), int(5)), 1, 1)),
                blk(1, vec![], ret(var(1))),
            ],
        },
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::If {
            cond: bin(BinOp::Gt, strlen_of(0), int(2)),
            then_body: vec![assign(2, strlen_of(0))],
            else_body: vec![],
        },
        SirStmt::IndexAssign { base_slot: 4, idx: strlen_of(0), val: strlen_of(0) },
        SirStmt::CfgGraph {
            entry: 0,
            blocks: vec![
                blk(0, vec![assign(3, strlen_of(0))], branch(bin(BinOp::Eq, strlen_of(0), int(5)), 1, 1)),
                blk(1, vec![], ret(strlen_of(0))),
            ],
        },
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_preexisting_sentinel_read_mirrored() {
    // S21 doctrine: the site's subst replaces Var(MAX) too;
    // the checker mirrors the two passes exactly, so a
    // pre-existing sentinel read in the window is replaced
    // in the expected-after exactly as the site replaces it.
    let before = vec![let_stmt(1, strlen_of(0)), ret_stmt(var(usize::MAX))];
    let after = vec![let_stmt(1, strlen_of(0)), ret_stmt(strlen_of(0))];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_read_in_unreached_position_kept() {
    // ArrayLit elems are reached by neither pass; the read
    // stays Var(n) in the expected-after (site mirror:
    // incompleteness in the safe direction).
    let before = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, SirExpr::ArrayLit { slot: 2, elems: vec![var(1)] }),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, SirExpr::ArrayLit { slot: 2, elems: vec![var(1)] }),
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

// ---------- checker: denies ----------

#[test]
fn deny_n_rewritten() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        assign(1, int(5)),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        assign(1, int(5)),
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_n_rewritten_nested() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::If {
            cond: bin(BinOp::Gt, int(1), int(0)),
            then_body: vec![assign(1, int(9))],
            else_body: vec![],
        },
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::If {
            cond: bin(BinOp::Gt, int(1), int(0)),
            then_body: vec![assign(1, int(9))],
            else_body: vec![],
        },
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_second_def_of_n() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(1, int(3)),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(1, int(3)),
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_p0_written() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        assign(0, SirExpr::StrId(2)),
        ret_stmt(add(var(1), strlen_of(0))),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        assign(0, SirExpr::StrId(2)),
        ret_stmt(add(strlen_of(0), strlen_of(0))),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_call_kill_p0_behavioral_pin() {
    // The site admits this shape (its guard is blind to Call
    // mentions); the checker denies -- pinned delta, same
    // semantics (site-level twin below).
    let before = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, call_g(var(0))),
        ret_stmt(add(var(1), var(2))),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, call_g(var(0))),
        ret_stmt(add(strlen_of(0), var(2))),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_call_kill_n() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::Expr(call_g(var(1))),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        SirStmt::Expr(call_g(strlen_of(0))),
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_expr_store_into_n() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, SirExpr::ArrayLit { slot: 1, elems: vec![int(7)] }),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, SirExpr::ArrayLit { slot: 1, elems: vec![int(7)] }),
        ret_stmt(strlen_of(0)),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
}

#[test]
fn deny_frame_preconditions() {
    let before = vec![let_stmt(1, strlen_of(0)), ret_stmt(var(1))];
    let after = vec![let_stmt(1, strlen_of(0)), ret_stmt(strlen_of(0))];
    // param0 not Str
    let w = wit(before.clone(), after.clone(), Some(frame(vec![("x".to_string(), Type::int(), 0)])));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // no params at all
    let w = wit(before.clone(), after.clone(), Some(frame(Vec::new())));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // no frame snapshot
    let w = wit(before, after, None);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_wrong_let_init_and_n_eq_p0() {
    // StrLen of a different slot than param0
    let before = vec![let_stmt(1, strlen_of(1)), ret_stmt(var(1))];
    let after = vec![let_stmt(1, strlen_of(1)), ret_stmt(var(1))];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // init is not a StrLen at all
    let before = vec![let_stmt(1, var(0)), ret_stmt(var(1))];
    let after = vec![let_stmt(1, var(0)), ret_stmt(var(1))];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // n == p0 (site precondition count_slot_writes(body, p0)==0
    // can never hold for such a Let; checker denies outright)
    let before = vec![let_stmt(0, strlen_of(0)), ret_stmt(var(0))];
    let after = vec![let_stmt(0, strlen_of(0)), ret_stmt(strlen_of(0))];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_partial_substitution() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(var(1), var(1))),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(strlen_of(0), var(1))),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_let_removed() {
    let before = vec![let_stmt(1, strlen_of(0)), ret_stmt(var(1))];
    let after = vec![ret_stmt(strlen_of(0))];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn deny_forged_wrong_slot_replaced() {
    let before = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(var(1), var(2))),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        ret_stmt(add(var(1), strlen_of(0))),
    ];
    let w = wit(before, after, Some(str_frame()));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
}

#[test]
fn admit_counts_accept_and_deny() {
    let before = vec![let_stmt(1, strlen_of(0)), ret_stmt(var(1))];
    let after = vec![let_stmt(1, strlen_of(0)), ret_stmt(strlen_of(0))];
    let mut report = SuperoptReport::default();
    assert!(admit_len_rematerialization(&wit(before, after, Some(str_frame())), &mut report));
    assert_eq!(report.p7_admitted, 1);
    let before = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, call_g(var(0))),
        ret_stmt(var(1)),
    ];
    let after = vec![
        let_stmt(1, strlen_of(0)),
        let_stmt(2, call_g(var(0))),
        ret_stmt(strlen_of(0)),
    ];
    assert!(!admit_len_rematerialization(&wit(before, after, Some(str_frame())), &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_dropped_effect, 1);
}

// ---------- site level (hand-built SIR through the owner) ----------

fn int_locals(n: usize) -> Vec<golda::ast::LocalSlot> {
    (0..n)
        .map(|i| golda::ast::LocalSlot { name: format!("s{i}"), ty: Type::int(), qword_count: 1 })
        .collect()
}

fn eval_prog(funcs: Vec<SirFunc>, strings: Vec<String>, args: Vec<SirExpr>) -> i64 {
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
    let mut funcs = funcs;
    funcs.push(main_fn);
    let prog = golda::ast::CompiledProgram {
        funcs,
        strings,
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    };
    golda::trust::eval_sir_program(&prog, 100_000).return_code
}

fn g_func() -> SirFunc {
    SirFunc {
        name: "g".to_string(),
        params: vec![("s".to_string(), Type::Str, 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: int_locals(1),
        body: vec![ret_stmt(int(0))],
        span: Span::default(),
    }
}

fn f_func(body: Vec<SirStmt>, nlocals: usize) -> SirFunc {
    let mut locals = int_locals(nlocals);
    locals[0] = golda::ast::LocalSlot { name: "text".to_string(), ty: Type::Str, qword_count: 1 };
    SirFunc {
        name: "f".to_string(),
        params: vec![("text".to_string(), Type::Str, 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals,
        body,
        span: Span::default(),
    }
}

fn body_of(f: &SirFunc) -> &Vec<SirStmt> {
    &f.body
}

/// Plain-source shape (probe): `let n = len(text); return
/// n + len(text) + len(text)` -- the gate admits and the
/// n-read rematerializes (or GVN already did; either way the
/// final body reads StrLen everywhere, the Let is kept, and
/// execution returns 4+4+4=12).
#[test]
fn site_plain_repeat_len_rematerializes() {
    let mut f = f_func(
        vec![
            let_stmt(1, strlen_of(0)),
            ret_stmt(add(add(var(1), strlen_of(0)), strlen_of(0))),
        ],
        2,
    );
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    assert!(report.p7_admitted >= 1, "expected gate admissions: {report:?}");
    assert_eq!(body_of(&f).len(), 2, "body: {:?}", body_of(&f));
    assert_eq!(body_of(&f)[0], let_stmt(1, strlen_of(0)));
    assert_eq!(
        body_of(&f)[1],
        ret_stmt(add(add(strlen_of(0), strlen_of(0)), strlen_of(0))),
        "body: {:?}",
        body_of(&f)
    );
    assert_eq!(eval_prog(vec![f], vec!["abcd".to_string()], vec![int(0)]), 12);
}

/// Behavioral pin (Q2): a Call mentioning Var(p0) between
/// the Let and the use -- the site rematerializes here; the
/// gate denies and the Var(n) read stays. Semantics pinned
/// by oracle output (4 + 4 + 0 = 8 either way).
#[test]
fn site_call_between_let_and_use_denied_pin() {
    let mut f = f_func(
        vec![
            let_stmt(1, strlen_of(0)),
            let_stmt(2, call_g(var(0))),
            ret_stmt(add(add(var(1), strlen_of(0)), var(2))),
        ],
        3,
    );
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    assert!(
        report.p7_rejected_dropped_effect >= 1,
        "expected Q2 window deny (Call kill): {report:?} body={:?}",
        body_of(&f)
    );
    assert_eq!(
        body_of(&f)[2],
        ret_stmt(add(add(var(1), strlen_of(0)), var(2))),
        "denied rematerialization must leave Var(n) reads: {:?}",
        body_of(&f)
    );
    assert_eq!(
        eval_prog(vec![f, g_func()], vec!["abcd".to_string()], vec![int(0)]),
        8
    );
}

/// Batch pin: two candidate Lets; the first is denied (Call
/// kill of p0 in its window), the second admits. Deny does
/// not roll back the admitted neighbour (batch semantics
/// change vs. the site pinned here).
#[test]
fn site_batch_first_denied_second_admits() {
    let mut f = f_func(
        vec![
            let_stmt(1, strlen_of(0)),
            let_stmt(3, call_g(var(0))),
            let_stmt(2, strlen_of(0)),
            ret_stmt(add(add(var(1), var(2)), var(3))),
        ],
        4,
    );
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    assert!(report.p7_admitted >= 1, "expected admission for second Let: {report:?}");
    assert!(
        report.p7_rejected_dropped_effect >= 1,
        "expected deny for first Let: {report:?} body={:?}",
        body_of(&f)
    );
    assert_eq!(
        body_of(&f)[3],
        ret_stmt(add(add(var(1), strlen_of(0)), var(3))),
        "first Var(n1) kept, second Var(n2) rematerialized: {:?}",
        body_of(&f)
    );
    assert_eq!(
        eval_prog(vec![f, g_func()], vec!["abcd".to_string()], vec![int(0)]),
        8
    );
}

/// p0 written in the body: the site's own precondition
/// (`count_slot_writes(body, p0) == 0`) skips step 3b
/// entirely; the Var(n) read is preserved and execution
/// returns old-len + new-len = 4 + 2 = 6 (a buggy
/// rematerialization would return 2 + 2 = 4).
#[test]
fn site_p0_written_never_rematerializes() {
    let mut f = f_func(
        vec![
            let_stmt(1, strlen_of(0)),
            assign(0, SirExpr::StrId(1)),
            ret_stmt(add(var(1), strlen_of(0))),
        ],
        2,
    );
    let mut report = SuperoptReport::default();
    golda::ssa_opt::run_ssa_mem_licm_dce(&mut f, &mut report);
    assert_eq!(
        body_of(&f)[2],
        ret_stmt(add(var(1), strlen_of(0))),
        "Var(n) read must survive: {:?}",
        body_of(&f)
    );
    assert_eq!(
        eval_prog(vec![f], vec!["abcd".to_string(), "xy".to_string()], vec![int(0)]),
        6
    );
}
