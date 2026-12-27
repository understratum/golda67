//! C9 LICM facility checker pins (trust.rs predicate form):
//! divisor invariance re-derivation. Pipeline pins live in
//! p7_integration_tests.rs.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, SirExpr, SirStmt, SuperoptReport};
use golda::trust::{admit_divisor_invariant, check_divisor_invariant, Policy};

fn var(s: usize) -> SirExpr { SirExpr::Var(s) }
fn int(v: i64) -> SirExpr { SirExpr::Int(v) }
fn div(lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op: BinOp::Div,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn add(lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op: BinOp::Add,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}

const D: usize = 1;

#[test]
fn c9_divisor_invariant_clean_body_admits() {
    // The Div itself reads d; reads are not writes.
    let body = vec![assign(0, add(var(0), div(var(2), var(D))))];
    assert!(check_divisor_invariant(&body, D));
    let body = vec![assign(0, int(1)), SirStmt::Expr(div(var(2), var(D)))];
    assert!(check_divisor_invariant(&body, D));
}

#[test]
fn c9_divisor_invariant_writes_deny() {
    // Direct assignment at top level.
    let body = vec![assign(D, add(var(D), int(1)))];
    assert!(!check_divisor_invariant(&body, D), "top-level assign");
    // Nested inside If.
    let body = vec![SirStmt::If {
        cond: var(3),
        then_body: vec![assign(D, int(2))],
        else_body: vec![],
    }];
    assert!(!check_divisor_invariant(&body, D), "nested If assign");
    // Nested inside While.
    let body = vec![SirStmt::While {
        cond: var(3),
        body: vec![assign(D, int(2))],
    }];
    assert!(!check_divisor_invariant(&body, D), "nested While assign");
    // Let rebinding the divisor slot.
    let body = vec![SirStmt::Let { slot: D, init: int(7) }];
    assert!(!check_divisor_invariant(&body, D), "Let rebinding");
    // Memory-base write naming the slot.
    let body = vec![SirStmt::IndexAssign {
        base_slot: D,
        idx: int(0),
        val: int(1),
    }];
    assert!(!check_divisor_invariant(&body, D), "IndexAssign base");
    // ForRange iter_slot is a write (here d happens to be the iter).
    let body = vec![SirStmt::ForRange {
        iter_slot: D,
        start: int(0),
        end: int(10),
        body: vec![],
        is_parallel: false,
    }];
    assert!(!check_divisor_invariant(&body, D), "iter slot write");
}

#[test]
fn c9_divisor_invariant_call_kills_deny() {
    // Design call kill: a user call mentioning the divisor slot in
    // any argument may mutate it through &mut aliasing.
    let body = vec![SirStmt::Expr(SirExpr::Call {
        func_name: "g".into(),
        args: vec![var(D)],
    })];
    assert!(!check_divisor_invariant(&body, D), "bare Var call arg");
    let body = vec![SirStmt::Expr(SirExpr::Call {
        func_name: "g".into(),
        args: vec![add(var(D), int(1))],
    })];
    assert!(!check_divisor_invariant(&body, D), "Var deep in call arg");
    // A call mentioning only other slots leaves d invariant.
    let body = vec![SirStmt::Expr(SirExpr::Call {
        func_name: "g".into(),
        args: vec![var(2), int(3)],
    })];
    assert!(check_divisor_invariant(&body, D), "call without d");
    // Writes to other slots do not touch d.
    let body = vec![assign(2, int(5)), assign(0, div(var(0), var(D)))];
    assert!(check_divisor_invariant(&body, D), "other-slot writes");
}

#[test]
fn c9_admit_divisor_invariant_counter_algebra() {
    let dirty = vec![assign(D, int(2))];
    let clean = vec![assign(0, div(var(0), var(D)))];
    // Clean: admitted under both policies.
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut rep = SuperoptReport::default();
        assert!(admit_divisor_invariant(&clean, D, policy, &mut rep));
        assert_eq!(rep.p7_admitted, 1);
        assert_eq!(rep.p7_rejected_operand_type, 0);
    }
    // Dirty: Certified rejects (OperandType); Legacy admits with record.
    let mut rep = SuperoptReport::default();
    assert!(!admit_divisor_invariant(&dirty, D, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_divisor_invariant(&dirty, D, Policy::Legacy, &mut rep), "Legacy admits with record");
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 1);
}
