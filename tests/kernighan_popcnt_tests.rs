#![forbid(unsafe_code)]
//! S19 / design §C3: `kernighan_popcnt` stmt-witness gating of
//! the Kernighan popcnt loop collapse in superopt.rs
//! (`while x != 0 { x = x & (x-1); c = c + 1 }` ->
//! `[c += popcnt(x), x = 0]`). The checker re-derives the whole
//! loop shape independently: cond `x != 0` on a Var slot, body
//! exactly two plain Assigns (either order) with mirrored
//! clear-lowest-bit / increment-by-one forms, `c != x`,
//! droppable-by-form subexpressions, and the exact two-assign
//! after-shape. Obligations are deterministic: hard deny at
//! any policy (`admit_kernighan_popcnt`); on deny the While is
//! left untouched at the site.
//!
//! Form-mirror note: the site helper `is_clear_lowest_bit_of`
//! accepts three top-level shapes -- `Blsr(Var(x))` (reachable
//! because superopt_expr's blsr rewrite runs on the body
//! before the collapse attempt), `x & (x-1)` with the sub1
//! operand spelled Sub / Add(-1) / Lea, in either BitAnd
//! operand order. The checker mirrors the helper exactly
//! (design §C3's "two forms" shorthand omits the Blsr and
//! Add(-1) arms); the positive matrix below covers every arm.

use golda::ast::{BinOp, Interval, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs, Type, UnaryOp};
use golda::span::Span;
use golda::trust::{admit_kernighan_popcnt, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict};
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
fn sub(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Sub, l, r)
}
fn bitand(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::BitAnd, l, r)
}
fn ne(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Ne, l, r)
}
fn lea(index: SirExpr, scale: u8, disp: i32) -> SirExpr {
    SirExpr::Lea { base: None, index: Box::new(index), scale, disp }
}
fn blsr(e: SirExpr) -> SirExpr {
    SirExpr::Blsr(Box::new(e))
}
fn popcnt(e: SirExpr) -> SirExpr {
    SirExpr::Popcnt(Box::new(e))
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn while_(cond: SirExpr, body: Vec<SirStmt>) -> SirStmt {
    SirStmt::While { cond, body }
}
fn index(base_slot: usize, idx: SirExpr) -> SirExpr {
    SirExpr::Index { base_slot, idx: Box::new(idx), elem_size: 8 }
}

// Slots: x = 1, c = 2, other = 3.
const X: usize = 1;
const C: usize = 2;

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
fn wit(before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    StmtWitness { rule: "kernighan_popcnt".to_string(), before, after, callee: None }
}

/// The site's exact after-shape for (x, c).
fn site_after(x: usize, c: usize) -> Vec<SirStmt> {
    vec![
        assign(
            c,
            SirExpr::Binary {
                op: BinOp::Add,
                lhs: Box::new(var(c)),
                rhs: Box::new(popcnt(var(x))),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::range(0, 64),
            },
        ),
        assign(x, int(0)),
    ]
}
fn loop_wit(cond: SirExpr, body: Vec<SirStmt>) -> StmtWitness {
    wit(vec![while_(cond, body)], site_after(X, C))
}
fn clear_forms(x: usize) -> Vec<(&'static str, SirExpr)> {
    vec![
        ("binary-sub", bitand(var(x), sub(var(x), int(1)))),
        ("binary-sub-swapped", bitand(sub(var(x), int(1)), var(x))),
        ("binary-add-neg1", bitand(var(x), add(var(x), int(-1)))),
        ("lea-sub1", bitand(var(x), lea(var(x), 1, -1))),
        ("lea-sub1-swapped", bitand(lea(var(x), 1, -1), var(x))),
        ("blsr", blsr(var(x))),
    ]
}
fn incr_forms(c: usize) -> Vec<(&'static str, SirExpr)> {
    vec![
        ("binary", add(var(c), int(1))),
        ("binary-swapped", add(int(1), var(c))),
        ("lea", lea(var(c), 1, 1)),
    ]
}

const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;
const WD_DT: WitnessDeny = WitnessDeny::DroppedTrap;

/// Positive matrix (packet §4): every mirrored clear form x
/// every mirrored increment form x both body orders x both
/// cond orders accepts.
#[test]
fn accept_full_positive_matrix() {
    let conds: Vec<(&str, SirExpr)> = vec![
        ("x!=0", ne(var(X), int(0))),
        ("0!=x", ne(int(0), var(X))),
    ];
    let mut n = 0;
    for (cn, cond) in &conds {
        for (cln, clear) in clear_forms(X) {
            for (icn, incr) in incr_forms(C) {
                for rev in [false, true] {
                    let body = if rev {
                        vec![assign(C, incr.clone()), assign(X, clear.clone())]
                    } else {
                        vec![assign(X, clear.clone()), assign(C, incr.clone())]
                    };
                    let w = loop_wit(cond.clone(), body);
                    assert_eq!(
                        verdict(&w),
                        WitnessVerdict::Accept,
                        "cond={cn} clear={cln} incr={icn} rev={rev}"
                    );
                    n += 1;
                }
            }
        }
    }
    assert_eq!(n, 2 * 6 * 3 * 2);
}

#[test]
fn accept_packet_corners() {
    // {Binary clear, Lea clear} x {Binary incr, Lea incr}, both orders.
    let clear_bin = bitand(var(X), sub(var(X), int(1)));
    let clear_lea = bitand(var(X), lea(var(X), 1, -1));
    let incr_bin = add(var(C), int(1));
    let incr_lea = lea(var(C), 1, 1);
    for clear in [clear_bin, clear_lea] {
        for incr in [incr_bin.clone(), incr_lea.clone()] {
            for body in [
                vec![assign(X, clear.clone()), assign(C, incr.clone())],
                vec![assign(C, incr.clone()), assign(X, clear.clone())],
            ] {
                let w = loop_wit(ne(var(X), int(0)), body);
                assert_eq!(verdict(&w), WitnessVerdict::Accept);
            }
        }
    }
}

// ---------- body shape denies ----------

#[test]
fn deny_third_effect_stmt_in_body() {
    let body = vec![
        assign(X, blsr(var(X))),
        assign(C, add(var(C), int(1))),
        assign(3, int(0)),
    ];
    let w = loop_wit(ne(var(X), int(0)), body);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_body_len_one_and_zero() {
    let only_clear = loop_wit(ne(var(X), int(0)), vec![assign(X, blsr(var(X)))]);
    assert_eq!(verdict(&only_clear), WitnessVerdict::Deny(WD_P));
    let only_incr = loop_wit(ne(var(X), int(0)), vec![assign(C, add(var(C), int(1)))]);
    assert_eq!(verdict(&only_incr), WitnessVerdict::Deny(WD_P));
    let empty = loop_wit(ne(var(X), int(0)), Vec::new());
    assert_eq!(verdict(&empty), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_count_slot_equals_x() {
    let body = vec![assign(X, blsr(var(X))), assign(X, add(var(X), int(1)))];
    let w = wit(vec![while_(ne(var(X), int(0)), body)], site_after(X, X));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_duplicate_roles() {
    let two_clear = loop_wit(
        ne(var(X), int(0)),
        vec![assign(X, blsr(var(X))), assign(X, bitand(var(X), sub(var(X), int(1))))],
    );
    assert_eq!(verdict(&two_clear), WitnessVerdict::Deny(WD_P));
    let two_incr = loop_wit(
        ne(var(X), int(0)),
        vec![assign(C, add(var(C), int(1))), assign(3, add(var(3), int(1)))],
    );
    assert_eq!(verdict(&two_incr), WitnessVerdict::Deny(WD_P));
}

/// Targets must be plain Assign slots: a mem write (IndexAssign)
/// or field write in place of an Assign denies.
#[test]
fn deny_non_assign_targets() {
    let idx_stmt = SirStmt::IndexAssign {
        base_slot: C,
        idx: int(0),
        val: add(var(C), int(1)),
    };
    let w = loop_wit(ne(var(X), int(0)), vec![assign(X, blsr(var(X))), idx_stmt]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    let field_stmt = SirStmt::FieldAssign {
        base_slot: C,
        offset_slots: 0,
        val: add(var(C), int(1)),
    };
    let w = loop_wit(ne(var(X), int(0)), vec![assign(X, blsr(var(X))), field_stmt]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

// ---------- wrong clear/incr forms ----------

#[test]
fn deny_wrong_bit_clear_forms() {
    let wrongs: Vec<SirExpr> = vec![
        bitand(var(X), add(var(X), int(1))),      // x & (x+1)
        bitand(var(X), sub(var(X), int(2))),      // x & (x-2)
        bitand(var(X), sub(int(1), var(X))),      // x & (1-x)
        bitand(var(3), sub(var(X), int(1))),      // other & (x-1)
        bitand(var(X), sub(var(3), int(1))),      // x & (other-1)
        blsr(var(3)),                             // blsr(other)
        sub(var(X), int(1)),                      // x-1 alone (no and)
        lea(var(X), 1, -1),                       // x-1 lea alone
        bitand(var(X), lea(var(X), 2, -1)),       // wrong scale
        bitand(var(X), lea(var(X), 1, -2)),       // wrong disp
    ];
    for val in wrongs {
        let w = loop_wit(
            ne(var(X), int(0)),
            vec![assign(X, val.clone()), assign(C, add(var(C), int(1)))],
        );
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "val={val:?}");
    }
}

#[test]
fn deny_wrong_increment_forms() {
    let wrongs: Vec<SirExpr> = vec![
        add(var(C), int(2)),
        add(var(C), int(-1)),
        sub(var(C), int(-1)),
        add(var(3), int(1)),                    // increments other slot
        lea(var(C), 1, 2),
        lea(var(C), 2, 1),
        bitand(var(C), sub(var(C), int(1))),    // clear of c, not incr
    ];
    for val in wrongs {
        let w = loop_wit(
            ne(var(X), int(0)),
            vec![assign(X, blsr(var(X))), assign(C, val.clone())],
        );
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "val={val:?}");
    }
}

/// The clear must target the cond slot: clearing slot 3 while
/// cond tests slot 1 denies even though the form is a clear.
#[test]
fn deny_clear_of_wrong_slot() {
    let w = loop_wit(
        ne(var(X), int(0)),
        vec![assign(3, blsr(var(3))), assign(C, add(var(C), int(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

// ---------- cond forgeries ----------

#[test]
fn deny_cond_forgeries() {
    let body = || vec![assign(X, blsr(var(X))), assign(C, add(var(C), int(1)))];
    let cases: Vec<SirExpr> = vec![
        ne(var(X), int(1)),                     // x != 1
        ne(var(C), int(0)),                     // cond on c
        ne(add(var(X), int(0)), int(0)),        // non-Var lhs
        ne(var(X), var(C)),                     // rhs not literal 0
        bin(BinOp::Eq, var(X), int(0)),         // x == 0
        var(X),                                 // bare var
        int(1),                                 // constant cond
    ];
    for cond in cases {
        let w = loop_wit(cond.clone(), body());
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P), "cond={cond:?}");
    }
}

// ---------- droppable-by-form assert ----------

/// A load inside an otherwise BitAnd-shaped clear value denies
/// on the droppable assert (DroppedTrap), before form matching.
#[test]
fn deny_non_droppable_load_in_clear_value() {
    let val = bitand(var(X), index(7, var(X)));
    let w = loop_wit(
        ne(var(X), int(0)),
        vec![assign(X, val.clone()), assign(C, add(var(C), int(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_DT));

    // `x & ~(x-1)`: the Unary BitNot subexpr is outside the
    // droppable node set, so this denies DroppedTrap (before
    // form matching) rather than PatternMismatch -- refused
    // either way.
    let val = bitand(
        var(X),
        SirExpr::Unary { op: UnaryOp::BitNot, expr: Box::new(sub(var(X), int(1))) },
    );
    let w = loop_wit(
        ne(var(X), int(0)),
        vec![assign(X, val), assign(C, add(var(C), int(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_DT));
}

// ---------- forged after ----------

#[test]
fn deny_forged_after_popcnt_of_wrong_slot() {
    let body = vec![assign(X, blsr(var(X))), assign(C, add(var(C), int(1)))];
    let after = vec![assign(C, add(var(C), popcnt(var(3)))), assign(X, int(0))];
    let w = wit(vec![while_(ne(var(X), int(0)), body)], after);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_forged_after_not_c_plus_popcnt() {
    let body = vec![assign(X, blsr(var(X))), assign(C, add(var(C), int(1)))];
    let cases: Vec<Vec<SirStmt>> = vec![
        vec![assign(C, popcnt(var(X))), assign(X, int(0))],                 // missing +c
        vec![assign(C, add(var(3), popcnt(var(X)))), assign(X, int(0))],   // lhs not c
        vec![assign(3, add(var(3), popcnt(var(X)))), assign(X, int(0))],   // target not c
        vec![assign(C, sub(var(C), popcnt(var(X)))), assign(X, int(0))],   // sub not add
        vec![assign(C, add(var(C), popcnt(var(X))))],                       // missing x=0
        vec![assign(C, add(var(C), popcnt(var(X)))), assign(X, int(1))],   // x=1 not 0
        vec![assign(X, int(0)), assign(C, add(var(C), popcnt(var(X))))],   // order swapped
    ];
    for after in cases {
        let w = wit(vec![while_(ne(var(X), int(0)), body.clone())], after);
        assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    }
}

#[test]
fn deny_window_shape_forgeries() {
    let body = vec![assign(X, blsr(var(X))), assign(C, add(var(C), int(1)))];
    // before is not a While
    let w = wit(vec![assign(X, blsr(var(X)))], site_after(X, C));
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // before has two stmts
    let w = wit(
        vec![while_(ne(var(X), int(0)), body.clone()), assign(3, int(0))],
        site_after(X, C),
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
    // after len 3
    let mut after = site_after(X, C);
    after.push(assign(3, int(0)));
    let w = wit(vec![while_(ne(var(X), int(0)), body)], after);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Admission accounting: accept increments `p7_admitted`;
/// deny records the rejected class, returns false (hard deny
/// at any policy -- `admit_kernighan_popcnt` takes no policy).
#[test]
fn admit_kernighan_counts_accept_and_deny() {
    let f = func();
    let ok = loop_wit(
        ne(var(X), int(0)),
        vec![assign(X, blsr(var(X))), assign(C, add(var(C), int(1)))],
    );
    let bad = loop_wit(
        ne(var(X), int(0)),
        vec![assign(X, bitand(var(X), add(var(X), int(1)))), assign(C, add(var(C), int(1)))],
    );
    let mut report = SuperoptReport::default();
    assert!(admit_kernighan_popcnt(&ok, &f, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert!(!admit_kernighan_popcnt(&bad, &f, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_pattern_mismatch, 1);
}

// ---------- site level (end-to-end) ----------

fn run_src(src: &str, tag: &str) -> (String, SuperoptReport) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_kern_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_kern_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let report = art.program.report.clone();
    let out = Command::new(&bp).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (stdout, report)
}

/// Site level: a real Kernighan loop collapses (counter moves
/// post-admission) and executes correctly on the edges:
/// 0 -> 0 bits, 13 (1101b) -> 3, -1 (all 64 bits) -> 64,
/// i64::MIN (sign bit only) -> 1, single high bit -> 1; the
/// loop variable itself ends at 0.
#[test]
fn site_kernighan_collapses_and_executes_on_edges() {
    let src = r#"
        fn count_bits(x0: int) -> int {
            let mut x = x0
            let mut c = 0
            while x != 0 {
                x = x & (x - 1)
                c = c + 1
            }
            println(x)
            return c
        }
        fn main() -> int {
            println(count_bits(0))
            println(count_bits(13))
            println(count_bits(-1))
            println(count_bits(-9223372036854775807 - 1))
            println(count_bits(4611686018427387904))
            return 0
        }
    "#;
    let (out, report) = run_src(src, "edges");
    // Per call: x-after line (0) then count.
    assert_eq!(out, "0\n0\n0\n3\n0\n64\n0\n1\n0\n1\n");
    assert!(report.loops_collapsed_o1 >= 1, "expected a gated collapse, report: {report:?}");
    assert!(report.p7_admitted >= 1, "expected gate admissions, report: {report:?}");
}

/// Site level: reversed body order (increment first) also
/// collapses and computes correctly.
#[test]
fn site_kernighan_reversed_body_order_collapses() {
    let src = r#"
        fn count_bits(x0: int) -> int {
            let mut x = x0
            let mut c = 0
            while x != 0 {
                c = c + 1
                x = x & (x - 1)
            }
            return c
        }
        fn main() -> int {
            println(count_bits(255))
            println(count_bits(0))
            return 0
        }
    "#;
    let (out, report) = run_src(src, "revorder");
    assert_eq!(out, "8\n0\n");
    assert!(report.loops_collapsed_o1 >= 1, "expected a gated collapse, report: {report:?}");
}
