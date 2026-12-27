//! C1 LEA-identity checker pins (trust.rs normalizer facility).
//! Pipeline pins live in p7_integration_tests.rs; the wrapping
//! property grid in lea_identity_property_tests.rs.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, SirExpr, SirFunc, SuperoptReport, UnaryOp};
use golda::trust::{admit_lea_identity, check_lea_identity, LeaDeny, Policy};

fn func() -> SirFunc {
    // f(a: int, b: int, c: float) -> int -- slots by name below.
    golda::compile_to_sir_with_tier(
        "pure fn f(a: int, b: int, c: float) -> int { return a }\nfn main() -> int { return f(1, 2, 1.5) }",
        golda::ast::OptTier::O0,
    ).unwrap().funcs.into_iter().find(|f| f.name == "f").unwrap()
}
fn slot(f: &SirFunc, name: &str) -> usize {
    f.locals.iter().position(|l| l.name == name).expect("local exists")
}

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
fn add(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Add, l, r) }
fn sub(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Sub, l, r) }
fn mul(l: SirExpr, r: SirExpr) -> SirExpr { bin(BinOp::Mul, l, r) }
fn lea(base: Option<SirExpr>, index: SirExpr, scale: u8, disp: i32) -> SirExpr {
    SirExpr::Lea {
        base: base.map(Box::new),
        index: Box::new(index),
        scale,
        disp,
    }
}

#[test]
fn c1_x_add_x_admits() {
    let f = func();
    let a = var(slot(&f, "a"));
    let before = add(a.clone(), a.clone());
    let after = lea(Some(a.clone()), a, 1, 0);
    assert_eq!(check_lea_identity(&before, &after, &f), Ok(()));
}

#[test]
fn c1_x_add_x_trapping_atom_admits_at_equal_count() {
    // Coordinator pin: duplicated TRAPPING atom at equal count
    // admits when the form is exactly the site's x+x -> Lea.
    // Atom (a / b): int-typed (Div over int locals) but not
    // droppable; count 2 -> 2, so no droppable obligation fires.
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let atom = bin(BinOp::Div, var(sa), var(sb));
    assert!(golda::trust::check_lea_identity(
        &add(atom.clone(), atom.clone()),
        &lea(Some(atom.clone()), atom, 1, 0),
        &f,
    ).is_ok());
}

#[test]
fn c1_x_add_x_index_atom_denied_operand() {
    // Index atoms are not proven int-typed by the frame predicate
    // (`int_typed` is conservative): the duplicating fusion denies
    // OperandType even though the site pre-filter
    // (is_side_effect_free) admits Index operands today.
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let atom = SirExpr::Index {
        base_slot: sa,
        idx: Box::new(var(sb)),
        elem_size: 8,
    };
    let before = add(atom.clone(), atom.clone());
    let after = lea(Some(atom.clone()), atom, 1, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::OperandType)
    );
}

#[test]
fn c1_mul_small_const_shapes_admit() {
    let f = func();
    let a = var(slot(&f, "a"));
    let cases: Vec<(i64, SirExpr)> = vec![
        (2, lea(None, a.clone(), 2, 0)),
        (3, lea(Some(a.clone()), a.clone(), 2, 0)),
        (4, lea(None, a.clone(), 4, 0)),
        (5, lea(Some(a.clone()), a.clone(), 4, 0)),
        (8, lea(None, a.clone(), 8, 0)),
        (9, lea(Some(a.clone()), a.clone(), 8, 0)),
    ];
    for (k, after) in cases {
        let before = mul(a.clone(), int(k));
        assert_eq!(
            check_lea_identity(&before, &after, &f),
            Ok(()),
            "*{k} site shape"
        );
        // const on the left admits identically.
        let before = mul(int(k), a.clone());
        assert_eq!(check_lea_identity(&before, &after, &f), Ok(()), "{k}*x");
    }
}

#[test]
fn c1_mul3_trapping_pure_atom_admits_call_atom_denies() {
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    // *3 duplicates the atom in the after form (count 1 -> 2). A
    // pure trapping atom (a/b) admits: int-typed atoms carry no
    // effects to duplicate, and the trap fires at the first
    // evaluation either way.
    let atom = bin(BinOp::Div, var(sa), var(sb));
    let before = mul(atom.clone(), int(3));
    let after = lea(Some(atom.clone()), atom, 2, 0);
    assert_eq!(check_lea_identity(&before, &after, &f), Ok(()), "*3 trapping pure");
    // A Call atom is never int-typed: OperandType deny (the site
    // would otherwise evaluate the call twice for *3).
    let call = SirExpr::Call {
        func_name: "g".into(),
        args: vec![var(sa)],
    };
    let before = mul(call.clone(), int(3));
    let after = lea(Some(call.clone()), call, 2, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::OperandType),
        "*3 call atom"
    );
    // *2 with a Call atom also denies at the checker (int_typed);
    // sites never claim it.
    let call = SirExpr::Call {
        func_name: "g".into(),
        args: vec![var(sa)],
    };
    let before = mul(call.clone(), int(2));
    let after = lea(None, call, 2, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::OperandType),
        "*2 call atom"
    );
}

#[test]
fn c1_sub_lea_cancels_admit_and_deny() {
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let (a, b) = (var(sa), var(sb));
    // (a + b) - b -> a over a Lea: b count 2 -> 0 decreases, Var
    // atom is droppable: admit.
    let before = sub(lea(Some(a.clone()), b.clone(), 1, 0), b.clone());
    assert_eq!(check_lea_identity(&before, &a, &f), Ok(()), "cancel b (Var)");
    // - a -> b: a count 2 -> 0, Var droppable: admit.
    let before = sub(lea(Some(a.clone()), b.clone(), 1, 0), a.clone());
    assert_eq!(check_lea_identity(&before, &b, &f), Ok(()), "cancel a (Var)");
    // Trapping cancelled atom (a/b): count decreases and the atom
    // is not droppable -> PatternMismatch deny. This is the live
    // site hole the gate closes (site pre-filter
    // is_side_effect_free admits Div operands).
    let t = bin(BinOp::Div, var(sa), var(sb));
    let before = sub(lea(Some(a.clone()), t.clone(), 1, 0), t.clone());
    assert_eq!(
        check_lea_identity(&before, &a, &f),
        Err(LeaDeny::PatternMismatch),
        "cancel trapping b"
    );
    let before = sub(lea(Some(t.clone()), b.clone(), 1, 0), t.clone());
    assert_eq!(
        check_lea_identity(&before, &b, &f),
        Err(LeaDeny::PatternMismatch),
        "cancel trapping a"
    );
}

#[test]
fn c1_add_fusion_shapes_admit() {
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let (a, b) = (var(sa), var(sb));
    // Lea(None, idx, s, d) + base -> Lea(Some(base), idx, s, d)
    for scale in [1u8, 2, 4, 8] {
        let before = add(lea(None, a.clone(), scale, 7), b.clone());
        let after = lea(Some(b.clone()), a.clone(), scale, 7);
        assert_eq!(check_lea_identity(&before, &after, &f), Ok(()), "fusion B scale {scale}");
        // symmetric: base + Lea(None, ...)
        let before = add(b.clone(), lea(None, a.clone(), scale, 7));
        assert_eq!(check_lea_identity(&before, &after, &f), Ok(()), "fusion C scale {scale}");
    }
    // Lea(None, idx, s, d) + c -> disp fold
    let before = add(lea(None, a.clone(), 2, 5), int(3));
    assert_eq!(check_lea_identity(&before, &lea(None, a.clone(), 2, 8), &f), Ok(()));
    // Lea(Some(b), idx, s, d) + c -> disp fold
    let before = add(lea(Some(b.clone()), a.clone(), 4, 7), int(3));
    assert_eq!(
        check_lea_identity(&before, &lea(Some(b.clone()), a.clone(), 4, 10), &f),
        Ok(())
    );
    // x + c -> Lea(None, x, 1, c)
    let before = add(a.clone(), int(5));
    assert_eq!(check_lea_identity(&before, &lea(None, a.clone(), 1, 5), &f), Ok(()));
    // x - c -> Lea(None, x, 1, -c)
    let before = sub(a.clone(), int(5));
    assert_eq!(check_lea_identity(&before, &lea(None, a.clone(), 1, -5), &f), Ok(()));
    // (-x) * 3 normalizes through Unary Neg (checker generality).
    let neg = SirExpr::Unary { op: UnaryOp::Neg, expr: Box::new(a.clone()) };
    let before = mul(neg.clone(), int(3));
    let after = lea(
        Some(SirExpr::Unary { op: UnaryOp::Neg, expr: Box::new(a.clone()) }),
        neg,
        2,
        0,
    );
    assert_eq!(check_lea_identity(&before, &after, &f), Ok(()), "neg atom *3");
}

#[test]
fn c1_disp_overflow_denied() {
    // Coordinator pin: implied disp past i32 denies. The after
    // node field is i32, so the overflowing pair is expressible
    // only as a form mismatch under i64 normalization (checker
    // re-derives the sites' try_from for ALL forms).
    let f = func();
    let a = var(slot(&f, "a"));
    let before = add(lea(None, a.clone(), 1, i32::MAX), int(1));
    let after_clamped = lea(None, a.clone(), 1, i32::MAX);
    assert_eq!(
        check_lea_identity(&before, &after_clamped, &f),
        Err(LeaDeny::PatternMismatch),
        "disp MAX+1 vs clamped MAX"
    );
    let after_wrapped = lea(None, a.clone(), 1, i32::MIN);
    assert_eq!(
        check_lea_identity(&before, &after_wrapped, &f),
        Err(LeaDeny::PatternMismatch),
        "disp MAX+1 vs wrapped MIN"
    );
    // Negative side: x + i32::MIN - 1 implied disp underflows.
    let before = add(lea(None, a.clone(), 1, i32::MIN), int(-1));
    let after = lea(None, a.clone(), 1, i32::MIN);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::PatternMismatch),
        "disp MIN-1"
    );
}

#[test]
fn c1_scale3_encoding_denied() {
    // Hardware whitelist: identity holds (forms equal) but scale
    // 3 is not emittable -> deny.
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let (a, b) = (var(sa), var(sb));
    let before = add(lea(None, a.clone(), 3, 0), b.clone());
    let after = lea(Some(b.clone()), a.clone(), 3, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::PatternMismatch),
        "scale-3 after encoding"
    );
    // scale 0 likewise.
    let after = lea(Some(b.clone()), a.clone(), 0, 0);
    let before = add(lea(None, a.clone(), 0, 0), b.clone());
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::PatternMismatch),
        "scale-0 after encoding"
    );
}

#[test]
fn c1_non_int_atoms_denied_operand() {
    let f = func();
    let (sa, sc) = (slot(&f, "a"), slot(&f, "c"));
    let a = var(sa);
    // FloatBits atom (reinterpretation hazard).
    let fb = SirExpr::FloatBits(0x3FF0_0000_0000_0000);
    let before = add(fb.clone(), a.clone());
    let after = lea(Some(fb.clone()), a.clone(), 1, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::OperandType),
        "FloatBits atom"
    );
    // Float-typed local from the frame.
    let c = var(sc);
    let before = add(c.clone(), a.clone());
    let after = lea(Some(c.clone()), a.clone(), 1, 0);
    assert_eq!(
        check_lea_identity(&before, &after, &f),
        Err(LeaDeny::OperandType),
        "float local atom"
    );
}

#[test]
fn c1_form_mismatches_denied_pattern() {
    let f = func();
    let (sa, sb) = (slot(&f, "a"), slot(&f, "b"));
    let (a, b) = (var(sa), var(sb));
    // coeff mismatch: a+a vs 4a.
    let before = add(a.clone(), a.clone());
    assert_eq!(
        check_lea_identity(&before, &lea(None, a.clone(), 4, 0), &f),
        Err(LeaDeny::PatternMismatch),
        "coeff 2 vs 4"
    );
    // wrong cancel: (a+b)-b -> b.
    let before = sub(add(a.clone(), b.clone()), b.clone());
    assert_eq!(
        check_lea_identity(&before, &b, &f),
        Err(LeaDeny::PatternMismatch),
        "wrong cancel result"
    );
    // non-Lea after with unequal forms: a+b -> a.
    let before = add(a.clone(), b.clone());
    assert_eq!(
        check_lea_identity(&before, &a, &f),
        Err(LeaDeny::PatternMismatch),
        "dropped operand, non-Lea after"
    );
    // const mismatch: x+5 -> Lea disp 6.
    let before = add(a.clone(), int(5));
    assert_eq!(
        check_lea_identity(&before, &lea(None, a.clone(), 1, 6), &f),
        Err(LeaDeny::PatternMismatch),
        "const 5 vs 6"
    );
}

#[test]
fn c1_admit_counter_algebra() {
    let f = func();
    let a = var(slot(&f, "a"));
    let good_before = add(a.clone(), a.clone());
    let good_after = lea(Some(a.clone()), a.clone(), 1, 0);
    let bad_after = lea(None, a.clone(), 3, 0); // scale whitelist
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut rep = SuperoptReport::default();
        assert!(admit_lea_identity(&good_before, &good_after, &f, policy, &mut rep));
        assert_eq!(rep.p7_admitted, 1);
        assert_eq!(rep.p7_rejected_pattern_mismatch, 0);
        assert_eq!(rep.p7_rejected_operand_type, 0);
    }
    let mut rep = SuperoptReport::default();
    assert!(!admit_lea_identity(&good_before, &bad_after, &f, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_lea_identity(&good_before, &bad_after, &f, Policy::Legacy, &mut rep));
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 1);
    // Operand class routes to its own counter.
    let fb = SirExpr::FloatBits(0x3FF0_0000_0000_0000);
    let before = add(fb.clone(), a.clone());
    let after = lea(Some(fb.clone()), a.clone(), 1, 0);
    let mut rep = SuperoptReport::default();
    assert!(!admit_lea_identity(&before, &after, &f, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_operand_type, 1);
    assert_eq!(rep.p7_rejected_pattern_mismatch, 0);
    assert_eq!(rep.p7_admitted, 0);
}
