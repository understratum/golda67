//! P7 integration slice tests (case 2, phase d): pure admit_* gates,
// the superopt Mul-zero pipeline hook, and the Phase E certified
//! backstop. Policy default is Legacy; Certified is explicit opt-in.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, OptTier, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::Value;
use golda::trust::{
    admit_capsule, admit_rewrite, check_function_capsule, validate_translation_equivalence_with_policy,
    CapsuleCase, CapsuleDeny, CapsuleVerdict, FunctionCapsuleWitness, Policy, RewriteWitness,
};

fn frame() -> SirFunc {
    let p = golda::compile_to_sir_with_tier(
        "pure fn f(a: int, b: int) -> int { return a }\nfn main() -> int { return f(1, 2) }",
        OptTier::O0,
    )
    .unwrap();
    p.funcs.into_iter().find(|f| f.name == "f").unwrap()
}

fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}

fn wit(rule: &str, before: SirExpr, after: SirExpr) -> RewriteWitness {
    RewriteWitness { rule: rule.to_string(), before, after }
}

#[test]
fn p7_admit_rewrite_pure_gate_by_policy() {
    let f = frame();
    let (a, b) = (SirExpr::Var(0), SirExpr::Var(1));
    // Accept: x + 0 -> x on an int local.
    let ok = wit("add_zero_right", bin(BinOp::Add, a.clone(), SirExpr::Int(0)), a.clone());
    let mut rep = SuperoptReport::default();
    assert!(admit_rewrite(&ok, &f, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_admitted, 1);
    assert_eq!(rep.p7_rejected_dropped_trap, 0);
    // Deny (DroppedTrap): (a / b) * 0 -> 0 drops a potentially trapping Div.
    let div = bin(BinOp::Div, a.clone(), b.clone());
    let bad = wit("mul_zero_right", bin(BinOp::Mul, div, SirExpr::Int(0)), SirExpr::Int(0));
    let mut rep = SuperoptReport::default();
    assert!(!admit_rewrite(&bad, &f, Policy::Certified, &mut rep), "Certified must reject");
    assert_eq!(rep.p7_rejected_dropped_trap, 1);
    assert_eq!(rep.p7_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_rewrite(&bad, &f, Policy::Legacy, &mut rep), "Legacy admits with record");
    assert_eq!(rep.p7_rejected_dropped_trap, 1);
    assert_eq!(rep.p7_admitted, 1);
    // Deny (UnknownRule): plan rows without a checker never admit under Certified.
    let unk = wit("tail_call_lowering", bin(BinOp::Add, a.clone(), SirExpr::Int(0)), a.clone());
    let mut rep = SuperoptReport::default();
    assert!(!admit_rewrite(&unk, &f, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_rejected_unknown_rule, 1);
}

#[test]
fn p7_admit_capsule_fuel_starved_case_blocks_certified_only() {
    // Real checker output: identical baseline/candidate, one fuel-starved
    // case (mid-loop exhaustion) -> CaseInconclusive, never Accept.
    let src = "fn f(n: int) -> int { let mut t = 0\nlet mut i = 0\nwhile i < n { t = t + i\ni = i + 1 }\nreturn t }\nfn main() -> int { return f(0) }";
    let prog = golda::compile_to_sir_with_tier(src, OptTier::O0).unwrap();
    let w = FunctionCapsuleWitness {
        baseline: prog.clone(),
        candidate: prog,
        function: "f".to_string(),
        cases: vec![CapsuleCase { arguments: vec![Value::Int(1000)], fuel: 10 }],
    };
    let verdict = check_function_capsule(&w);
    assert_eq!(verdict, CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 0 }));
    let mut rep = SuperoptReport::default();
    assert!(!admit_capsule(&verdict, Policy::Certified, &mut rep));
    assert_eq!(rep.p7_capsule_rejected, 1);
    assert_eq!(rep.p7_capsule_admitted, 0);
    let mut rep = SuperoptReport::default();
    assert!(admit_capsule(&verdict, Policy::Legacy, &mut rep));
    assert_eq!(rep.p7_capsule_rejected, 1);
    assert_eq!(rep.p7_capsule_admitted, 1);
}

fn expr_contains(e: &SirExpr, pred: &dyn Fn(&SirExpr) -> bool) -> bool {
    if pred(e) {
        return true;
    }
    match e {
        SirExpr::Binary { lhs, rhs, .. } => expr_contains(lhs, pred) || expr_contains(rhs, pred),
        SirExpr::Unary { expr, .. } => expr_contains(expr, pred),
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => args.iter().any(|a| expr_contains(a, pred)),
        SirExpr::Select { cond, then_val, else_val } =>
            expr_contains(cond, pred) || expr_contains(then_val, pred) || expr_contains(else_val, pred),
        _ => false,
    }
}

fn func_contains(f: &SirFunc, pred: &dyn Fn(&SirExpr) -> bool) -> bool {
    f.body.iter().any(|s| match s {
        SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => expr_contains(init, pred),
        SirStmt::Return(Some(e)) => expr_contains(e, pred),
        _ => false,
    })
}

fn has_div(f: &SirFunc) -> bool {
    func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. }))
}

#[test]
fn p7_pipeline_mul_zero_trapping_operand_gated_by_policy() {
    // (a / b) * 0 -> 0: the superopt pass's is_side_effect_free guard admits
    // the trapping Div operand; the P7 checker denies it (DroppedTrap).
    // Legacy: rewrite applied + deny recorded. Certified: Div preserved.
    let src = "fn f(a: int, b: int[1..100]) -> int { return (a / b) * 0 }\nfn main() -> int { return f(10, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy must apply the rewrite: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1, "deny recorded under Legacy");
    assert_eq!(legacy.report.p7_admitted, 1, "rewrite applied under Legacy");
    assert_eq!(legacy.report.p7_policy, Policy::Legacy);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified must keep the trapping Div: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0, "no hook admission under Certified on deny");
    assert_eq!(cert.report.p7_policy, Policy::Certified);
}

#[test]
fn p7_pipeline_mul_zero_pure_operand_admits_under_certified() {
    // Droppable int operand: checker accepts, Certified applies the rewrite.
    let src = "fn f(a: int) -> int { return (a + 1) * 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    let collapsed = func_contains(cf, &|e| matches!(e, SirExpr::Int(0)))
        && !func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. }));
    assert!(collapsed, "Certified must apply the accepted rewrite: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);
}

#[test]
fn p7_pipeline_mul_zero_effectful_operand_never_dropped() {
    // The pass's own is_side_effect_free guard blocks Call operands under
    // BOTH policies today (hook not consulted); pin that neither policy
    // silently drops the call. (Checker would also deny DroppedEffect.)
    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) * 0 }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|x| x.name == "f").unwrap();
        assert!(func_contains(f, &|e| matches!(e, SirExpr::Call { .. })),
            "{policy:?} must keep the call: {:?}", f.body);
    }
}

#[test]
fn p7_phase_e_inconclusive_fails_only_under_certified() {
    // main() never finishes within the 50k bounded check: both engines
    // exhaust -> Inconclusive. Legacy keeps Ok(0); Certified fails.
    let src = "fn main() -> int { let mut i = 0\nwhile i >= 0 { i = i + 1 }\nreturn i }";
    let p = golda::compile_to_sir_with_tier(src, OptTier::O0).unwrap();
    assert_eq!(validate_translation_equivalence_with_policy(&p, &p, Policy::Legacy).unwrap(), 0);
    assert!(validate_translation_equivalence_with_policy(&p, &p, Policy::Certified).is_err());
    // Pipeline level at O3: Certified fails the build (E0904 backstop),
    // Legacy compiles.
    let ok = golda::compile_source_with_options_policy(
        src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O3, None, Policy::Legacy);
    assert!(ok.is_ok(), "Legacy O3 build must proceed: {:?}", ok.err().map(|d| d.code));
    let bad = golda::compile_source_with_options_policy(
        src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O3, None, Policy::Certified);
    match bad {
        Err(diag) => assert_eq!(diag.code, "E0904"),
        Ok(_) => panic!("Certified O3 build must fail on inconclusive backstop"),
    }
}

#[test]
fn p7_validate_with_policy_mismatch_fails_under_both() {
    let a = golda::compile_to_sir_with_tier("fn main() -> int { return 1 }", OptTier::O0).unwrap();
    let b = golda::compile_to_sir_with_tier("fn main() -> int { return 2 }", OptTier::O0).unwrap();
    assert!(validate_translation_equivalence_with_policy(&a, &b, Policy::Legacy).is_err());
    assert!(validate_translation_equivalence_with_policy(&a, &b, Policy::Certified).is_err());
    assert_eq!(validate_translation_equivalence_with_policy(&a, &a, Policy::Certified).unwrap(), 1);
}
