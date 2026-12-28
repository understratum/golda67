#![forbid(unsafe_code)]
//! S14 / design §C4: exact identity checkers for O(1) closed-form
//! loop collapses (`ClosedFormLinearSum`, `ClosedFormSquareSum`,
//! `ClosedFormXorZeroToN`). The site extractors in superopt are
//! claims, never proof: each checker re-extracts the pattern,
//! verifies the candidate node's fields, and discharges
//! `start <= end` (plus the Linear codegen-parity domain) from
//! intervals recomputed out of `func.locals` + structure. Deny is
//! structural — no `ClosedForm*` node is emitted at any policy.

use golda::ast::{
    BinOp, Interval, LocalSlot, SirExpr, SirFunc, TargetOs, Type,
};
use golda::span::Span;
use golda::trust::{
    check_closed_form_linear_for_range, check_closed_form_linear_parreduce,
    check_closed_form_square_for_range, check_closed_form_square_parreduce,
    check_closed_form_xor_for_range, ClosedFormDeny,
};
use std::process::Command;

const ACC: usize = 0;
const ITER: usize = 1;
const START: usize = 2;
const END: usize = 3;

fn iv(lo: i128, hi: i128) -> Interval {
    Interval { lo, hi, non_zero: lo != 0 || hi != 0 }
}

fn func_with(start_iv: Interval, end_iv: Interval) -> SirFunc {
    let slot = |name: &str, i: Interval| LocalSlot {
        name: name.to_string(),
        ty: Type::Int(i),
        qword_count: 1,
    };
    SirFunc {
        name: "t".to_string(),
        params: Vec::new(),
        ret_ty: Type::Int(Interval::full_i64()),
        is_pure: true,
        is_async: false,
        locals: vec![
            slot("acc", Interval::full_i64()),
            slot("i", Interval::full_i64()),
            slot("s", start_iv),
            slot("e", end_iv),
        ],
        body: Vec::new(),
        span: Span::default(),
    }
}

fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
}
fn bin(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn linear_node(start: SirExpr, end: SirExpr, a: i64, b: i64) -> SirExpr {
    SirExpr::ClosedFormLinearSum {
        start: Box::new(start),
        end: Box::new(end),
        coeff_a: a,
        coeff_b: b,
    }
}

/// Discharged variable bounds (start ∈ [3,5], end ∈ [10,20]) accept.
#[test]
fn checker_accepts_discharged_variable_bounds() {
    let f = func_with(iv(3, 5), iv(10, 20));
    let val = bin(BinOp::Add, var(ACC), bin(BinOp::Add, bin(BinOp::Mul, int(2), var(ITER)), int(7)));
    let node = linear_node(var(START), var(END), 2, 7);
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(END), &node, &f),
        Ok(())
    );
    // ParReduce checker agrees on the same discharged bounds.
    let body = bin(BinOp::Add, bin(BinOp::Mul, int(2), var(ITER)), int(7));
    assert_eq!(
        check_closed_form_linear_parreduce(&body, ITER, &var(START), &var(END), &node, &f),
        Ok(())
    );
}

/// Arbitrary (undischarged) ParReduce-style bounds: hard deny.
#[test]
fn checker_denies_undischarged_bounds() {
    let f = func_with(Interval::full_i64(), Interval::full_i64());
    let body = var(ITER);
    let node = linear_node(var(START), var(END), 1, 0);
    assert_eq!(
        check_closed_form_linear_parreduce(&body, ITER, &var(START), &var(END), &node, &f),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
    // Same for the ForRange checker over fully-wide locals.
    let val = bin(BinOp::Add, var(ACC), var(ITER));
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(END), &node, &f),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
}

/// Inverted intervals (start ∈ [10,20], end ∈ [3,5]) deny.
#[test]
fn checker_denies_inverted_interval_bounds() {
    let f = func_with(iv(10, 20), iv(3, 5));
    let val = bin(BinOp::Add, var(ACC), var(ITER));
    let node = linear_node(var(START), var(END), 1, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(END), &node, &f),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
}

/// §F1 discipline: annotations stamped on the candidate binary are
/// never read. With the *local declarations* wide the collapse is
/// denied even when the surrounding binary carries narrow (bogus)
/// `lhs_iv` stamps; with the locals narrow it is admitted.
#[test]
fn misstamped_annotations_are_ignored() {
    let val = SirExpr::Binary {
        op: BinOp::Add,
        lhs: Box::new(var(ACC)),
        rhs: Box::new(var(ITER)),
        // Bogus narrow stamps claiming start==end==7 — must not help.
        lhs_iv: iv(7, 7),
        rhs_iv: iv(7, 7),
    };
    let node = linear_node(var(START), var(START), 1, 0);
    let wide = func_with(iv(0, 100), iv(0, 100));
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(START), &node, &wide),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
    let narrow = func_with(iv(7, 7), iv(7, 7));
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(START), &node, &narrow),
        Ok(())
    );
}

/// Forged extraction shapes deny: the site's extractor is a claim,
/// the checker re-derives. `i*i` is not linear; a term mentioning
/// the accumulator is not a summand; wrong coefficients mismatch.
#[test]
fn forged_pattern_shapes_denied() {
    let f = func_with(iv(0, 0), iv(10, 10));
    // i*i masquerading as a linear term.
    let val = bin(BinOp::Add, var(ACC), bin(BinOp::Mul, var(ITER), var(ITER)));
    let node = linear_node(var(START), var(END), 1, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &var(START), &var(END), &node, &f),
        Err(ClosedFormDeny::PatternMismatch)
    );
    // Term mentions the accumulator: (acc + i) + acc.
    let val2 = bin(BinOp::Add, bin(BinOp::Add, var(ACC), var(ITER)), var(ACC));
    assert_eq!(
        check_closed_form_linear_for_range(&val2, ACC, ITER, &var(START), &var(END), &node, &f),
        Err(ClosedFormDeny::PatternMismatch)
    );
    // Coefficient forgery: node claims 2i, body is i.
    let val3 = bin(BinOp::Add, var(ACC), var(ITER));
    let node2 = linear_node(var(START), var(END), 2, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val3, ACC, ITER, &var(START), &var(END), &node2, &f),
        Err(ClosedFormDeny::PatternMismatch)
    );
    // Node bounds forgery: node end != loop end.
    let node3 = linear_node(var(START), var(START), 1, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val3, ACC, ITER, &var(START), &var(END), &node3, &f),
        Err(ClosedFormDeny::PatternMismatch)
    );
}

/// Square/XOR gates: accept on discharged ranges; non-{0,1} starts
/// and undischarged ends deny.
#[test]
fn square_and_xor_checker_gates() {
    let f = func_with(iv(0, 0), iv(50, 50));
    let sq_node = SirExpr::ClosedFormSquareSum { end: Box::new(var(END)) };
    let sq_val = bin(BinOp::Add, var(ACC), bin(BinOp::Mul, var(ITER), var(ITER)));
    assert_eq!(
        check_closed_form_square_for_range(&sq_val, ACC, ITER, &int(0), &var(END), &sq_node, &f),
        Ok(())
    );
    // start = 2 is outside the Faulhaber emission shape.
    assert_eq!(
        check_closed_form_square_for_range(&sq_val, ACC, ITER, &int(2), &var(END), &sq_node, &f),
        Err(ClosedFormDeny::PatternMismatch)
    );
    // ParReduce square checker agrees.
    let sq_body = bin(BinOp::Mul, var(ITER), var(ITER));
    assert_eq!(
        check_closed_form_square_parreduce(&sq_body, ITER, &int(1), &var(END), &sq_node, &f),
        Ok(())
    );

    // XOR: acc ^ i over 0..e discharges; a fully-wide end denies.
    let xor_node = SirExpr::ClosedFormXorZeroToN { end: Box::new(var(END)) };
    let xor_val = bin(BinOp::BitXor, var(ACC), var(ITER));
    assert_eq!(
        check_closed_form_xor_for_range(&xor_val, ACC, ITER, &int(0), &var(END), &xor_node, &f),
        Ok(())
    );
    let wide_end = func_with(iv(0, 0), Interval::full_i64());
    assert_eq!(
        check_closed_form_xor_for_range(&xor_val, ACC, ITER, &int(0), &var(END), &xor_node, &wide_end),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
}

/// Parity lemma embodied: (s+e−1)(e−s) is even for all integers —
/// the finite fact the Linear identity's exact `/2` rests on. Pins
/// the lemma over a boundary-heavy grid (odd spans, negative
/// bounds, zero spans), where a naive `(...)/2` would truncate.
#[test]
fn parity_lemma_holds_on_grid() {
    for s in -64i128..=64 {
        for e in -64i128..=64 {
            assert_eq!((s + e - 1) * (e - s) % 2, 0, "s={s} e={e}");
        }
    }
    for s in [i64::MIN as i128, i64::MIN as i128 + 1, -1, 0, 1, i64::MAX as i128 - 1] {
        for e in [i64::MIN as i128, -1, 0, 1, i64::MAX as i128] {
            assert_eq!((s + e - 1) * (e - s) % 2, 0, "s={s} e={e}");
        }
    }
}

/// Algebraic identity grid (wrapping loop in Rust vs the i128
/// closed forms reduced mod 2^64), including negative ranges and
/// the odd/even boundaries.
#[test]
fn identity_semantics_grid() {
    let lin = |s: i128, e: i128, a: i128, b: i128| -> i64 {
        let n = e - s;
        let tri = if n <= 0 { 0 } else { (s + e - 1) * n / 2 };
        (a * tri + b * n) as i64
    };
    for (s, e) in [(-5i128, 9i128), (0, 10), (3, 17), (-100, -1), (7, 7), (-1, 0), (0, 1), (-9, 9)] {
        for (a, b) in [(1i128, 0i128), (2, 7), (-3, 5), (0, 4)] {
            let mut acc = 0i64;
            let mut i = s;
            while i < e {
                acc = acc.wrapping_add((a * i + b) as i64);
                i += 1;
            }
            assert_eq!(lin(s, e, a, b), acc, "linear s={s} e={e} a={a} b={b}");
        }
    }
    for e in [0i128, 1, 2, 3, 999, 1000] {
        let mut acc = 0i64;
        let mut i = 0i128;
        while i < e {
            acc = acc.wrapping_add((i * i) as i64);
            i += 1;
        }
        let node = (e * (e - 1) * (2 * e - 1) / 6) as i64;
        assert_eq!(node, acc, "square e={e}");
    }
    for e in 0i64..64 {
        let mut acc = 0i64;
        for i in 0..e {
            acc ^= i;
        }
        let m = e - 1;
        let node = if e <= 0 { 0 } else {
            match m & 3 {
                0 => m,
                1 => 1,
                2 => m + 1,
                _ => 0,
            }
        };
        assert_eq!(node, acc, "xor e={e}");
    }
}

/// Literal bounds discharge directly: s>e denies, s==e (empty but
/// ordered) admits — the ℤ identity is 0 there on both sides.
#[test]
fn literal_bounds_discharge_at_checker() {
    let f = func_with(iv(0, 0), iv(0, 0));
    let val = bin(BinOp::Add, var(ACC), var(ITER));
    let node_inv = linear_node(int(10), int(5), 1, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &int(10), &int(5), &node_inv, &f),
        Err(ClosedFormDeny::RangeNotDischarged)
    );
    let node_empty = linear_node(int(5), int(5), 1, 0);
    assert_eq!(
        check_closed_form_linear_for_range(&val, ACC, ITER, &int(5), &int(5), &node_empty, &f),
        Ok(())
    );
}

fn run_src(src: &str, tag: &str) -> (usize, usize, String) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_cf_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_cf_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let (c, d) = (
        art.program.report.loops_collapsed_o1,
        art.program.report.closed_form_collapses_denied,
    );
    let out = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&bp))), std::path::Path::new(&(&bp))).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (c, d, stdout)
}

/// End-to-end: discharged literal burns collapse and run exact,
/// including the i64-boundary pins (codegen-parity: wrapped node
/// semantics vs executed binary, S14 finding — Linear span-domain
/// gate keeps the wrapping-i64 codegen inside its exact domain).
#[test]
fn e2e_collapses_run_exact_at_boundaries() {
    // Gauss at e = i64::MAX (span and s+e−1 both fit i64).
    let e = i64::MAX as i128;
    let expect = (e * (e - 1) / 2) as i64;
    let (c, d, out) = run_src(
        "fn main() -> int { let mut s = 0\nfor i in 0..9223372036854775807 { s += i }\nprintln(s)\nreturn 0 }",
        "maxgauss",
    );
    assert_eq!((c, d), (1, 0));
    assert_eq!(out.trim(), expect.to_string());

    // Square with a huge end (instant only via the O(1) form).
    let n = 1_000_000_000i128;
    let expect_sq = (n * (n - 1) * (2 * n - 1) / 6) as i64;
    let (c, d, out) = run_src(
        "fn main() -> int { let mut s = 0\nfor i in 0..1000000000 { s += i * i }\nprintln(s)\nreturn 0 }",
        "bigsq",
    );
    assert_eq!((c, d), (1, 0));
    assert_eq!(out.trim(), expect_sq.to_string());

    // XOR with end = 10^12, e ≡ 0 (mod 4) branch.
    let (c, d, out) = run_src(
        "fn main() -> int { let mut s = 0\nfor i in 0..1000000000000 { s ^= i }\nprintln(s)\nreturn 0 }",
        "bigxor",
    );
    assert_eq!((c, d), (1, 0));
    assert_eq!(out.trim(), "0");

    // Near-top two-step range: loop_nest unrolls tiny literal
    // counts before superopt ever sees a ForRange, so no collapse
    // is attempted — pin the executed semantics only.
    let s = 9223372036854775805i128;
    let e2 = i64::MAX as i128;
    let expect2 = ((s + e2 - 1) * (e2 - s) / 2) as i64;
    let (_c, _d, out) = run_src(
        "fn main() -> int { let mut t = 0\nfor i in 9223372036854775805..9223372036854775807 { t += i }\nprintln(t)\nreturn 0 }",
        "topgauss",
    );
    assert_eq!(out.trim(), expect2.to_string());

    // Codegen-parity domain gate, end-to-end: start+e−1 overflows
    // i64 near the top, so the wrapping-i64 codegen would diverge
    // from the i128 node semantics — the checker must refuse the
    // collapse (denied=1) and the loop computes the exact sum.
    let s3 = i64::MAX as i128 - 5_000_000;
    let expect3 = ((s3 + e2 - 1) * (e2 - s3) / 2) as i64;
    let (c, d, out) = run_src(
        "fn main() -> int { let mut t = 0\nfor i in 9223372036849775807..9223372036854775807 { t += i }\nprintln(t)\nreturn 0 }",
        "domaingate",
    );
    assert_eq!((c, d), (0, 1));
    assert_eq!(out.trim(), expect3.to_string());
}

/// Inverted / empty literal ranges: the collapse is forbidden and
/// the loop (running zero iterations) stays. s>e and s==e both pin
/// the RangeNotDischarged path end-to-end.
#[test]
fn e2e_inverted_and_empty_ranges_deny_collapse() {
    let (c, _d, out) = run_src(
        "fn main() -> int { let mut t = 0\nfor i in 10..5 { t += i }\nprintln(t)\nreturn 0 }",
        "inv",
    );
    assert_eq!(c, 0);
    assert_eq!(out.trim(), "0");

    // Empty-but-ordered range (s == e) discharges (5 <= 5) and the
    // identity evaluates to 0: collapse is sound and observed.
    let (c, _d, out) = run_src(
        "fn main() -> int { let mut t = 0\nfor i in 5..5 { t += i }\nprintln(t)\nreturn 0 }",
        "empty",
    );
    assert_eq!(c, 1);
    assert_eq!(out.trim(), "0");
}


/// Slice 0 (S15 package): a literal range whose span does not fit
/// i64 used to panic `loop_nest` (`e - s` unchecked subtract in the
/// software-prefetch trip heuristic) before superopt ever ran. The
/// span computation is now checked with a silent bail-out: the
/// program compiles, the loop stays in non-unrolled form, and
/// reachable executions match interpreter semantics.
#[test]
fn span_overflow_literal_range_does_not_panic() {
    // Positive overflow: span = 2*i64::MAX - 1. Execution is not
    // reachable (2^63 iterations), so pin compile-success + the
    // loop surviving in ForRange form (bail-out, no unroll/collapse).
    let src = "fn main() -> int { let mut s = 0\nfor i in (0 - 9223372036854775807)..9223372036854775807 { s += i }\nprintln(s)\nreturn 0 }";
    let art = golda::compile_source(src, TargetOs::LinuxX86_64)
        .expect("span-overflow literal range compiles without panic");
    let dbg = format!("{:?}", art.program.funcs[0].body);
    assert!(dbg.contains("ForRange"), "loop must survive un-unrolled: {dbg}");
    assert!(!dbg.contains("ClosedForm"), "no closed form outside the parity domain");

    // Negative overflow (inverted range, zero iterations): fully
    // runnable; interpreter semantics = empty loop, result 0.
    let (_c, _d, out) = run_src(
        "fn main() -> int { let mut t = 0\nfor i in 9223372036854775807..(0 - 9223372036854775807 - 1) { t += i }\nprintln(t)\nreturn 0 }",
        "spanunder",
    );
    assert_eq!(out.trim(), "0");
}

#[path = "support/spawn.rs"]
mod spawn;
