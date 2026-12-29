//! P5 B4 (I-21 + I-22): state after a caught panic in the trust interpreter.
//!
//! The panic is raised in the test (test-only `catch_unwind`, not in `src/`).
//! Afterwards, the same thread must give exactly what a fresh thread gives:
//!   (a) an interpreter run whose frames allocate slice handles (slice heap, I-22);
//!   (b) an expression-capsule check whose both sides call functions (the capsule
//!       clears the slice heap before each case and evaluates calls via `eval_func`).
//!
//! Design: benchmarks/p5_incremental_design.md (sections 1.5, 4.5, 8.2).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::thread;

use golda::ast::{CompiledProgram, OptTier, SirExpr, SirStmt};
use golda::trust::{self, ExprCapsuleFrame, ExprCapsuleVerdict, InterpOutput, Policy};

/// Calls into `g{i+1}` with a freshly built array each frame, so every frame
/// allocates a slice handle. Leaf returns `p[0] + x`; each level adds 1.
/// `chain_slices(20, false)` returns 19.
fn chain_slices(n: usize, poison_last: bool) -> CompiledProgram {
    let mut s = String::new();
    s.push_str(&format!("fn g{}(p: &[int], x: int) -> int {{ return p[0] + x }}\n", n - 1));
    for i in (0..n - 1).rev() {
        s.push_str(&format!(
            "fn g{i}(p: &[int], x: int) -> int {{ let a: [int; 2] = [p[0], x]\n return g{}(&a, x) + 1 }}\n",
            i + 1
        ));
    }
    s.push_str("fn main() -> int { let seed: [int; 1] = [0]\n return g0(&seed, 0) }\n");
    let mut p = golda::compile_to_sir_with_tier_policy(&s, OptTier::O0, Policy::Legacy).unwrap();
    if poison_last {
        // Out-of-range slot read: the tree interpreter indexes `slots[*s]` without a check.
        let last = p.funcs.iter_mut().find(|f| f.name == format!("g{}", n - 1)).unwrap();
        last.body = vec![SirStmt::Return(Some(SirExpr::Var(9999)))];
    }
    p
}

/// Plain call chain (no slices), used by the capsule test.
fn chain_plain(n: usize, poison_last: bool) -> CompiledProgram {
    let mut s = String::new();
    s.push_str(&format!("fn g{}(n:int)->int{{return n}}\n", n - 1));
    for i in (0..n - 1).rev() {
        s.push_str(&format!("fn g{i}(n:int)->int{{return g{}(n)+1}}\n", i + 1));
    }
    s.push_str("fn main()->int{return g0(0)}\n");
    let mut p = golda::compile_to_sir_with_tier_policy(&s, OptTier::O0, Policy::Legacy).unwrap();
    if poison_last {
        let last = p.funcs.iter_mut().find(|f| f.name == format!("g{}", n - 1)).unwrap();
        last.body = vec![SirStmt::Return(Some(SirExpr::Var(9999)))];
    }
    p
}

fn run_main(p: &CompiledProgram) -> InterpOutput {
    trust::eval_sir_program(p, 1_000_000)
}

fn capsule_call_g0() -> SirExpr {
    SirExpr::Call { func_name: "g0".to_string(), args: vec![SirExpr::Int(0)] }
}

/// (a) Slice-heap scenario: a poisoned run that panics at depth 90 with slice
/// handles live, then a clean run on the same thread, against a fresh thread.
#[test]
fn slice_heap_after_caught_panic_matches_fresh_thread() {
    let poisoned = chain_slices(90, true);
    assert!(
        format!("{:?}", poisoned.funcs).contains("SliceFromArray"),
        "fixture must allocate slice handles"
    );
    let r = catch_unwind(AssertUnwindSafe(|| run_main(&poisoned)));
    assert!(r.is_err(), "poisoned slice chain must panic");

    let after_unwind = run_main(&chain_slices(20, false));
    let fresh = thread::spawn(|| run_main(&chain_slices(20, false))).join().unwrap();

    assert_eq!(after_unwind, fresh, "state after caught panic must equal a fresh thread");
    assert_eq!(after_unwind.return_code, 19);
    assert!(!after_unwind.halted_by_fuel);
}

/// (b) Expression capsule with calls on both sides: after a caught panic in the
/// same thread, the verdict must equal a fresh-thread verdict.
#[test]
fn expr_capsule_with_calls_after_caught_panic_matches_fresh_thread() {
    let poisoned = chain_plain(90, true);
    let r = catch_unwind(AssertUnwindSafe(|| {
        let frame = ExprCapsuleFrame::for_program(&poisoned);
        trust::check_expr_capsule(&capsule_call_g0(), &capsule_call_g0(), &frame)
    }));
    assert!(r.is_err(), "poisoned capsule must panic");

    let clean = chain_plain(20, false);
    let after_unwind = {
        let frame = ExprCapsuleFrame::for_program(&clean);
        trust::check_expr_capsule(&capsule_call_g0(), &capsule_call_g0(), &frame)
    };
    let fresh = thread::spawn(|| {
        let clean = chain_plain(20, false);
        let frame = ExprCapsuleFrame::for_program(&clean);
        trust::check_expr_capsule(&capsule_call_g0(), &capsule_call_g0(), &frame)
    })
    .join()
    .unwrap();

    assert_eq!(after_unwind, fresh, "capsule verdict after caught panic must equal a fresh thread");
    assert!(
        matches!(after_unwind, ExprCapsuleVerdict::Accept { .. }),
        "clean call capsule must be accepted, got {after_unwind:?}"
    );
}
