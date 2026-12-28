//! F3 expression-capsule pins (design §F3): sampled equivalence of two
//! SIR expressions through the capsule oracle (`trust::eval_expr`).
//! Accept requires equal values, stdout observations and final array
//! contents on every sampled case; unsupported forms and fuel
//! exhaustion are inconclusive (deny under Certified via
//! `admit_expr_capsule`, record otherwise).
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, SirExpr, SuperoptReport, UnaryOp};
use golda::stdlib::StdFn;
use golda::trust::{
    admit_expr_capsule, check_expr_capsule, ExprCapsuleDeny, ExprCapsuleFrame,
    ExprCapsuleVerdict, Policy, EXPR_CAPSULE_CASES,
};
use std::collections::HashMap;

fn var(s: usize) -> SirExpr { SirExpr::Var(s) }
fn int(v: i64) -> SirExpr { SirExpr::Int(v) }
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn bx(e: SirExpr) -> Box<SirExpr> { Box::new(e) }

fn empty_frame() -> ExprCapsuleFrame<'static> {
    ExprCapsuleFrame { func_map: HashMap::new(), strings: &[] }
}

/// Frame over a real compiled program carrying `inc(x) = x + 1`.
fn check_with_inc(before: &SirExpr, after: &SirExpr) -> ExprCapsuleVerdict {
    let p = golda::compile_to_sir_with_tier(
        "pure fn inc(x: int) -> int { return x + 1 }\nfn main() -> int { return inc(0) }",
        golda::ast::OptTier::O0,
    ).unwrap();
    let frame = ExprCapsuleFrame::for_program(&p);
    check_expr_capsule(before, after, &frame)
}

fn check(before: &SirExpr, after: &SirExpr) -> ExprCapsuleVerdict {
    check_expr_capsule(before, after, &empty_frame())
}

#[test]
fn identity_accepts_all_cases() {
    assert_eq!(
        check(&var(0), &var(0)),
        ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES }
    );
}

#[test]
fn lea_equivalent_pair_accepts() {
    // x * 2 == base x + index x * 1 + 0, wrapping on both sides.
    let before = bin(BinOp::Mul, var(0), int(2));
    let after = SirExpr::Lea { base: Some(bx(var(0))), index: bx(var(0)), scale: 1, disp: 0 };
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn add_const_mismatch_denies_at_case_0() {
    let before = bin(BinOp::Add, var(0), int(1));
    let after = bin(BinOp::Add, var(0), int(2));
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn andnot_bitnot_equivalent_accepts() {
    // AndNot(a, b) = b & !a; with b = -1 this is BitNot(a).
    let before = SirExpr::AndNot(bx(var(0)), bx(int(-1)));
    let after = SirExpr::Unary { op: UnaryOp::BitNot, expr: bx(var(0)) };
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn blsr_equivalent_accepts() {
    // Blsr(x) = x & (x - 1).
    let before = SirExpr::Blsr(bx(var(0)));
    let after = bin(BinOp::BitAnd, var(0), bin(BinOp::Sub, var(0), int(1)));
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn rotl_zero_accepts_rotl_one_denies() {
    let zero = SirExpr::Rotl(bx(var(0)), bx(int(0)));
    assert_eq!(check(&zero, &var(0)), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
    // Case 0 has x = 0 (rotates to itself); case 1 has x = 1 -> 2 != 1.
    let one = SirExpr::Rotl(bx(var(0)), bx(int(1)));
    assert_eq!(check(&one, &var(0)), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 1 }));
}

#[test]
fn parreduce_closedform_accepts_despite_iter_slot() {
    // sum_{i<6} (i + 1) both ways. ParReduce leaves its iterator slot
    // dirty (5); the closed form never touches it — scalar finals are
    // not observations, so this must accept.
    let before = SirExpr::ParReduce {
        iter_slot: 2, start: bx(int(0)), end: bx(int(6)), init: bx(int(0)),
        op: golda::ast::ReduceOp::Add, body_expr: bx(bin(BinOp::Add, var(2), int(1))),
    };
    let after = SirExpr::ClosedFormLinearSum { start: bx(int(0)), end: bx(int(6)), coeff_a: 1, coeff_b: 1 };
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
    let wrong = SirExpr::ClosedFormLinearSum { start: bx(int(0)), end: bx(int(6)), coeff_a: 1, coeff_b: 2 };
    assert_eq!(check(&before, &wrong), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn unsupported_forms_deny() {
    let cases = [
        SirExpr::Await { future_slot: 0 },
        SirExpr::StructLit { slot: 1, fields: vec![int(1)] },
        SirExpr::ArrayLit { slot: 1, elems: vec![int(1), int(2)] },
        SirExpr::ArrayRepeat { slot: 1, val: bx(int(3)), len: 4 },
    ];
    for e in &cases {
        assert_eq!(check(e, &int(0)), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::UnsupportedForm));
        assert_eq!(check(&int(0), e), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::UnsupportedForm));
    }
}

#[test]
fn unknown_callee_denies_known_callee_accepts() {
    let ghost = SirExpr::Call { func_name: "ghost_xyz".into(), args: vec![var(0)] };
    assert_eq!(check(&ghost, &var(0)), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::UnsupportedForm));
    let call = SirExpr::Call { func_name: "inc".into(), args: vec![var(0)] };
    let manual = bin(BinOp::Add, var(0), int(1));
    assert_eq!(check_with_inc(&call, &manual), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn stdout_observation_mismatch_denies() {
    // Values agree (both 1); only the printed observation differs.
    let before = bin(
        BinOp::Add,
        SirExpr::StdCall { func: StdFn::PrintInt, args: vec![var(0)] },
        int(1),
    );
    assert_eq!(check(&before, &int(1)), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 0 }));
    assert_eq!(check(&before, &before.clone()), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn array_write_observation_denies() {
    // Slot 3 is the array env slot. Before: write 42 into slot3[0],
    // then read it back (value 42). After: constant 42 plus a zeroed
    // read (value 42). Values and stdout agree; only the final array
    // contents differ — the observation dimension must deny.
    let write = SirExpr::StdCall {
        func: StdFn::SliceSet { elem_size: 8, is_f32: false },
        args: vec![int(3), int(0), int(42)],
    };
    let read0 = SirExpr::Index { base_slot: 3, idx: bx(int(0)), elem_size: 8 };
    let before = bin(BinOp::Add, write.clone(), read0.clone());
    let after = bin(BinOp::Add, int(42), bin(BinOp::Mul, read0, int(0)));
    assert_eq!(check(&before, &after), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 0 }));
    assert_eq!(check(&before, &before.clone()), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
    let _ = write;
}

#[test]
fn heap_allocation_ordinals_align() {
    // Heaps are cleared before each side runs, so returned slice
    // handles line up ordinal-for-ordinal (reference_eval discipline):
    // a self-comparison must accept, and SliceLen of a fresh
    // SliceFromArray over the 8-element env array is the constant 8.
    let alloc = SirExpr::StdCall { func: StdFn::SliceFromArray, args: vec![var(3)] };
    assert_eq!(check(&alloc, &alloc.clone()), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
    let len = SirExpr::StdCall { func: StdFn::SliceLen, args: vec![alloc] };
    assert_eq!(check(&len, &int(8)), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
}

#[test]
fn fuel_inconclusive_denies() {
    // Oversized ParReduce range voids the step budget in the oracle;
    // even a self-comparison is inconclusive, never fabricated agreement.
    let big = SirExpr::ParReduce {
        iter_slot: 2, start: bx(int(0)), end: bx(int(200_000)), init: bx(int(0)),
        op: golda::ast::ReduceOp::Add, body_expr: bx(var(2)),
    };
    assert_eq!(check(&big, &big.clone()), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseInconclusive { case: 0 }));
}

#[test]
fn floatbin_identity_accepts_and_mismatch_denies() {
    let mk = |rhs: f64| SirExpr::FloatBin {
        op: BinOp::Add,
        lhs: bx(SirExpr::FloatBits(1.5f64.to_bits())),
        rhs: bx(SirExpr::FloatBits(rhs.to_bits())),
        fast_math: false,
    };
    assert_eq!(check(&mk(2.5), &mk(2.5)), ExprCapsuleVerdict::Accept { agreed: EXPR_CAPSULE_CASES });
    assert_eq!(check(&mk(2.5), &mk(9.25)), ExprCapsuleVerdict::Deny(ExprCapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn admit_policy_algebra() {
    let mismatch = check(&bin(BinOp::Add, var(0), int(1)), &bin(BinOp::Add, var(0), int(2)));
    let accept = check(&var(0), &var(0));

    let mut report = SuperoptReport::default();
    assert!(admit_expr_capsule(&mismatch, Policy::Legacy, &mut report));
    assert_eq!((report.p7_capsule_rejected, report.p7_capsule_admitted), (1, 1));

    let mut report = SuperoptReport::default();
    assert!(!admit_expr_capsule(&mismatch, Policy::Certified, &mut report));
    assert_eq!((report.p7_capsule_rejected, report.p7_capsule_admitted), (1, 0));

    for policy in [Policy::Legacy, Policy::Certified] {
        let mut report = SuperoptReport::default();
        assert!(admit_expr_capsule(&accept, policy, &mut report));
        assert_eq!((report.p7_capsule_rejected, report.p7_capsule_admitted), (0, 1));
    }
}
