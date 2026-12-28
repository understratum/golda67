#![forbid(unsafe_code)]
//! S20 / design §C10: `full_array_reduction` stmt-witness
//! gating of `canonicalize_full_array_reduction`
//! (src/ssa_opt.rs LICM ForRange arm): serial
//! `for i in 0..len { acc = acc + arr[i] }` (literal len,
//! elem_size 8) ==> `acc = acc + ArraySum(arr)`. The checker
//! pattern-matches the loop exactly (mirror of the site
//! extractor, arm for arm -- probe-established on live
//! sources: the commuted sum `arr[i] + acc` is rejected by
//! the site and here; `0..arr.len()` reaches the site as a
//! folded Int literal and is fine), builds the expected
//! after-form itself, and compares structurally. Proof:
//! wrapping i64 addition is associative/commutative mod
//! 2^64 (reduction order irrelevant); same elements within
//! the same literal bounds (base array's declared length
//! equals the range length -- no OOB delta); acc != base
//! and base != iter (no aliasing); single-Assign body
//! (base immutable across iterations, no dropped effects);
//! iter read only in index position; serial loop. The
//! checker additionally requires acc != iter (site latent
//! gap on a pathological shape; deny is the safe direction).
//! Hard deny at any policy (`admit_full_array_reduction`).

use golda::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs, Type};
use golda::span::Span;
use golda::stdlib::StdFn;
use golda::trust::{
    admit_full_array_reduction, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict,
};
use std::process::Command;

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
fn add(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Add, l, r)
}
fn index(base_slot: usize, idx: SirExpr, elem_size: usize) -> SirExpr {
    SirExpr::Index { base_slot, idx: Box::new(idx), elem_size }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn forrange(iter_slot: usize, start: SirExpr, end: SirExpr, body: Vec<SirStmt>) -> SirStmt {
    SirStmt::ForRange { iter_slot, start, end, body, is_parallel: false }
}
fn arraysum(base: usize) -> SirExpr {
    SirExpr::StdCall { func: StdFn::ArraySum, args: vec![var(base)] }
}
/// The site's constructed after-stmt for (acc, base).
fn site_after(acc: usize, base: usize) -> SirStmt {
    assign(acc, add(var(acc), arraysum(base)))
}

// Slots: iter = 1, acc = 2, base = 3, other = 4.
const ITER: usize = 1;
const ACC: usize = 2;
const BASE: usize = 3;

fn locals_with(base_ty: Type) -> Vec<LocalSlot> {
    let mut locals: Vec<LocalSlot> = (0..6)
        .map(|i| LocalSlot { name: format!("s{i}"), ty: Type::Int(iv_full()), qword_count: 1 })
        .collect();
    locals[BASE].ty = base_ty;
    locals
}
fn default_locals() -> Vec<LocalSlot> {
    locals_with(Type::Array(Box::new(Type::Int(iv_full())), 4))
}
fn func_with(locals: Vec<LocalSlot>) -> SirFunc {
    SirFunc {
        name: "f".to_string(),
        params: Vec::new(),
        ret_ty: Type::Int(iv_full()),
        is_pure: false,
        is_async: false,
        locals,
        body: Vec::new(),
        span: Span::default(),
    }
}
fn verdict(w: &StmtWitness) -> WitnessVerdict {
    check_stmt_witness(w, &func_with(default_locals()))
}
fn verdict_locals(w: &StmtWitness, locals: &[LocalSlot]) -> WitnessVerdict {
    // Route through the dispatch with a func carrying these locals.
    check_stmt_witness(w, &func_with(locals.to_vec()))
}
fn wit(before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    StmtWitness { rule: "full_array_reduction".to_string(), before, after, callee: None }
}
fn classic_body(acc: usize, base: usize, iter: usize) -> Vec<SirStmt> {
    vec![assign(acc, add(var(acc), index(base, var(iter), 8)))]
}
fn classic_wit() -> StmtWitness {
    wit(
        vec![forrange(ITER, int(0), int(4), classic_body(ACC, BASE, ITER))],
        vec![site_after(ACC, BASE)],
    )
}

const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;
const WD_OT: WitnessDeny = WitnessDeny::OperandType;

// ---------- accepts ----------

#[test]
fn accept_classic_reduction() {
    assert_eq!(verdict(&classic_wit()), WitnessVerdict::Accept);
}

#[test]
fn accept_len_zero() {
    let locals = locals_with(Type::Array(Box::new(Type::Int(iv_full())), 0));
    let w = wit(
        vec![forrange(ITER, int(0), int(0), classic_body(ACC, BASE, ITER))],
        vec![site_after(ACC, BASE)],
    );
    assert_eq!(verdict_locals(&w, &locals), WitnessVerdict::Accept);
}

#[test]
fn accept_len_one() {
    let locals = locals_with(Type::Array(Box::new(Type::Int(iv_full())), 1));
    let w = wit(
        vec![forrange(ITER, int(0), int(1), classic_body(ACC, BASE, ITER))],
        vec![site_after(ACC, BASE)],
    );
    assert_eq!(verdict_locals(&w, &locals), WitnessVerdict::Accept);
}

// ---------- disjointness / aliasing denies ----------

#[test]
fn deny_acc_equals_base() {
    let w = wit(
        vec![forrange(ITER, int(0), int(4), classic_body(BASE, BASE, ITER))],
        vec![site_after(BASE, BASE)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Checker-stricter-than-site (packet obligation): if acc is
/// the iter slot itself, the body write perturbs iteration.
#[test]
fn deny_acc_equals_iter() {
    let w = wit(
        vec![forrange(ITER, int(0), int(4), classic_body(ITER, BASE, ITER))],
        vec![site_after(ITER, BASE)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_base_equals_iter() {
    let w = wit(
        vec![forrange(ITER, int(0), int(4), classic_body(ACC, ITER, ITER))],
        vec![site_after(ACC, ITER)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

// ---------- header / body shape denies ----------

#[test]
fn deny_elem_size_not_eight() {
    for elem in [1usize, 4, 16] {
        let body = vec![assign(ACC, add(var(ACC), index(BASE, var(ITER), elem)))];
        let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "elem={elem}");
    }
}

#[test]
fn deny_start_not_literal_zero() {
    for start in [int(1), int(-1), var(4), add(int(0), int(0))] {
        let w = wit(
            vec![forrange(ITER, start.clone(), int(4), classic_body(ACC, BASE, ITER))],
            vec![site_after(ACC, BASE)],
        );
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "start={start:?}");
    }
}

#[test]
fn deny_end_not_nonneg_literal() {
    for end in [var(4), int(-1), add(int(2), int(2)), index(BASE, int(0), 8)] {
        let w = wit(
            vec![forrange(ITER, int(0), end.clone(), classic_body(ACC, BASE, ITER))],
            vec![site_after(ACC, BASE)],
        );
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "end={end:?}");
    }
}

#[test]
fn deny_parallel_loop() {
    let mut lp = forrange(ITER, int(0), int(4), classic_body(ACC, BASE, ITER));
    if let SirStmt::ForRange { is_parallel, .. } = &mut lp {
        *is_parallel = true;
    }
    let w = wit(vec![lp], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_body_not_exactly_one_assign() {
    // Third/second statement (incl. a second write).
    let mut body = classic_body(ACC, BASE, ITER);
    body.push(assign(4, int(0)));
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Second write to the base array inside the body.
    let body = vec![
        assign(ACC, add(var(ACC), index(BASE, var(ITER), 8))),
        SirStmt::IndexAssign { base_slot: BASE, idx: var(ITER), val: int(0) },
    ];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Empty body.
    let w = wit(vec![forrange(ITER, int(0), int(4), Vec::new())], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // Single stmt but not an Assign.
    let body = vec![SirStmt::IndexAssign { base_slot: BASE, idx: var(ITER), val: int(0) }];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_index_not_exactly_var_iter() {
    for idx in [var(4), int(0), add(var(ITER), int(0)), var(ACC)] {
        let body = vec![assign(ACC, add(var(ACC), index(BASE, idx.clone(), 8)))];
        let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "idx={idx:?}");
    }
}

/// Iter slot read outside the index position: in the LHS of
/// the sum (the lhs must be exactly Var(acc)).
#[test]
fn deny_iter_read_outside_index() {
    let body = vec![assign(ACC, add(var(ITER), index(BASE, var(ITER), 8)))];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Commuted sum `arr[i] + acc`: the site's lhs check rejects
/// it (probe-confirmed); the checker mirrors the reject.
#[test]
fn deny_commuted_sum() {
    let body = vec![assign(ACC, add(index(BASE, var(ITER), 8), var(ACC)))];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_wrong_update_op_and_lhs() {
    // Sub instead of Add.
    let body = vec![assign(ACC, bin(BinOp::Sub, var(ACC), index(BASE, var(ITER), 8)))];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // LHS is a different slot than the target.
    let body = vec![assign(ACC, add(var(4), index(BASE, var(ITER), 8)))];
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

// ---------- locals mirror denies ----------

#[test]
fn deny_locals_len_mismatch() {
    let locals = locals_with(Type::Array(Box::new(Type::Int(iv_full())), 3));
    assert_eq!(
        verdict_locals(&classic_wit(), &locals),
        WitnessVerdict::Deny(WD_OT)
    );
}

#[test]
fn deny_locals_base_not_int_array() {
    // Base slot is a plain Int.
    let locals = locals_with(Type::Int(iv_full()));
    assert_eq!(
        verdict_locals(&classic_wit(), &locals),
        WitnessVerdict::Deny(WD_OT)
    );
    // Base is an array of the wrong element type.
    let locals = locals_with(Type::Array(Box::new(Type::Bool), 4));
    assert_eq!(
        verdict_locals(&classic_wit(), &locals),
        WitnessVerdict::Deny(WD_OT)
    );
    // Base slot beyond the locals frame.
    let body = classic_body(ACC, 9, ITER);
    let w = wit(vec![forrange(ITER, int(0), int(4), body)], vec![site_after(ACC, 9)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_OT));
}

// ---------- forged after ----------

#[test]
fn deny_forged_after_variants() {
    let lp = || forrange(ITER, int(0), int(4), classic_body(ACC, BASE, ITER));
    let cases: Vec<SirStmt> = vec![
        site_after(ACC, 4),                                            // wrong base
        site_after(4, BASE),                                           // wrong acc target
        assign(ACC, add(var(4), arraysum(BASE))),                      // lhs not acc
        assign(ACC, add(var(ACC), SirExpr::StdCall { func: StdFn::ArrayMin, args: vec![var(BASE)] })),
        assign(ACC, add(var(ACC), SirExpr::StdCall { func: StdFn::ArraySum, args: vec![] })),
        assign(ACC, add(var(ACC), SirExpr::StdCall { func: StdFn::ArraySum, args: vec![var(BASE), var(BASE)] })),
        assign(ACC, add(var(ACC), index(BASE, var(ITER), 8))),        // still a load
        assign(ACC, arraysum(BASE)),                                   // missing +acc
        SirStmt::Let { slot: ACC, init: add(var(ACC), arraysum(BASE)) }, // Let not Assign
    ];
    for after in cases {
        let w = wit(vec![lp()], vec![after]);
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    }
    // After with an extra statement.
    let w = wit(vec![lp()], vec![site_after(ACC, BASE), assign(4, int(0))]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // Before is not a ForRange.
    let w = wit(vec![assign(ACC, int(0))], vec![site_after(ACC, BASE)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Admission accounting: accept increments `p7_admitted`;
/// deny records the rejected class and returns false (hard
/// deny -- `admit_full_array_reduction` takes no policy).
#[test]
fn admit_counts_accept_and_deny() {
    let locals = default_locals();
    let ok = classic_wit();
    let bad_body = vec![assign(ACC, add(var(ACC), index(BASE, var(ITER), 4)))];
    let bad = wit(vec![forrange(ITER, int(0), int(4), bad_body)], vec![site_after(ACC, BASE)]);
    let mut report = SuperoptReport::default();
    assert!(admit_full_array_reduction(&ok, &locals, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert!(!admit_full_array_reduction(&bad, &locals, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_pattern_mismatch, 1);
}

// ---------- site level ----------

fn run_src(src: &str, tag: &str) -> (String, SuperoptReport) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_arrred_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_arrred_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let report = art.program.report.clone();
    let out = Command::new(&bp).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (stdout, report)
}

fn body_has_arraysum(src: &str, tier: golda::ast::OptTier) -> bool {
    let r = golda::compile_to_sir_with_tier_policy(src, tier, golda::trust::Policy::Certified).unwrap();
    r.funcs
        .iter()
        .find(|f| f.name == "f")
        .map(|f| format!("{:?}", f.body).contains("ArraySum"))
        .unwrap_or(false)
}

/// SIR level (O1, where the LICM canonicalizer runs): the
/// classic loop is canonicalized through the gate
/// (admission counted, ArraySum present in the body).
#[test]
fn site_classic_loop_canonicalizes_at_o1() {
    let src = "fn f() -> int { let a: [int; 4] = [1, 2, 3, 4]\nlet mut acc = 10\nfor i in 0..4 { acc = acc + a[i] }\nreturn acc }\nfn main() -> int { println(f())\nreturn 0 }";
    let r = golda::compile_to_sir_with_tier_policy(src, golda::ast::OptTier::O1, golda::trust::Policy::Certified).unwrap();
    assert!(r.report.p7_admitted >= 1, "expected gate admissions, report: {:?}", r.report);
    assert!(body_has_arraysum(src, golda::ast::OptTier::O1), "expected ArraySum canonical form at O1");
}

/// SIR level deny pins: commuted sum and literal-len mismatch
/// are NOT canonicalized (no ArraySum; the loop stays) -- the
/// site extractor rejects them before the gate, and the
/// checker mirrors those rejects (checker-level denies are
/// pinned in the tests above).
#[test]
fn site_deny_shapes_stay_loops_at_o1() {
    let commuted = "fn f() -> int { let a: [int; 4] = [1, 2, 3, 4]\nlet mut acc = 10\nfor i in 0..4 { acc = a[i] + acc }\nreturn acc }\nfn main() -> int { println(f())\nreturn 0 }";
    assert!(!body_has_arraysum(commuted, golda::ast::OptTier::O1), "commuted sum must not canonicalize");
    let mismatch = "fn f() -> int { let a: [int; 4] = [1, 2, 3, 4]\nlet mut acc = 10\nfor i in 0..3 { acc = acc + a[i] }\nreturn acc }\nfn main() -> int { println(f())\nreturn 0 }";
    assert!(!body_has_arraysum(mismatch, golda::ast::OptTier::O1), "len mismatch must not canonicalize");
}

/// Site level executions: canonicalized programs compute the
/// wrapping sum correctly at len 1, len 128 and with negative
/// elements (same value the serial loop computes); deny-shape
/// programs execute the original loop unchanged. (Len 0 is
/// pinned checker-side in accept_len_zero: the frontend
/// requires positive array lengths, so no source program
/// reaches the site with a zero-length base.)
#[test]
fn site_reduction_executions_correct() {
    let src = r#"
        fn sum1() -> int {
            let a: [int; 1] = [42]
            let mut acc = 0
            for i in 0..1 { acc = acc + a[i] }
            return acc
        }
        fn sumneg() -> int {
            let a: [int; 4] = [5, -3, 7, -2]
            let mut acc = 10
            for i in 0..4 { acc = acc + a[i] }
            return acc
        }
        fn sumbig() -> int {
            let a: [int; 128] = [1; 128]
            let mut acc = 0
            for i in 0..128 { acc = acc + a[i] }
            return acc
        }
        fn main() -> int {
            println(sum1())
            println(sumneg())
            println(sumbig())
            return 0
        }
    "#;
    let (out, _report) = run_src(src, "exec");
    assert_eq!(out, "42\n17\n128\n");

    // Deny shapes execute the untouched loop: commuted sum
    // (10+1+2+3+4=20) and len-mismatch partial range
    // (10+1+2+3=16) -- same values the loop computes.
    let src = r#"
        fn f() -> int {
            let a: [int; 4] = [1, 2, 3, 4]
            let mut acc = 10
            for i in 0..4 { acc = a[i] + acc }
            println(acc)
            let mut acc2 = 10
            for j in 0..3 { acc2 = acc2 + a[j] }
            return acc2
        }
        fn main() -> int { println(f())
            return 0 }
    "#;
    let (out, _report) = run_src(src, "denyexec");
    assert_eq!(out, "20\n16\n");
}
