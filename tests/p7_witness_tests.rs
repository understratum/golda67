//! P7 start: witness checker whitelist + function capsules.
//! Every whitelisted rule has a positive witness; negative witnesses cover
//! pattern mismatch, operand class, dropped effects/traps, and unknown rules
//! (unknown policy = deny). Capsule tests cover accept, mismatch, invalid
//! SIR, signature drift, missing function, empty cases and inconclusive cases.
#![forbid(unsafe_code)]
use golda::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, Type};
use golda::reference_eval::Value;
use golda::stdlib::StdFn;
use golda::span::Span;
use golda::trust::{check_function_capsule, check_rewrite_witness, CapsuleCase, CapsuleDeny,
                   CapsuleVerdict, FunctionCapsuleWitness, RewriteRule, RewriteWitness, WitnessDeny,
                   WitnessVerdict};

fn func() -> SirFunc {
    // f(a: int, b: bool, c: float) -> int ; slots 0,1,2 (+ param temporaries)
    golda::compile_to_sir_with_tier(
        "pure fn f(a: int, b: bool, c: float) -> int { return a }\nfn main() -> int { return f(1, true, 1.5) }",
        golda::ast::OptTier::O0,
    ).unwrap().funcs.into_iter().find(|f| f.name == "f").unwrap()
}
fn slot(f: &SirFunc, name: &str) -> usize {
    f.locals.iter().position(|l| l.name == name).expect("local exists")
}

fn int_local() -> SirExpr { SirExpr::Var(0) }
fn bool_local() -> SirExpr { SirExpr::Var(1) }
fn float_local() -> SirExpr { SirExpr::Var(2) }
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
}
fn wit(rule: RewriteRule, before: SirExpr, after: SirExpr) -> RewriteWitness {
    RewriteWitness { rule: rule.name().to_string(), before, after }
}
fn accept(rule: RewriteRule, before: SirExpr, after: SirExpr) {
    assert_eq!(check_rewrite_witness(&wit(rule, before, after), &func()), WitnessVerdict::Accept, "{rule:?}");
}
fn deny(rule_name: &str, before: SirExpr, after: SirExpr, want: WitnessDeny) {
    let w = RewriteWitness { rule: rule_name.to_string(), before, after };
    assert_eq!(check_rewrite_witness(&w, &func()), WitnessVerdict::Deny(want), "{rule_name}");
}

#[test]
fn p7_whitelist_positive_witnesses_accept() {
    accept(RewriteRule::AddZeroRight, bin(BinOp::Add, int_local(), SirExpr::Int(0)), int_local());
    accept(RewriteRule::AddZeroLeft, bin(BinOp::Add, SirExpr::Int(0), int_local()), int_local());
    accept(RewriteRule::SubZeroRight, bin(BinOp::Sub, int_local(), SirExpr::Int(0)), int_local());
    accept(RewriteRule::MulOneRight, bin(BinOp::Mul, int_local(), SirExpr::Int(1)), int_local());
    accept(RewriteRule::MulOneLeft, bin(BinOp::Mul, SirExpr::Int(1), int_local()), int_local());
    accept(RewriteRule::MulZeroRight, bin(BinOp::Mul, bin(BinOp::Add, int_local(), SirExpr::Int(3)), SirExpr::Int(0)), SirExpr::Int(0));
    accept(RewriteRule::MulZeroLeft, bin(BinOp::Mul, SirExpr::Int(0), int_local()), SirExpr::Int(0));
    accept(RewriteRule::BitXorSelfZero, bin(BinOp::BitXor, int_local(), int_local()), SirExpr::Int(0));
    accept(RewriteRule::AndTrueRight, bin(BinOp::And, bool_local(), SirExpr::Bool(true)), bool_local());
    accept(RewriteRule::OrFalseRight, bin(BinOp::Or, bool_local(), SirExpr::Bool(false)), bool_local());
    // S2 kept-once identities.
    accept(RewriteRule::XorZeroRight, bin(BinOp::BitXor, int_local(), SirExpr::Int(0)), int_local());
    accept(RewriteRule::XorZeroLeft, bin(BinOp::BitXor, SirExpr::Int(0), int_local()), int_local());
    accept(RewriteRule::OrZeroRight, bin(BinOp::BitOr, int_local(), SirExpr::Int(0)), int_local());
    accept(RewriteRule::AndAllOnesRight, bin(BinOp::BitAnd, int_local(), SirExpr::Int(-1)), int_local());
    accept(RewriteRule::DivOneRight, bin(BinOp::Div, int_local(), SirExpr::Int(1)), int_local());
    accept(RewriteRule::MulNegOneRight, bin(BinOp::Mul, int_local(), SirExpr::Int(-1)), SirExpr::Unary { op: golda::ast::UnaryOp::Neg, expr: Box::new(int_local()) });
    accept(RewriteRule::MulNegOneLeft, bin(BinOp::Mul, SirExpr::Int(-1), int_local()), SirExpr::Unary { op: golda::ast::UnaryOp::Neg, expr: Box::new(int_local()) });
    accept(RewriteRule::MulPow2Shift, bin(BinOp::Mul, int_local(), SirExpr::Int(16)), bin(BinOp::Shl, int_local(), SirExpr::Int(4)));
    accept(RewriteRule::MulPow2Shift, bin(BinOp::Mul, SirExpr::Int(8), int_local()), bin(BinOp::Shl, int_local(), SirExpr::Int(3)));
    // S3 dropped/self identities.
    accept(RewriteRule::AndZeroRight, bin(BinOp::BitAnd, int_local(), SirExpr::Int(0)), SirExpr::Int(0));
    accept(RewriteRule::AndSelf, bin(BinOp::BitAnd, int_local(), int_local()), int_local());
    accept(RewriteRule::OrSelf, bin(BinOp::BitOr, int_local(), int_local()), int_local());
    accept(RewriteRule::SubSelfZero, bin(BinOp::Sub, int_local(), int_local()), SirExpr::Int(0));
    accept(RewriteRule::RemOneRight, bin(BinOp::Rem, int_local(), SirExpr::Int(1)), SirExpr::Int(0));
    accept(RewriteRule::RemNegOneRight, bin(BinOp::Rem, SirExpr::Int(5), SirExpr::Int(-1)), SirExpr::Int(0));
    // S4 cancellations / absorption (b2 != a so shapes are unambiguous).
    let b2 = bin(BinOp::Add, int_local(), SirExpr::Int(1));
    accept(RewriteRule::AddCancelSubRight, bin(BinOp::Add, bin(BinOp::Sub, int_local(), b2.clone()), b2.clone()), int_local());
    accept(RewriteRule::SubCancelAddRight, bin(BinOp::Sub, bin(BinOp::Add, int_local(), b2.clone()), b2.clone()), int_local());
    accept(RewriteRule::SubCancelAddLeft, bin(BinOp::Sub, bin(BinOp::Add, int_local(), b2.clone()), int_local()), b2.clone());
    accept(RewriteRule::XorCancelRight, bin(BinOp::BitXor, bin(BinOp::BitXor, int_local(), b2.clone()), b2.clone()), int_local());
    accept(RewriteRule::XorCancelLeft, bin(BinOp::BitXor, bin(BinOp::BitXor, int_local(), b2.clone()), int_local()), b2.clone());
    accept(RewriteRule::OrAbsorption,
        bin(BinOp::BitOr, bin(BinOp::BitAnd, int_local(), b2.clone()), bin(BinOp::BitAnd, int_local(), SirExpr::Unary { op: golda::ast::UnaryOp::BitNot, expr: Box::new(b2.clone()) })),
        int_local());
    accept(RewriteRule::OrAbsorption,
        bin(BinOp::BitOr, bin(BinOp::BitAnd, int_local(), b2.clone()), SirExpr::AndNot(Box::new(b2.clone()), Box::new(int_local()))),
        int_local());
    // S5 const_fold (checker re-evaluates the literal fold).
    accept(RewriteRule::ConstFold, bin(BinOp::Add, SirExpr::Int(2), SirExpr::Int(3)), SirExpr::Int(5));
    accept(RewriteRule::ConstFold, bin(BinOp::Div, SirExpr::Int(10), SirExpr::Int(3)), SirExpr::Int(3));
    accept(RewriteRule::ConstFold, bin(BinOp::Rem, SirExpr::Int(10), SirExpr::Int(3)), SirExpr::Int(1));
    accept(RewriteRule::ConstFold, bin(BinOp::Shl, SirExpr::Int(1), SirExpr::Int(4)), SirExpr::Int(16));
    accept(RewriteRule::ConstFold, bin(BinOp::Eq, SirExpr::Int(2), SirExpr::Int(2)), SirExpr::Bool(true));
    accept(RewriteRule::ConstFold, bin(BinOp::SafeDiv, SirExpr::Int(10), SirExpr::Int(0)), SirExpr::Int(0));
    accept(RewriteRule::ConstFold, bin(BinOp::Mul, SirExpr::Int(i64::MIN), SirExpr::Int(-1)), SirExpr::Int(i64::MIN));
}

#[test]
fn p7_negative_witness_pattern_mismatch_per_rule_shape() {
    // Wrong `after` for additive identity.
    deny("add_zero_right", bin(BinOp::Add, int_local(), SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    // Wrong literal (1 is not the additive identity).
    deny("add_zero_right", bin(BinOp::Add, int_local(), SirExpr::Int(1)), int_local(), WitnessDeny::PatternMismatch);
    // Wrong operator for the named rule.
    deny("sub_zero_right", bin(BinOp::Add, int_local(), SirExpr::Int(0)), int_local(), WitnessDeny::PatternMismatch);
    deny("mul_one_right", bin(BinOp::Mul, int_local(), SirExpr::Int(0)), int_local(), WitnessDeny::PatternMismatch);
    // MulZero must produce the literal 0, not keep the operand.
    deny("mul_zero_right", bin(BinOp::Mul, int_local(), SirExpr::Int(0)), int_local(), WitnessDeny::PatternMismatch);
    // BitXorSelf requires structurally identical sides.
    deny("bitxor_self_zero", bin(BinOp::BitXor, int_local(), SirExpr::Var(3)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    // Bool identities require the exact literal side.
    deny("and_true_right", bin(BinOp::And, bool_local(), SirExpr::Bool(false)), bool_local(), WitnessDeny::PatternMismatch);
    deny("or_false_right", bin(BinOp::Or, bool_local(), SirExpr::Bool(true)), bool_local(), WitnessDeny::PatternMismatch);
}

#[test]
fn p7_negative_witness_operand_type_per_rule_class() {
    // Float operand can never justify an integer identity (mul by zero on
    // inf/NaN is not zero; integer algebra does not transfer to FP).
    deny("mul_zero_right", bin(BinOp::Mul, float_local(), SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::OperandType);
    deny("add_zero_right", bin(BinOp::Add, float_local(), SirExpr::Int(0)), float_local(), WitnessDeny::OperandType);
    // Bool operand is not an int operand.
    deny("mul_one_left", bin(BinOp::Mul, SirExpr::Int(1), bool_local()), bool_local(), WitnessDeny::OperandType);
    // Int operand is not a bool operand.
    deny("and_true_right", bin(BinOp::And, int_local(), SirExpr::Bool(true)), int_local(), WitnessDeny::OperandType);
    // Out-of-frame slot: type is unproven, never assumed.
    deny("sub_zero_right", bin(BinOp::Sub, SirExpr::Var(99), SirExpr::Int(0)), SirExpr::Var(99), WitnessDeny::OperandType);
}

#[test]
fn p7_negative_witness_dropped_effect_and_trap() {
    // Dropping a call changes observable behavior.
    let call = SirExpr::Call { func_name: "f".to_string(), args: vec![SirExpr::Int(1), SirExpr::Bool(true), SirExpr::FloatBits(1.5f64.to_bits())] };
    deny("mul_zero_right", bin(BinOp::Mul, call, SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::DroppedEffect);
    // Dropping a division drops its ZeroDivisor trap.
    let div = bin(BinOp::Div, int_local(), SirExpr::Int(0));
    deny("mul_zero_left", bin(BinOp::Mul, SirExpr::Int(0), div), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    // BitXorSelf on a trapping operand drops both evaluations.
    let div2 = bin(BinOp::Rem, int_local(), int_local());
    deny("bitxor_self_zero", bin(BinOp::BitXor, div2.clone(), div2), SirExpr::Int(0), WitnessDeny::DroppedTrap);
}

#[test]
fn p7_unknown_rule_is_denied_never_accepted() {
    for name in ["mul_zero_fast", "fp_reassociate", "", "ADD_ZERO_RIGHT", "add_zero"] {
        deny(name, bin(BinOp::Add, int_local(), SirExpr::Int(0)), int_local(), WitnessDeny::UnknownRule);
    }
    assert_eq!(RewriteRule::from_name("add_zero_right"), Some(RewriteRule::AddZeroRight));
}

// --- Function capsules ---

fn capsule_pair(baseline_src: &str, candidate_src: &str, cases: Vec<CapsuleCase>) -> FunctionCapsuleWitness {
    FunctionCapsuleWitness {
        baseline: golda::compile_to_sir_with_tier(baseline_src, golda::ast::OptTier::O0).unwrap(),
        candidate: golda::compile_to_sir_with_tier(candidate_src, golda::ast::OptTier::O0).unwrap(),
        function: "f".to_string(),
        cases,
    }
}
fn int_cases(args: &[i64]) -> Vec<CapsuleCase> {
    args.iter().map(|a| CapsuleCase { arguments: vec![Value::Int(*a)], fuel: 100_000 }).collect()
}

#[test]
fn p7_capsule_accepts_equivalent_candidate() {
    // Candidate is a different-but-equivalent formulation of the same function.
    let w = capsule_pair(
        "pure fn f(a: int) -> int { return a * 2 + 1 }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a + a + 1 }\nfn main() -> int { return f(0) }",
        int_cases(&[0, 1, -1, 41, i64::MAX, i64::MIN]),
    );
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Accept { agreed: 6 });
}

#[test]
fn p7_capsule_denies_value_mismatch() {
    let w = capsule_pair(
        "pure fn f(a: int) -> int { return a * 2 + 1 }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a * 2 + 2 }\nfn main() -> int { return f(0) }",
        int_cases(&[0, 1]),
    );
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn p7_capsule_denies_observation_mismatch_same_return() {
    // Same returned value (a[0]), different observable array write (a[1]).
    let mut w = capsule_pair(
        "fn f(a: int) -> int { let mut arr: [int; 2] = [a; 2]\narr[1] = 41\nreturn arr[0] }\nfn main() -> int { return f(7) }",
        "fn f(a: int) -> int { let mut arr: [int; 2] = [a; 2]\narr[1] = 42\nreturn arr[0] }\nfn main() -> int { return f(7) }",
        int_cases(&[7]),
    );
    let verdict = check_function_capsule(&w);
    assert_eq!(verdict, CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }), "{verdict:?}");
    w.cases.clear();
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::NoCases));
}

#[test]
fn p7_capsule_denies_signature_drift_invalid_sir_and_unknown_function() {
    // Signature drift: candidate f's return type mutated after compilation
    // (signature equality is checked before SIR validity, by design).
    let mut w = capsule_pair(
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        int_cases(&[0]),
    );
    w.candidate.funcs[0].ret_ty = Type::Bool;
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::SignatureMismatch));
    // Invalid candidate SIR (mutated after compilation) never reaches engines.
    let mut w = capsule_pair(
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        int_cases(&[3]),
    );
    w.candidate.funcs[0].body = vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];
    assert!(matches!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::InvalidSir(_))));
    // Unknown function name.
    let mut w = capsule_pair(
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        int_cases(&[3]),
    );
    w.function = "missing".to_string();
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::UnknownFunction));
    // Inconclusive: wrong argument count errors in both engines => deny.
    let mut w = capsule_pair(
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(0) }",
        vec![CapsuleCase { arguments: vec![], fuel: 10_000 }],
    );
    assert_eq!(check_function_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 0 }));
    let _ = Type::int();
}

// --- Phase 3 audit pins (scalar rules + plan §6.1 non-enabled rows) ---

#[test]
fn p7_phase3_audit_scalar_negative_pins() {
    // BitXorSelf with a call on both sides: the dropped operand carries an
    // effect (evaluated twice before, zero times after).
    let call = SirExpr::Call { func_name: "f".to_string(), args: vec![SirExpr::Int(1)] };
    deny("bitxor_self_zero", bin(BinOp::BitXor, call.clone(), call), SirExpr::Int(0), WitnessDeny::DroppedEffect);
    // MulZero with an index load dropped: potentially trapping operand.
    // int_typed(Index) is false, so the operand-type class fires before
    // the droppable trap check — still a hard Deny, never Accept.
    // (hand-built frame: slot 0 = [int; 4] array, slot 1 = int)
    let f = SirFunc {
        name: "h".to_string(), params: vec![], ret_ty: Type::int(), is_pure: false, is_async: false,
        locals: vec![
            LocalSlot { name: "arr".to_string(), qword_count: 4, ty: Type::Array(Box::new(Type::int()), 4) },
            LocalSlot { name: "x".to_string(), qword_count: 1, ty: Type::int() },
        ],
        body: vec![], span: Span::new(0, 0),
    };
    let idx = SirExpr::Index { base_slot: 0, idx: Box::new(SirExpr::Int(0)), elem_size: 8 };
    let w = wit(RewriteRule::MulZeroRight, bin(BinOp::Mul, idx, SirExpr::Int(0)), SirExpr::Int(0));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::OperandType));
    // AddZeroLeft / MulOneRight kept-operand type-class pins.
    deny("add_zero_left", bin(BinOp::Add, SirExpr::Int(0), float_local()), float_local(), WitnessDeny::OperandType);
    deny("mul_one_right", bin(BinOp::Mul, float_local(), SirExpr::Int(1)), float_local(), WitnessDeny::OperandType);
    // OrFalseRight with a non-bool kept operand mirrors the AndTrue pin.
    deny("or_false_right", bin(BinOp::Or, int_local(), SirExpr::Bool(false)), int_local(), WitnessDeny::OperandType);
}

#[test]
fn p7_phase3_plan_non_enabled_rows_are_unknown_rules() {
    // Plan §6.1 lists tail-call lowering, vectorization and closed-form
    // loops as witness examples, but no checker exists for them in this
    // slice: they must stay un-enabled (UnknownRule), never verified.
    for name in ["tail_call_lowering", "vectorization", "closed_form_loop"] {
        deny(name, bin(BinOp::Add, int_local(), SirExpr::Int(0)), int_local(), WitnessDeny::UnknownRule);
    }
}

#[test]
fn p7_s2_kept_identities_negative_witnesses() {
    // S2 variants: wrong literal, wrong `after`, wrong operand class.
    deny("xor_zero_right", bin(BinOp::BitXor, int_local(), SirExpr::Int(1)), int_local(), WitnessDeny::PatternMismatch);
    deny("xor_zero_left", bin(BinOp::BitXor, SirExpr::Int(0), int_local()), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("or_zero_right", bin(BinOp::BitOr, int_local(), SirExpr::Int(0)), bool_local(), WitnessDeny::PatternMismatch);
    deny("and_allones_right", bin(BinOp::BitAnd, int_local(), SirExpr::Int(1)), int_local(), WitnessDeny::PatternMismatch);
    deny("div_one_right", bin(BinOp::Div, int_local(), SirExpr::Int(2)), int_local(), WitnessDeny::PatternMismatch);
    deny("mul_neg_one_right", bin(BinOp::Mul, int_local(), SirExpr::Int(-1)), int_local(), WitnessDeny::PatternMismatch);
    deny("mul_neg_one_left", bin(BinOp::Mul, SirExpr::Int(-1), int_local()), SirExpr::Unary { op: golda::ast::UnaryOp::Neg, expr: Box::new(bool_local()) }, WitnessDeny::PatternMismatch);
    deny("mul_pow2_shift", bin(BinOp::Mul, int_local(), SirExpr::Int(16)), bin(BinOp::Shl, int_local(), SirExpr::Int(5)), WitnessDeny::PatternMismatch);
    deny("mul_pow2_shift", bin(BinOp::Mul, int_local(), SirExpr::Int(12)), bin(BinOp::Shl, int_local(), SirExpr::Int(2)), WitnessDeny::PatternMismatch);
    deny("xor_zero_right", bin(BinOp::BitXor, bool_local(), SirExpr::Int(0)), bool_local(), WitnessDeny::OperandType);
    deny("div_one_right", bin(BinOp::Div, float_local(), SirExpr::Int(1)), float_local(), WitnessDeny::OperandType);
    deny("mul_neg_one_right", bin(BinOp::Mul, float_local(), SirExpr::Int(-1)), SirExpr::Unary { op: golda::ast::UnaryOp::Neg, expr: Box::new(float_local()) }, WitnessDeny::OperandType);
    deny("mul_pow2_shift", bin(BinOp::Mul, bool_local(), SirExpr::Int(4)), bin(BinOp::Shl, bool_local(), SirExpr::Int(2)), WitnessDeny::OperandType);
}

#[test]
fn p7_s3_dropped_self_negative_witnesses() {
    // S3: trapping dropped operand denies DroppedTrap; rem_neg_one
    // without a MIN-excluding proof denies DroppedTrap as well.
    let div = bin(BinOp::Div, int_local(), int_local());
    deny("and_zero_right", bin(BinOp::BitAnd, div.clone(), SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    deny("and_self", bin(BinOp::BitAnd, div.clone(), div.clone()), div.clone(), WitnessDeny::DroppedTrap);
    deny("or_self", bin(BinOp::BitOr, div.clone(), div.clone()), div.clone(), WitnessDeny::DroppedTrap);
    deny("sub_self_zero", bin(BinOp::Sub, div.clone(), div.clone()), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    deny("rem_one_right", bin(BinOp::Rem, div, SirExpr::Int(1)), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    // rem_neg_one: full-range Var and the MIN literal itself are unproven.
    deny("rem_neg_one_right", bin(BinOp::Rem, int_local(), SirExpr::Int(-1)), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    deny("rem_neg_one_right", bin(BinOp::Rem, SirExpr::Int(i64::MIN), SirExpr::Int(-1)), SirExpr::Int(0), WitnessDeny::DroppedTrap);
    // Pattern discipline.
    deny("rem_neg_one_right", bin(BinOp::Rem, SirExpr::Int(5), SirExpr::Int(1)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("and_self", bin(BinOp::BitAnd, int_local(), int_local()), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("sub_self_zero", bin(BinOp::Sub, int_local(), int_local()), int_local(), WitnessDeny::PatternMismatch);
    deny("and_self", bin(BinOp::BitAnd, bool_local(), bool_local()), bool_local(), WitnessDeny::OperandType);
}

#[test]
fn p7_s4_cancellation_negative_witnesses() {
    let div = bin(BinOp::Div, int_local(), int_local());
    let b2 = bin(BinOp::Add, int_local(), SirExpr::Int(1));
    // Cancelled operand is evaluated twice then dropped: DroppedTrap.
    deny("add_cancel_sub_right", bin(BinOp::Add, bin(BinOp::Sub, int_local(), div.clone()), div.clone()), int_local(), WitnessDeny::DroppedTrap);
    deny("sub_cancel_add_right", bin(BinOp::Sub, bin(BinOp::Add, int_local(), div.clone()), div.clone()), int_local(), WitnessDeny::DroppedTrap);
    deny("sub_cancel_add_left", bin(BinOp::Sub, bin(BinOp::Add, div.clone(), int_local()), div.clone()), int_local(), WitnessDeny::DroppedTrap);
    deny("xor_cancel_right", bin(BinOp::BitXor, bin(BinOp::BitXor, int_local(), div.clone()), div.clone()), int_local(), WitnessDeny::DroppedTrap);
    deny("xor_cancel_left", bin(BinOp::BitXor, bin(BinOp::BitXor, div.clone(), int_local()), div.clone()), int_local(), WitnessDeny::DroppedTrap);
    // Absorption: trapping y (twice -> never) and trapping x (twice -> once).
    deny("or_absorption", bin(BinOp::BitOr, bin(BinOp::BitAnd, int_local(), div.clone()), bin(BinOp::BitAnd, int_local(), SirExpr::Unary { op: golda::ast::UnaryOp::BitNot, expr: Box::new(div.clone()) })), int_local(), WitnessDeny::DroppedTrap);
    deny("or_absorption", bin(BinOp::BitOr, bin(BinOp::BitAnd, div.clone(), b2.clone()), bin(BinOp::BitAnd, div.clone(), SirExpr::Unary { op: golda::ast::UnaryOp::BitNot, expr: Box::new(b2.clone()) })), div.clone(), WitnessDeny::DroppedTrap);
    // Pattern discipline: wrong kept operand, mismatched cancelled operand,
    // absorption without the complement.
    deny("add_cancel_sub_right", bin(BinOp::Add, bin(BinOp::Sub, int_local(), b2.clone()), b2.clone()), b2.clone(), WitnessDeny::PatternMismatch);
    deny("sub_cancel_add_right", bin(BinOp::Sub, bin(BinOp::Add, int_local(), b2.clone()), SirExpr::Int(9)), int_local(), WitnessDeny::PatternMismatch);
    deny("or_absorption", bin(BinOp::BitOr, bin(BinOp::BitAnd, int_local(), b2.clone()), bin(BinOp::BitAnd, int_local(), b2)), int_local(), WitnessDeny::PatternMismatch);
    // Operand class: bool y in absorption.
    deny("or_absorption", bin(BinOp::BitOr, bin(BinOp::BitAnd, int_local(), bool_local()), bin(BinOp::BitAnd, int_local(), SirExpr::Unary { op: golda::ast::UnaryOp::BitNot, expr: Box::new(bool_local()) })), int_local(), WitnessDeny::OperandType);
}

#[test]
fn p7_s5_const_fold_negative_witnesses() {
    // Wrong folded value, non-foldable shapes (divide by zero, MIN / -1),
    // and non-literal operands all deny: the checker re-evaluates.
    deny("const_fold", bin(BinOp::Add, SirExpr::Int(2), SirExpr::Int(3)), SirExpr::Int(6), WitnessDeny::PatternMismatch);
    deny("const_fold", bin(BinOp::Div, SirExpr::Int(10), SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("const_fold", bin(BinOp::Div, SirExpr::Int(i64::MIN), SirExpr::Int(-1)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("const_fold", bin(BinOp::Rem, SirExpr::Int(10), SirExpr::Int(0)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("const_fold", bin(BinOp::Mul, int_local(), SirExpr::Int(1)), int_local(), WitnessDeny::PatternMismatch);
    deny("const_fold", bin(BinOp::Shl, SirExpr::Int(1), SirExpr::Int(4)), SirExpr::Int(8), WitnessDeny::PatternMismatch);
}

#[test]
fn p7_s7_fatptr_projection_witnesses() {
    fn sc(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    let make = |p: SirExpr, l: SirExpr| sc(StdFn::FatPtrMake, vec![p, l]);
    let (p, l) = (int_local(), SirExpr::Int(4));
    // Positives: raw-ptr keeps p, len-like projections keep l.
    accept(RewriteRule::FatPtrProjection, sc(StdFn::FatPtrRawPtr, vec![make(p.clone(), l.clone())]), p.clone());
    accept(RewriteRule::FatPtrProjection, sc(StdFn::FatPtrRawLen, vec![make(p.clone(), l.clone())]), l.clone());
    accept(RewriteRule::FatPtrProjection, sc(StdFn::StrLen, vec![make(p.clone(), l.clone())]), l.clone());
    accept(RewriteRule::FatPtrProjection, sc(StdFn::SliceLen, vec![make(p.clone(), l.clone())]), l.clone());
    // Wrong kept component denies (checker re-derives from `before`).
    deny("fatptr_projection", sc(StdFn::FatPtrRawPtr, vec![make(p.clone(), l.clone())]), l.clone(), WitnessDeny::PatternMismatch);
    deny("fatptr_projection", sc(StdFn::FatPtrRawLen, vec![make(p.clone(), l.clone())]), p.clone(), WitnessDeny::PatternMismatch);
    // Non-Make inner denies.
    deny("fatptr_projection", sc(StdFn::FatPtrRawPtr, vec![p.clone()]), p.clone(), WitnessDeny::PatternMismatch);
    // Trapping dropped component denies DroppedTrap (Make evaluates both).
    let trap = bin(BinOp::Div, SirExpr::Int(10), int_local());
    deny("fatptr_projection", sc(StdFn::FatPtrRawPtr, vec![make(p.clone(), trap.clone())]), p.clone(), WitnessDeny::DroppedTrap);
    deny("fatptr_projection", sc(StdFn::SliceLen, vec![make(trap, l.clone())]), l, WitnessDeny::DroppedTrap);
    // Effectful dropped component denies DroppedEffect.
    let call = SirExpr::Call { func_name: "f".to_string(), args: vec![int_local(), SirExpr::Bool(true), float_local()] };
    deny("fatptr_projection", sc(StdFn::FatPtrRawPtr, vec![make(p.clone(), call)]), p, WitnessDeny::DroppedEffect);
}


// --- S8 / B1: unary involutions + const_unary_fold ---

#[test]
fn p7_s8_b1_unary_involution_witnesses() {
    let un = |op: golda::ast::UnaryOp, e: SirExpr| SirExpr::Unary { op, expr: Box::new(e) };
    use golda::ast::UnaryOp;
    // Positives: kept-once involutions on provably-typed locals.
    accept(RewriteRule::NegNeg, un(UnaryOp::Neg, un(UnaryOp::Neg, int_local())), int_local());
    accept(RewriteRule::BitNotBitNot, un(UnaryOp::BitNot, un(UnaryOp::BitNot, int_local())), int_local());
    accept(RewriteRule::NotNot, un(UnaryOp::Not, un(UnaryOp::Not, bool_local())), bool_local());
    // Wrong kept operand / wrong nesting / single unary: PatternMismatch.
    deny("neg_neg", un(UnaryOp::Neg, un(UnaryOp::Neg, int_local())), bool_local(), WitnessDeny::PatternMismatch);
    deny("neg_neg", un(UnaryOp::Neg, un(UnaryOp::BitNot, int_local())), int_local(), WitnessDeny::PatternMismatch);
    deny("neg_neg", un(UnaryOp::Neg, int_local()), int_local(), WitnessDeny::PatternMismatch);
    deny("not_not", un(UnaryOp::Not, int_local()), int_local(), WitnessDeny::PatternMismatch);
    deny("bitnot_bitnot", un(UnaryOp::BitNot, un(UnaryOp::Neg, int_local())), int_local(), WitnessDeny::PatternMismatch);
    // Operand class (type confusion): float under neg_neg, int under
    // not_not, bool under bitnot_bitnot -- all OperandType.
    deny("neg_neg", un(UnaryOp::Neg, un(UnaryOp::Neg, float_local())), float_local(), WitnessDeny::OperandType);
    deny("not_not", un(UnaryOp::Not, un(UnaryOp::Not, int_local())), int_local(), WitnessDeny::OperandType);
    deny("bitnot_bitnot", un(UnaryOp::BitNot, un(UnaryOp::BitNot, bool_local())), bool_local(), WitnessDeny::OperandType);
}

#[test]
fn p7_s8_b1_const_unary_fold_witnesses() {
    let un = |op: golda::ast::UnaryOp, e: SirExpr| SirExpr::Unary { op, expr: Box::new(e) };
    use golda::ast::UnaryOp;
    accept(RewriteRule::ConstUnaryFold, un(UnaryOp::Neg, SirExpr::Int(5)), SirExpr::Int(-5));
    // wrapping_neg(MIN) == MIN: the fold mirrors wrapping semantics.
    accept(RewriteRule::ConstUnaryFold, un(UnaryOp::Neg, SirExpr::Int(i64::MIN)), SirExpr::Int(i64::MIN));
    accept(RewriteRule::ConstUnaryFold, un(UnaryOp::BitNot, SirExpr::Int(0)), SirExpr::Int(-1));
    accept(RewriteRule::ConstUnaryFold, un(UnaryOp::Not, SirExpr::Bool(true)), SirExpr::Bool(false));
    // Wrong literal value, non-literal operand, op/class confusion.
    deny("const_unary_fold", un(UnaryOp::Neg, SirExpr::Int(5)), SirExpr::Int(5), WitnessDeny::PatternMismatch);
    deny("const_unary_fold", un(UnaryOp::Neg, int_local()), int_local(), WitnessDeny::PatternMismatch);
    deny("const_unary_fold", un(UnaryOp::Not, SirExpr::Int(1)), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("const_unary_fold", un(UnaryOp::BitNot, SirExpr::Bool(true)), SirExpr::Bool(false), WitnessDeny::PatternMismatch);
}

// --- S8 / B2: select collapses ---

#[test]
fn p7_s8_b2_select_witnesses() {
    let sel = |c: SirExpr, t: SirExpr, e: SirExpr| SirExpr::Select {
        cond: Box::new(c), then_val: Box::new(t), else_val: Box::new(e),
    };
    // select_const_arm: after must be exactly the taken arm.
    accept(RewriteRule::SelectConstArm, sel(SirExpr::Bool(true), int_local(), bool_local()), int_local());
    accept(RewriteRule::SelectConstArm, sel(SirExpr::Bool(false), int_local(), bool_local()), bool_local());
    deny("select_const_arm", sel(SirExpr::Bool(true), int_local(), bool_local()), bool_local(), WitnessDeny::PatternMismatch);
    deny("select_const_arm", sel(bool_local(), int_local(), bool_local()), int_local(), WitnessDeny::PatternMismatch);
    // select_same_arms positives: droppable bool conds.
    accept(RewriteRule::SelectSameArms, sel(bool_local(), int_local(), int_local()), int_local());
    accept(RewriteRule::SelectSameArms, sel(SirExpr::Bool(true), int_local(), int_local()), int_local());
    let cmp = bin(BinOp::Lt, int_local(), SirExpr::Int(3));
    accept(RewriteRule::SelectSameArms, sel(cmp, int_local(), int_local()), int_local());
    // Trapping cond ((10 / a) == 0) is bool-typed but not droppable.
    let trap_cond = bin(BinOp::Eq, bin(BinOp::Div, SirExpr::Int(10), int_local()), SirExpr::Int(0));
    deny("select_same_arms", sel(trap_cond, int_local(), int_local()), int_local(), WitnessDeny::DroppedTrap);
    // Effectful cond: DroppedEffect ahead of the type check.
    let call_cond = SirExpr::Call { func_name: "f".to_string(), args: vec![int_local(), SirExpr::Bool(true), float_local()] };
    deny("select_same_arms", sel(call_cond, int_local(), int_local()), int_local(), WitnessDeny::DroppedEffect);
    // Int-typed cond (no call): OperandType. Differing arms / wrong
    // after: PatternMismatch.
    deny("select_same_arms", sel(int_local(), int_local(), int_local()), int_local(), WitnessDeny::OperandType);
    deny("select_same_arms", sel(bool_local(), int_local(), bool_local()), int_local(), WitnessDeny::PatternMismatch);
    deny("select_same_arms", sel(bool_local(), int_local(), int_local()), bool_local(), WitnessDeny::PatternMismatch);
}

// --- S8 / B3: div/rem pow2 strength reduction ---

#[test]
fn p7_s8_b3_pow2_witnesses() {
    // Binary with a stamped lhs interval (the annotation the checker
    // re-reads; see the F1 note in trust.rs).
    let bin_iv = |op: BinOp, l: SirExpr, r: SirExpr, lo: i128| SirExpr::Binary {
        op, lhs: Box::new(l), rhs: Box::new(r),
        lhs_iv: Interval { lo, hi: 100, non_zero: false },
        rhs_iv: Interval::full_i64(),
    };
    // Positives: pow2 divisor, stamped lo >= 0, exact after form.
    accept(RewriteRule::DivPow2Shift, bin_iv(BinOp::Div, int_local(), SirExpr::Int(4), 0), bin(BinOp::Shr, int_local(), SirExpr::Int(2)));
    accept(RewriteRule::RemPow2Mask, bin_iv(BinOp::Rem, int_local(), SirExpr::Int(8), 0), bin(BinOp::BitAnd, int_local(), SirExpr::Int(7)));
    // F1 trust boundary, pinned honestly: the annotation is data. An
    // unrefined slot with a stamped lo >= 0 interval admits -- the
    // checker trusts the stamp; stamper soundness is audited and
    // pinned at pipeline level (wrapped-negative dividend below).
    // Unproven range (lo < 0) denies OperandType even with the exact
    // after form -- the silent-divergence case ((-7)/2=-3 vs >>1=-4).
    deny("div_pow2_shift", bin_iv(BinOp::Div, int_local(), SirExpr::Int(4), -1), bin(BinOp::Shr, int_local(), SirExpr::Int(2)), WitnessDeny::OperandType);
    deny("div_pow2_shift", bin(BinOp::Div, int_local(), SirExpr::Int(4)), bin(BinOp::Shr, int_local(), SirExpr::Int(2)), WitnessDeny::OperandType);
    deny("rem_pow2_mask", bin_iv(BinOp::Rem, int_local(), SirExpr::Int(8), -1), bin(BinOp::BitAnd, int_local(), SirExpr::Int(7)), WitnessDeny::OperandType);
    // Non-int lhs class denies OperandType under a valid stamp.
    deny("div_pow2_shift", bin_iv(BinOp::Div, float_local(), SirExpr::Int(4), 0), bin(BinOp::Shr, float_local(), SirExpr::Int(2)), WitnessDeny::OperandType);
    // Shape: wrong shift/mask, non-pow2 or unit/negative divisors
    // (unit is div_one_right's form), wrong after-op all deny.
    deny("div_pow2_shift", bin_iv(BinOp::Div, int_local(), SirExpr::Int(4), 0), bin(BinOp::Shr, int_local(), SirExpr::Int(1)), WitnessDeny::PatternMismatch);
    deny("rem_pow2_mask", bin_iv(BinOp::Rem, int_local(), SirExpr::Int(8), 0), bin(BinOp::BitAnd, int_local(), SirExpr::Int(3)), WitnessDeny::PatternMismatch);
    deny("div_pow2_shift", bin_iv(BinOp::Div, int_local(), SirExpr::Int(3), 0), bin(BinOp::Shr, int_local(), SirExpr::Int(1)), WitnessDeny::PatternMismatch);
    deny("div_pow2_shift", bin_iv(BinOp::Div, int_local(), SirExpr::Int(1), 0), bin(BinOp::Shr, int_local(), SirExpr::Int(0)), WitnessDeny::PatternMismatch);
    deny("rem_pow2_mask", bin_iv(BinOp::Rem, int_local(), SirExpr::Int(-4), 0), bin(BinOp::BitAnd, int_local(), SirExpr::Int(-5)), WitnessDeny::PatternMismatch);
    deny("div_pow2_shift", bin_iv(BinOp::Div, int_local(), SirExpr::Int(4), 0), bin(BinOp::BitAnd, int_local(), SirExpr::Int(3)), WitnessDeny::PatternMismatch);
}

// --- S8 / B4: BMI idioms (andn / blsi / blsr) ---

#[test]
fn p7_s8_b4_bmi_witnesses() {
    let un = |op: golda::ast::UnaryOp, e: SirExpr| SirExpr::Unary { op, expr: Box::new(e) };
    use golda::ast::UnaryOp;
    let andnot = |a: SirExpr, b: SirExpr| SirExpr::AndNot(Box::new(a), Box::new(b));
    // andn positives (both spellings; operands kept once).
    accept(RewriteRule::AndnLeft, bin(BinOp::BitAnd, un(UnaryOp::BitNot, int_local()), SirExpr::Int(5)), andnot(int_local(), SirExpr::Int(5)));
    accept(RewriteRule::AndnRight, bin(BinOp::BitAnd, SirExpr::Int(5), un(UnaryOp::BitNot, int_local())), andnot(int_local(), SirExpr::Int(5)));
    // Swapped AndNot args / wrong-side rule spelling deny (match
    // order mirrors the site: left BitNot is the left rule's form).
    deny("andn_left", bin(BinOp::BitAnd, un(UnaryOp::BitNot, int_local()), SirExpr::Int(5)), andnot(SirExpr::Int(5), int_local()), WitnessDeny::PatternMismatch);
    deny("andn_left", bin(BinOp::BitAnd, SirExpr::Int(5), un(UnaryOp::BitNot, int_local())), andnot(int_local(), SirExpr::Int(5)), WitnessDeny::PatternMismatch);
    deny("andn_right", bin(BinOp::BitAnd, un(UnaryOp::BitNot, int_local()), SirExpr::Int(5)), andnot(int_local(), SirExpr::Int(5)), WitnessDeny::PatternMismatch);
    // Float under the BitNot denies OperandType (kept-both type proof).
    deny("andn_left", bin(BinOp::BitAnd, un(UnaryOp::BitNot, float_local()), int_local()), andnot(float_local(), int_local()), WitnessDeny::OperandType);
    // blsi positives and shape negatives.
    let blsi = |x: SirExpr| SirExpr::Blsi(Box::new(x));
    let blsr = |x: SirExpr| SirExpr::Blsr(Box::new(x));
    accept(RewriteRule::Blsi, bin(BinOp::BitAnd, int_local(), un(UnaryOp::Neg, int_local())), blsi(int_local()));
    accept(RewriteRule::Blsr, bin(BinOp::BitAnd, int_local(), bin(BinOp::Sub, int_local(), SirExpr::Int(1))), blsr(int_local()));
    let lea_m1 = SirExpr::Lea { base: None, index: Box::new(int_local()), scale: 1, disp: -1 };
    accept(RewriteRule::Blsr, bin(BinOp::BitAnd, int_local(), lea_m1), blsr(int_local()));
    deny("blsi", bin(BinOp::BitAnd, int_local(), un(UnaryOp::Neg, int_local())), int_local(), WitnessDeny::PatternMismatch);
    deny("blsr", bin(BinOp::BitAnd, int_local(), bin(BinOp::Sub, int_local(), SirExpr::Int(2))), blsr(int_local()), WitnessDeny::PatternMismatch);
    let lea_s2 = SirExpr::Lea { base: None, index: Box::new(int_local()), scale: 2, disp: -1 };
    deny("blsr", bin(BinOp::BitAnd, int_local(), lea_s2), blsr(int_local()), WitnessDeny::PatternMismatch);
    // Twice-evaluated trapping x: second evaluation dropped -> trap deny.
    let trap = bin(BinOp::Div, SirExpr::Int(10), int_local());
    deny("blsi", bin(BinOp::BitAnd, trap.clone(), un(UnaryOp::Neg, trap)), blsi(bin(BinOp::Div, SirExpr::Int(10), int_local())), WitnessDeny::DroppedTrap);
    // Effectful x: DroppedEffect ahead of the type check.
    let call = SirExpr::Call { func_name: "f".to_string(), args: vec![int_local(), SirExpr::Bool(true), float_local()] };
    deny("blsr", bin(BinOp::BitAnd, call.clone(), bin(BinOp::Sub, call.clone(), SirExpr::Int(1))), blsr(call), WitnessDeny::DroppedEffect);
    // Float x under blsi: OperandType.
    deny("blsi", bin(BinOp::BitAnd, float_local(), un(UnaryOp::Neg, float_local())), blsi(float_local()), WitnessDeny::OperandType);
}

// --- S8 / B5: MulHi64/UMulHi64 const_fold extension ---

#[test]
fn p7_s8_b5_mulhi_const_fold_witnesses() {
    fn sc(func: StdFn, a: i64, b: i64) -> SirExpr {
        SirExpr::StdCall { func, args: vec![SirExpr::Int(a), SirExpr::Int(b)] }
    }
    // Signed hi word recomputed via i128: (MAX*MAX)>>64 = 2^62-1,
    // (MIN*MIN)>>64 = 2^62, (-1*MAX)>>64 = -1 (arithmetic shift).
    accept(RewriteRule::ConstFold, sc(StdFn::MulHi64, i64::MAX, i64::MAX), SirExpr::Int(4611686018427387903));
    accept(RewriteRule::ConstFold, sc(StdFn::MulHi64, i64::MIN, i64::MIN), SirExpr::Int(4611686018427387904));
    accept(RewriteRule::ConstFold, sc(StdFn::MulHi64, -1, i64::MAX), SirExpr::Int(-1));
    accept(RewriteRule::ConstFold, sc(StdFn::MulHi64, -1, -1), SirExpr::Int(0));
    // Unsigned hi word via u128: (2^64-1)^2 >> 64 = 2^64-2 -> -2 as i64.
    accept(RewriteRule::ConstFold, sc(StdFn::UMulHi64, -1, -1), SirExpr::Int(-2));
    accept(RewriteRule::ConstFold, sc(StdFn::UMulHi64, i64::MAX, i64::MAX), SirExpr::Int(4611686018427387903));
    // Signed/unsigned conflation denies -- the (-1, -1) pair separates
    // the two hi words (0 signed vs -2 unsigned).
    deny("const_fold", sc(StdFn::UMulHi64, -1, -1), SirExpr::Int(0), WitnessDeny::PatternMismatch);
    deny("const_fold", sc(StdFn::MulHi64, -1, -1), SirExpr::Int(-2), WitnessDeny::PatternMismatch);
    // Off-by-one hi word and non-literal argument deny.
    deny("const_fold", sc(StdFn::MulHi64, i64::MAX, i64::MAX), SirExpr::Int(4611686018427387904), WitnessDeny::PatternMismatch);
    let nonlit = SirExpr::StdCall { func: StdFn::MulHi64, args: vec![int_local(), SirExpr::Int(2)] };
    deny("const_fold", nonlit, SirExpr::Int(0), WitnessDeny::PatternMismatch);
}

// --- S8 / B6: add reassociation (codegen prep) ---

#[test]
fn p7_s8_b6_add_reassociate_witnesses() {
    let a = int_local(); // slot 0 (acc)
    let i1 = SirExpr::Int(1);
    let i2 = SirExpr::Int(2);
    let i3 = SirExpr::Int(3);
    // Positives: (acc + x) + y -> acc + (x + y), deeper spines, and
    // the innermost-Var-on-the-right spelling the site extracts.
    accept(RewriteRule::AddReassociateRight,
        bin(BinOp::Add, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i1.clone(), i2.clone())));
    accept(RewriteRule::AddReassociateRight,
        bin(BinOp::Add, bin(BinOp::Add, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()), i3.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, bin(BinOp::Add, i1.clone(), i2.clone()), i3.clone())));
    accept(RewriteRule::AddReassociateRight,
        bin(BinOp::Add, bin(BinOp::Add, i1.clone(), a.clone()), i2.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i1.clone(), i2.clone())));
    // Rest mismatch (operand-swapped flattening) denies.
    deny("add_reassociate_right",
        bin(BinOp::Add, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i2.clone(), i1.clone())), WitnessDeny::PatternMismatch);
    // Reassociation across a non-Add node has no acc strip.
    deny("add_reassociate_right",
        bin(BinOp::Mul, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i1.clone(), i2.clone())), WitnessDeny::PatternMismatch);
    // No-op witness (already flattened) denies.
    deny("add_reassociate_right",
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i1.clone(), i2.clone())),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, i1.clone(), i2.clone())), WitnessDeny::PatternMismatch);
    // After lhs not the accumulator Var denies.
    deny("add_reassociate_right",
        bin(BinOp::Add, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()),
        bin(BinOp::Add, bin(BinOp::Add, a.clone(), i1.clone()), i2.clone()), WitnessDeny::PatternMismatch);
    // Aliasing: the rest reads the accumulator slot -- denied
    // fail-closed (slot-aliasing adversarial).
    deny("add_reassociate_right",
        bin(BinOp::Add, bin(BinOp::Add, a.clone(), a.clone()), i1.clone()),
        bin(BinOp::Add, a.clone(), bin(BinOp::Add, a.clone(), i1.clone())), WitnessDeny::PatternMismatch);
    // Float accumulator denies OperandType.
    let fl = float_local();
    deny("add_reassociate_right",
        bin(BinOp::Add, bin(BinOp::Add, fl.clone(), i1.clone()), i2.clone()),
        bin(BinOp::Add, fl.clone(), bin(BinOp::Add, i1.clone(), i2.clone())), WitnessDeny::OperandType);
}
