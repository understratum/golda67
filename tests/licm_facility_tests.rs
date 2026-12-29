//! C9 LICM facility checker pins (trust.rs predicate form):
//! divisor invariance re-derivation. Pipeline pins live in
//! p7_integration_tests.rs.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, SirExpr, SirStmt, SuperoptReport};
use golda::stdlib::StdFn;
use golda::trust::{
    admit_arraysum_hoist, admit_divisor_invariant, admit_licm_let_hoist,
    check_arraysum_base_unwritten, check_divisor_invariant, check_licm_let_admissible, Policy,
};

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
fn binop(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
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


const Q: usize = 5;
const BASE: usize = 7;

fn let_stmt(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}

#[test]
fn c9_licm_let_clean_admits() {
    let init = add(var(1), var(2));
    let body = vec![
        let_stmt(Q, init.clone()),
        assign(0, add(var(0), var(Q))),
    ];
    assert!(check_licm_let_admissible(&body, Q, &init));
    // Chained shape (site view after an earlier hoist): reads of a
    // slot whose let already left the body re-derive clean.
    let init2 = add(var(Q), int(1));
    let body2 = vec![
        let_stmt(6, init2.clone()),
        assign(0, var(6)),
    ];
    assert!(check_licm_let_admissible(&body2, 6, &init2));
}

#[test]
fn c9_licm_let_reads_written_deny() {
    // init reads slot 3, which the body writes: loop-carried read
    // is not invariant.
    let init = add(var(1), var(3));
    let body = vec![let_stmt(Q, init.clone()), assign(3, int(1))];
    assert!(!check_licm_let_admissible(&body, Q, &init), "read of written slot");
    // Nested write (If body) of a read slot.
    let init = add(var(1), int(1));
    let body = vec![
        let_stmt(Q, init.clone()),
        SirStmt::If {
            cond: var(4),
            then_body: vec![assign(1, int(9))],
            else_body: vec![],
        },
    ];
    assert!(!check_licm_let_admissible(&body, Q, &init), "nested write of read slot");
    // Self-read: init reads its own slot (previous iteration's
    // value -- loop-carried by definition).
    let init = add(var(Q), int(1));
    let body = vec![let_stmt(Q, init.clone())];
    assert!(!check_licm_let_admissible(&body, Q, &init), "self read");
    // Call kill on a read slot.
    let init = add(var(1), int(1));
    let body = vec![
        let_stmt(Q, init.clone()),
        SirStmt::Expr(SirExpr::Call {
            func_name: "g".into(),
            args: vec![var(1)],
        }),
    ];
    assert!(!check_licm_let_admissible(&body, Q, &init), "call kill of read slot");
}

#[test]
fn c9_licm_let_write_count_deny() {
    let init = add(var(1), int(1));
    // Slot written twice in body (the Let plus a later Assign):
    // hoisting would stop resetting it each iteration.
    let body = vec![let_stmt(Q, init.clone()), assign(Q, int(2))];
    assert!(!check_licm_let_admissible(&body, Q, &init), "slot written twice");
    // Slot never written in body (defensive: exactly-once fails).
    let body = vec![assign(0, int(2))];
    assert!(!check_licm_let_admissible(&body, Q, &init), "slot unwritten");
}

#[test]
fn c9_licm_let_trapping_init_denied() {
    // Zero-trip adversarial (design): a trapping init must not be
    // hoisted into the preheader even when all its reads are
    // invariant. The site filter (is_side_effect_free) admits both
    // shapes below; droppable denies them.
    let init = div(var(1), var(2));
    let body = vec![let_stmt(Q, init.clone())];
    assert!(!check_licm_let_admissible(&body, Q, &init), "Div init traps on zero-trip");
    let init = SirExpr::Index {
        base_slot: BASE,
        idx: Box::new(var(1)),
        elem_size: 8,
    };
    let body = vec![let_stmt(Q, init.clone()), assign(0, var(Q))];
    assert!(!check_licm_let_admissible(&body, Q, &init), "Index init traps on zero-trip");
}

/// Slice-2 droppable alignment: total forms (SafeDiv, SafeGetOr
/// with droppable parts) hoist cleanly -- evaluating them in the
/// preheader gains no trap and loses no effect; a trapping
/// SafeGetOr fallback still denies (it evaluates on a miss).
#[test]
fn c9_licm_let_total_init_admits() {
    let init = binop(BinOp::SafeDiv, var(1), var(2));
    let body = vec![let_stmt(Q, init.clone()), assign(0, var(Q))];
    assert!(check_licm_let_admissible(&body, Q, &init), "SafeDiv total: hoist gains no trap");
    let init = SirExpr::SafeGetOr {
        base_slot: BASE,
        len: 4,
        idx: Box::new(var(1)),
        fallback: Box::new(int(-1)),
    };
    let body = vec![let_stmt(Q, init.clone()), assign(0, var(Q))];
    assert!(check_licm_let_admissible(&body, Q, &init), "SafeGetOr total with pure fallback");
    let init = SirExpr::SafeGetOr {
        base_slot: BASE,
        len: 4,
        idx: Box::new(var(1)),
        fallback: Box::new(div(int(1), var(2))),
    };
    let body = vec![let_stmt(Q, init.clone()), assign(0, var(Q))];
    assert!(!check_licm_let_admissible(&body, Q, &init), "SafeGetOr trapping fallback denies");
}

#[test]
fn c9_admit_licm_let_counter_algebra() {
    let init = add(var(1), int(1));
    let clean = vec![let_stmt(Q, init.clone()), assign(0, var(Q))];
    let trapping = div(var(1), var(2));
    let dirty = vec![let_stmt(Q, trapping.clone())];
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut rep = SuperoptReport::default();
        assert!(admit_licm_let_hoist(&clean, Q, &init, policy, &mut rep));
        assert_eq!(rep.p7_admitted, 1);
        assert_eq!(rep.p7_rejected_operand_type, 0);
    }
    let mut rep = SuperoptReport::default();
    assert!(!admit_licm_let_hoist(&dirty, Q, &trapping, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_licm_let_hoist(&dirty, Q, &trapping, Policy::Legacy, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 1);
}

fn arraysum_expr() -> SirExpr {
    SirExpr::StdCall {
        func: StdFn::ArraySum,
        args: vec![var(BASE)],
    }
}

#[test]
fn c9_arraysum_base_unwritten_admits() {
    let span = vec![assign(0, add(var(0), arraysum_expr()))];
    assert!(check_arraysum_base_unwritten(&span, BASE));
    // Writes to other slots in the span do not touch the base.
    let span = vec![
        let_stmt(9, int(3)),
        assign(0, add(var(0), arraysum_expr())),
    ];
    assert!(check_arraysum_base_unwritten(&span, BASE));
}

#[test]
fn c9_arraysum_base_written_denies() {
    // Design adversarial: aliasing write `arr[i] = ...` inside the
    // span -- the interference scan denies.
    let span = vec![
        SirStmt::IndexAssign {
            base_slot: BASE,
            idx: int(0),
            val: int(1),
        },
        assign(0, add(var(0), arraysum_expr())),
    ];
    assert!(!check_arraysum_base_unwritten(&span, BASE), "IndexAssign aliasing write");
    // Preheader-span write (first stmt of the span is the
    // preheader-to-loop region).
    let span = vec![
        let_stmt(BASE, int(0)),
        assign(0, add(var(0), arraysum_expr())),
    ];
    assert!(!check_arraysum_base_unwritten(&span, BASE), "preheader write of base");
    // Call kill mentioning the base.
    let span = vec![
        SirStmt::Expr(SirExpr::Call {
            func_name: "g".into(),
            args: vec![var(BASE)],
        }),
        assign(0, add(var(0), arraysum_expr())),
    ];
    assert!(!check_arraysum_base_unwritten(&span, BASE), "call kill of base");
    // All-mems poison (may-alias-anything writer) in the span.
    let span = vec![
        SirStmt::Expr(SirExpr::StdCall {
            func: StdFn::HostRead,
            args: vec![var(2)],
        }),
        assign(0, add(var(0), arraysum_expr())),
    ];
    assert!(!check_arraysum_base_unwritten(&span, BASE), "all-mems poison");
}

#[test]
fn c9_admit_arraysum_counter_algebra() {
    let clean = vec![assign(0, add(var(0), arraysum_expr()))];
    let dirty = vec![SirStmt::IndexAssign {
        base_slot: BASE,
        idx: int(0),
        val: int(1),
    }];
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut rep = SuperoptReport::default();
        assert!(admit_arraysum_hoist(&clean, BASE, policy, &mut rep));
        assert_eq!(rep.p7_admitted, 1);
        assert_eq!(rep.p7_rejected_operand_type, 0);
    }
    let mut rep = SuperoptReport::default();
    assert!(!admit_arraysum_hoist(&dirty, BASE, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_arraysum_hoist(&dirty, BASE, Policy::Legacy, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_admitted, 1);
}
