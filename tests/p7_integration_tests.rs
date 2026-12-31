//! P7 integration slice tests (case 2, phase d): pure admit_* gates,
// the superopt Mul-zero pipeline hook, and the Phase E certified
//! backstop. Policy default is Legacy; Certified is explicit opt-in.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, OptTier, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::Value;
use golda::trust::{
    admit_capsule, admit_rewrite, check_function_capsule, validate_translation_capsule_with_policy,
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
    assert_eq!(cert.report.p7_admitted, 2);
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
    // Dual-engine capsule Phase E (phase 2 of the hook expansion):
    // both engines exhaust fuel -> CaseInconclusive.
    let mut rep = SuperoptReport::default();
    assert_eq!(validate_translation_capsule_with_policy(&p, &p, Policy::Legacy, &mut rep).unwrap(), 0);
    assert_eq!(rep.p7_capsule_rejected, 1, "inconclusive capsule deny recorded");
    assert_eq!(rep.p7_capsule_admitted, 1, "Legacy admits with record");
    let mut rep = SuperoptReport::default();
    assert!(validate_translation_capsule_with_policy(&p, &p, Policy::Certified, &mut rep).is_err());
    assert_eq!(rep.p7_capsule_rejected, 1);
    assert_eq!(rep.p7_capsule_admitted, 0, "Certified does not admit an inconclusive capsule");
    // Pipeline-level counters (phase 3): the O3-only backstop records the
    // capsule verdict in the program report under Legacy.
    let legacy_o3 = golda::compile_to_sir_with_tier_policy(src, OptTier::O3, Policy::Legacy).unwrap();
    assert_eq!(legacy_o3.report.p7_capsule_rejected, 1);
    assert_eq!(legacy_o3.report.p7_capsule_admitted, 1);
    assert_eq!(legacy_o3.report.alive2_validated_rewrites, 0, "inconclusive validates nothing");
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
    let mut rep = SuperoptReport::default();
    assert!(validate_translation_capsule_with_policy(&a, &b, Policy::Legacy, &mut rep).is_err());
    let mut rep = SuperoptReport::default();
    assert!(validate_translation_capsule_with_policy(&a, &b, Policy::Certified, &mut rep).is_err());
    let mut rep = SuperoptReport::default();
    assert_eq!(validate_translation_capsule_with_policy(&a, &a, Policy::Certified, &mut rep).unwrap(), 1);
    assert_eq!(rep.p7_capsule_admitted, 1);
}

// --- Phase 1 hooks: statement-rule sites through admit_* ---

fn body_debug(f: &SirFunc) -> String {
    format!("{:?}", f.body)
}

#[test]
fn p7_pipeline_dead_store_overwrite_trapping_value_gated_by_policy() {
    // Adjacent `a[1] = 10 / x; a[1] = 7`: the DSE pass guard
    // (is_side_effect_free) admits the trapping Div as the dropped
    // first value; the dead_store_overwrite checker denies it
    // (DroppedTrap). Legacy: store dropped + deny recorded.
    // Certified: first store preserved (Div and both IndexAssigns stay).
    let src = "fn f(x: int[1..100]) -> int { let mut a: [int; 4] = [0; 4]\na[1] = 10 / x\na[1] = 7\nreturn a[1] }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(lf).contains("op: Div"), "Legacy must drop the trapping first store: {:?}", lf.body);
    assert_eq!(legacy.report.dse_eliminations, 1);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1, "rewrite applied under Legacy with record");

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Div"), "Certified must keep the trapping first store: {:?}", cf.body);
    assert_eq!(body_debug(cf).matches("IndexAssign").count(), 2, "both stores preserved under Certified");
    assert_eq!(cert.report.dse_eliminations, 0, "no dead-store elimination under Certified on deny");
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_dead_store_overwrite_pure_value_admits_under_certified() {
    // Droppable first value (`x + 1`): checker accepts, Certified applies.
    let src = "fn f(x: int) -> int { let mut a: [int; 4] = [0; 4]\na[1] = x + 1\na[1] = 7\nreturn a[1] }\nfn main() -> int { return f(2) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.dse_eliminations, 1, "Certified applies the accepted overwrite elimination");
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);
}

#[test]
fn p7_pipeline_bce_trapping_fallback_gated_by_policy() {
    // `get_or(a, i, 10 / x)` in a fully-proven loop: SCEV proves the
    // index in range and wants the zero-check upgrade, but dropping the
    // SafeGetOr fallback drops a trapping Div -- the
    // bounds_check_elimination checker denies it (DroppedTrap).
    // Legacy: eliminated + recorded. Certified: checked form kept.
    let src = "fn f(x: int[1..100]) -> int { let a: [int; 4] = [1, 2, 3, 4]\nlet mut s = 0\nfor i in 0..4 { s = s + get_or(a, i, 10 / x) }\nreturn s }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(lf).contains("SafeGetOr"), "Legacy must eliminate the bounds check: {:?}", lf.body);
    assert_eq!(legacy.report.scev_bounds_proven, 1);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    // S20 pin delta: +1 -- BCE admit-with-record (1) plus one
    // full_array_reduction admission: after the Legacy BCE
    // turns get_or into an Index load, the loop is the exact
    // serial reduction shape and canonicalizes. Probe-measured
    // (O2 Legacy admitted=2, rej_dt=1, scev=1; Certified
    // admitted=0 unchanged below -- BCE denied, no load form,
    // no canonicalization).
    assert_eq!(legacy.report.p7_admitted, 2);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("SafeGetOr"), "Certified must keep the checked SafeGetOr: {:?}", cf.body);
    assert!(body_debug(cf).contains("op: Div"), "trapping fallback preserved under Certified");
    assert_eq!(cert.report.scev_bounds_proven, 0, "no SCEV bounds elimination under Certified on deny");
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_bce_loop_index_admits_under_certified() {
    // Droppable fallback (0) and a checker-provable loop index: the
    // bounds_check_elimination checker accepts, Certified eliminates.
    let src = "fn main() -> int { let a: [int; 4] = [1, 2, 3, 4]\nlet mut s = 0\nfor i in 0..4 { s = s + get_or(a, i, 0) }\nreturn s }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let mf = cert.funcs.iter().find(|f| f.name == "main").unwrap();
    assert!(!body_debug(mf).contains("SafeGetOr"), "Certified must apply the accepted BCE: {:?}", mf.body);
    assert_eq!(cert.report.scev_bounds_proven, 1);
    // S20 pin delta: +1 -- BCE accept (1) plus one
    // full_array_reduction admission on the resulting exact
    // serial reduction (probe-measured O2 Certified
    // admitted=2, scev=1, rejected counters unchanged).
    assert_eq!(cert.report.p7_admitted, 2);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);
}

#[test]
fn p7_pipeline_dead_local_store_trapping_rhs_gated_by_policy() {
    // Scalar Assign overwrite `t = 10 / x; t = 7` (generalized
    // dead_local_store site in run_dse_block): the pass guard admits
    // the trapping Div as the dropped first RHS; the checker denies
    // DroppedTrap. Legacy eliminates + records; Certified preserves
    // the first store (observable: no dse elimination at the site).
    let src = "fn f(x: int[1..100]) -> int { let mut t = 0\nt = 10 / x\nt = 7\nreturn t }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.dse_eliminations, 1, "Legacy eliminates the dead first assign");
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    // Three admissions: dead_local_store (the overwrite) + one S7-gated
    // site on the remaining pair (`let t = 0; t = 7` collapse /
    // dead_unread prune), now recorded since S7 + one S16 C14
    // single-use forward admission (the collapsed `t` let forwarding
    // into `return t`; previously counted only in dce_eliminations).
    assert_eq!(legacy.report.p7_admitted, 3);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.dse_eliminations, 0, "Certified preserves the trapping first assign");
    // Composition under Certified: `let t = 0; t = 10/x` collapses
    // (let_assign_collapse admits, init droppable) -> admitted=1;
    // the overwrite drop denies DroppedTrap at dead_local_store, and
    // the prune loop re-consults the now-trapping collapsed pair in
    // its remaining iterations (rej_dt = 1 + 2). The Div survives.
    assert_eq!(cert.report.p7_rejected_dropped_trap, 3);
    assert_eq!(cert.report.p7_admitted, 1);
}

#[test]
fn p7_pipeline_dead_local_store_pure_rhs_admits_under_certified() {
    // Droppable first RHS (`x + 1`): generalized checker accepts the
    // Assign-first form, Certified applies the elimination.
    let src = "fn f(x: int) -> int { let mut t = 0\nt = x + 1\nt = 7\nreturn t }\nfn main() -> int { return f(2) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.dse_eliminations, 1);
    // dead_local_store admits the overwrite drop; the adjacent
    // `let t = 0; t = 7` pair then collapses under the S7
    // let_assign_collapse gate (recorded since S7); S16 adds one
    // C14 single-use forward admission on the same pair (the `t`
    // let forwarding into `return t`).
    assert_eq!(cert.report.p7_admitted, 3);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);
    assert_eq!(cert.report.p7_rejected_pattern_mismatch, 0);
}

#[test]
fn p7_pipeline_load_forwarding_fail_closed_without_provenance() {
    // Phase 2 (hook expansion): GVN store-forward substitutions carry
    // recorded store provenance; the generic expr-level path has no
    // statement context, so under Certified it never substitutes
    // (fail-closed). Legacy keeps the generic forwarding.
    // Cross-block: store in the outer block, load in an If branch.
    let cross = "fn f(x: int) -> int { let mut a: [int; 4] = [0; 4]\na[1] = x\nif x > 0 { return a[1] }\nreturn 0 }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(cross, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.memory_ssa_forwards, 1, "Legacy generic forwarding unchanged");
    let cert = golda::compile_to_sir_with_tier_policy(cross, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.memory_ssa_forwards, 0, "Certified: no substitution without stmt-level provenance");
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("Index { base_slot"), "load reads from memory under Certified: {:?}", cf.body);

    // Straight-line whole-expr load: the generic path is blocked under
    // Certified, but phase 3's stmt-level interception substitutes it
    // through the witness gate (see the interception test below).
    let straight = "fn f(x: int) -> int { let mut a: [int; 4] = [0; 4]\na[1] = x\nlet y = a[1]\nreturn y }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(straight, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.memory_ssa_forwards, 1);
    let cert = golda::compile_to_sir_with_tier_policy(straight, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.memory_ssa_forwards, 1, "phase-3 interception substitutes under Certified");
    // S17 pin delta: +1 admissible GVN fire on this shape (the
    // `let r = buf_read` twin below and an equivalent scalar GVN
    // fire admitted via the new windowed gate); probe-measured:
    // Legacy admitted=3, Certified admitted=2 (1 phase-3
    // load_forwarding + 1 S17 gvn_available/copy_alias admission),
    // memory_ssa_forwards unchanged at 1. Verdicts and
    // rejected-counters unchanged — F4/gvn gating did not alter
    // any admit/deny decision on previously pinned programs.
    assert_eq!(cert.report.p7_admitted, 2, "load_forwarding + S17 GVN witnesses admitted");

    // BufRead twin: no checker shape exists, so the generic path is its
    // only route -- fail-closed under Certified (value from memory).
    let buf = "fn f(x: int) -> int { let b = alloc_buf(4)\nbuf_write(b, 0, x)\nlet r = buf_read(b, 0, 0)\nfree_buf(b)\nreturn r }\nfn main() -> int { return f(2) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(buf, OptTier::O1, policy).unwrap();
        assert_eq!(p.report.memory_ssa_forwards, 0, "{policy:?}: BufRead twin never substitutes here");
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(body_debug(f).contains("BufRead"), "{policy:?}: BufRead load preserved");
    }
}

#[test]
fn p7_pipeline_load_forwarding_interception_adversarial_int_store() {
    // Phase 3: a whole-expr load with same-block provenance builds a
    // load_forwarding StmtWitness. A non-Var stored value (Int 7 --
    // cheap-forwardable for GVN, but the checker requires Var) denies
    // PatternMismatch: Certified keeps the load (value from memory),
    // Legacy substitutes with the deny recorded.
    let src = "fn f(x: int) -> int { let mut a: [int; 4] = [0; 4]\na[1] = 7\nlet y = a[1]\nreturn y + x }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.memory_ssa_forwards, 1, "Legacy substitutes with deny recorded");
    assert_eq!(legacy.report.p7_rejected_pattern_mismatch, 1);
    // +1 over the pre-S16 pin: after the Legacy substitution `y`
    // holds the constant 7, and the S16 C14 gate admits forwarding
    // that single-use let into `return y + x` (under Certified the
    // load is preserved, no C14 candidate exists, admitted stays 0).
    assert_eq!(legacy.report.p7_admitted, 2);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.memory_ssa_forwards, 0, "Certified: witness deny blocks the substitution");
    assert_eq!(cert.report.p7_rejected_pattern_mismatch, 1);
    assert_eq!(cert.report.p7_admitted, 0);
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("init: Index"), "load reads from memory under Certified: {:?}", cf.body);
}

#[test]
fn p7_pipeline_dead_store_overwrite_field_trapping_value_gated_by_policy() {
    // Generalized dead_store_overwrite (FieldAssign form): adjacent
    // `p.x = 10 / d; p.x = 7`. The DSE pass guard admits the trapping
    // Div as the dropped first value; the checker denies DroppedTrap
    // (field identity carried by the witness stmts). Legacy drops the
    // first store + records; Certified preserves both stores + Div.
    let src = "struct P {x:int,y:int}\nfn f(d: int[1..100]) -> int { let mut p = P::{x:0,y:0}\np.x = 10 / d\np.x = 7\nreturn p.x + p.y }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(body_debug(lf).matches("FieldAssign").count(), 1, "Legacy drops the first field store: {:?}", lf.body);
    assert_eq!(legacy.report.dse_eliminations, 1);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(body_debug(cf).matches("FieldAssign").count(), 2, "Certified preserves both field stores: {:?}", cf.body);
    assert!(body_debug(cf).contains("op: Div"), "trapping first field value preserved");
    assert_eq!(cert.report.dse_eliminations, 0);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_dead_store_overwrite_field_pure_value_admits_under_certified() {
    // Droppable first field value: generalized checker accepts,
    // Certified applies the elimination.
    let src = "struct P {x:int,y:int}\nfn f(d: int) -> int { let mut p = P::{x:0,y:0}\np.x = d + 1\np.x = 7\nreturn p.x + p.y }\nfn main() -> int { return f(2) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(body_debug(cf).matches("FieldAssign").count(), 1, "Certified applies the accepted field overwrite");
    assert_eq!(cert.report.dse_eliminations, 1);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);
}

#[test]
fn p7_pipeline_add_zero_right_gated_by_policy() {
    // Class A (superopt_binary Add arm): x + 0 -> x. Kept-operand rule;
    // the checker requires a provably int-typed operand in frame. A Call
    // operand denies OperandType: Legacy applies + records, Certified
    // refuses the add_zero rewrite (a later LEA normalization may still
    // shape the kept expression; the p7 counters are the gate record).
    let src = "fn f(a: int) -> int { return a + 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Certified applies accepted add_zero_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) + 0 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(lf, &|e| matches!(e, SirExpr::Call { .. })), "Legacy keeps the call: {:?}", lf.body);
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Legacy drops +0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(cert.report.p7_admitted, 1, "Certified must refuse denied add_zero_right");
    // rej_ot == 2: the add_zero deny plus the C1 LEA disp-synth
    // attempt on the same kept expression (Call atom denies
    // OperandType there too); the only admission is g's x+1 synth.
    assert_eq!(cert.report.p7_rejected_operand_type, 2);
    // C1: the LEA disp-synth that used to shape the kept
    // expression (Lea(None, g(a), 1, 0)) now denies OperandType on
    // the Call atom, so the Certified body keeps the plain Add.
    assert!(!body_debug(cf).contains("Lea"), "add_zero denied and LEA shaping denied (C1): {:?}", cf.body);
}

#[test]
fn p7_pipeline_add_zero_left_gated_by_policy() {
    // Class A: 0 + x -> x (mirror of add_zero_right).
    let src = "fn f(a: int) -> int { return 0 + a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Certified applies accepted add_zero_left: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return 0 + g(a) }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Legacy drops 0+: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Certified keeps 0 + g(a): {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_sub_zero_right_gated_by_policy() {
    // Class A: x - 0 -> x (mirror of add_zero_right).
    let src = "fn f(a: int) -> int { return a - 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified applies accepted sub_zero_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) - 0 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Legacy drops -0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(cert.report.p7_admitted, 1, "Certified must refuse denied sub_zero_right");
    // rej_ot == 2: sub_zero deny + C1 LEA Sub-disp attempt on the
    // kept expression (Call atom, OperandType).
    assert_eq!(cert.report.p7_rejected_operand_type, 2);
    // C1: LEA Sub-disp shaping of the kept expression denies
    // OperandType on the Call atom (see add_zero_right twin).
    assert!(!body_debug(cf).contains("Lea"), "sub_zero denied and LEA shaping denied (C1): {:?}", cf.body);
}

#[test]
fn p7_pipeline_mul_one_right_gated_by_policy() {
    // Class A: x * 1 -> x (Mul arm, const on right). Adversarial Call
    // operand denies OperandType; the pow2-shift fallthrough (S2, gated)
    // denies the same operand again before the Mul is kept as-is.
    let src = "fn f(a: int) -> int { return a * 1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified applies accepted mul_one_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) * 1 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(lf, &|e| matches!(e, SirExpr::Call { .. })), "Legacy keeps the call: {:?}", lf.body);
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Legacy drops *1: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(cert.report.p7_admitted, 1, "Certified must refuse denied mul_one_right");
    // Two OperandType denies: mul_one_right, then the pow2-shift fallthrough
    // (k == 1 -> x << 0, gated in S2) on the same Call operand.
    assert_eq!(cert.report.p7_rejected_operand_type, 2);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified keeps g(a) * 1: {:?}", cf.body);
}

#[test]
fn p7_pipeline_mul_one_left_gated_by_policy() {
    // Class A: 1 * x -> x (Mul arm, const on left; same site as right).
    let src = "fn f(a: int) -> int { return 1 * a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified applies accepted mul_one_left: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return 1 * g(a) }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Legacy drops 1*: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(cert.report.p7_admitted, 1, "Certified must refuse denied mul_one_left");
    // Two OperandType denies: mul_one_left, then the pow2-shift fallthrough
    // (k == 1 -> x << 0, gated in S2) on the same Call operand.
    assert_eq!(cert.report.p7_rejected_operand_type, 2);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified keeps 1 * g(a): {:?}", cf.body);
}

#[test]
fn p7_pipeline_bitxor_self_zero_gated_by_policy() {
    // Class A: x ^ x -> 0. Dropped-operand rule: the pass's
    // is_side_effect_free guard admits trapping Div operands; the
    // checker denies DroppedTrap. Call operands never reach the hook
    // (pass guard blocks under both policies; neither call is dropped).
    let src = "fn f(a: int) -> int { return a ^ a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Int(0))), "Certified applies accepted bitxor_self_zero: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "BitXor gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) ^ (10 / d) }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy folds trapping x^x to 0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves both trapping Div operands: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified keeps the BitXor: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) ^ g(a) }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "both calls preserved under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "hook not consulted for effectful operand under {policy:?}");
        assert_eq!(p.report.p7_rejected_dropped_trap, 0);
    }
}

// ---- S2: kept-once int identities (new checker variants) ----

#[test]
fn p7_pipeline_xor_zero_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a ^ 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified applies xor_zero_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) ^ 0 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Legacy drops ^0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified keeps g(a) ^ 0: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_xor_zero_left_gated_by_policy() {
    let src = "fn f(a: int) -> int { return 0 ^ a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified applies xor_zero_left: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return 0 ^ g(a) }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Legacy drops 0^: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified keeps 0 ^ g(a): {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_or_zero_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a | 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified applies or_zero_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) | 0 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Legacy drops |0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified keeps g(a) | 0: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_and_allones_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a & -1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Certified applies and_allones_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) & -1 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Legacy drops &-1: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Certified keeps g(a) & -1: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_div_one_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a / 1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. })), "Certified applies div_one_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) / 1 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. })), "Legacy drops /1: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. })), "Certified keeps g(a) / 1: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_mul_neg_one_right_gated_by_policy() {
    // x * -1 -> -x (wrapping on both sides; sound also at i64::MIN).
    let src = "fn f(a: int) -> int { return a * -1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Neg"), "Certified applies mul_neg_one_right: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Mul gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) * -1 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("op: Neg"), "Legacy rewrites to Neg: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified keeps g(a) * -1: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_mul_neg_one_left_gated_by_policy() {
    let src = "fn f(a: int) -> int { return -1 * a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Neg"), "Certified applies mul_neg_one_left: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Mul gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return -1 * g(a) }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("op: Neg"), "Legacy rewrites to Neg: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified keeps -1 * g(a): {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

#[test]
fn p7_pipeline_mul_pow2_shift_gated_by_policy() {
    // x * 16 -> x << 4 (catch-all pow2 arm; 2/3/4/5/8/9 go to LEA instead).
    let src = "fn f(a: int) -> int { return a * 16 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Shl, .. })), "Certified applies mul_pow2_shift: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Mul gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);

    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) * 16 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Shl, .. })), "Legacy shifts: {:?}", lf.body);
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Mul, .. })), "Certified keeps g(a) * 16: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
}

// ---- S3: dropped/self identities ----

#[test]
fn p7_pipeline_and_zero_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a & 0 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Int(0))), "Certified applies and_zero_right: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "BitAnd gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) & 0 }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy folds trapping x&0 to 0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping Div: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Certified keeps the BitAnd: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_and_self_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a & a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Certified applies and_self: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) & (10 / d) }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(lf), "Legacy keeps one Div evaluation: {:?}", lf.body);
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Legacy drops second evaluation: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "Certified keeps both evaluations: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_or_self_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a | a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified applies or_self: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) | (10 / d) }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Legacy drops second evaluation: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified keeps both evaluations: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_sub_self_zero_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a - a }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Int(0))), "Certified applies sub_self_zero: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Sub gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) - (10 / d) }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy folds trapping x-x to 0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves both Div operands: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified keeps the Sub: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_rem_one_right_gated_by_policy() {
    let src = "fn f(a: int) -> int { return a % 1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Int(0))), "Certified applies rem_one_right: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Rem gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(d: int[1..100]) -> int { return (10 / d) % 1 }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy folds trapping x%1 to 0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping Div: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Certified keeps the Rem: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_rem_neg_one_right_gated_by_policy() {
    // x % -1 -> 0 needs a MIN-excluding proof (checked_rem overflows at
    // i64::MIN). The frontend already demands such a proof (E0105); the
    // checker re-derives it from the frame: a refined Var slot admits, a
    // compound operand (no frame proof) denies DroppedTrap fail-closed.
    let src = "fn f(a: int[-5..5]) -> int { return a % -1 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Certified applies rem_neg_one_right on refined operand: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(a: int[-5..5]) -> int { return (a + 1) % -1 }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Legacy folds x%-1 to 0: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 2);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Certified keeps (a+1) % -1 (no frame proof): {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 1);
}

// ---- S4: cancellations / absorption ----

#[test]
fn p7_pipeline_add_cancel_sub_right_gated_by_policy() {
    let src = "fn f(a: int, b: int) -> int { return (a - b) + b }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Certified applies add_cancel_sub_right: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Sub gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(a: int, d: int[1..100]) -> int { return (a - (10 / d)) + (10 / d) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy cancels the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping cancelled operand: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Certified keeps the outer Add: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_sub_cancel_add_right_gated_by_policy() {
    let src = "fn f(a: int, b: int) -> int { return (a + b) - b }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified applies sub_cancel_add_right: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Add gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(a: int, d: int[1..100]) -> int { return (a + (10 / d)) - (10 / d) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy cancels the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping cancelled operand: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified keeps the outer Sub: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_sub_cancel_add_left_gated_by_policy() {
    let src = "fn f(a: int, b: int) -> int { return (a + b) - a }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified applies sub_cancel_add_left: {:?}", cf.body);
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, .. })), "Add gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(x: int, d: int[1..100]) -> int { return ((10 / d) + x) - (10 / d) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy cancels the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping cancelled operand: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })), "Certified keeps the outer Sub: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_xor_cancel_right_gated_by_policy() {
    let src = "fn f(a: int, b: int) -> int { return (a ^ b) ^ b }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified applies xor_cancel_right: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(x: int, d: int[1..100]) -> int { return (x ^ (10 / d)) ^ (10 / d) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy cancels the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping cancelled operand: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified keeps the outer BitXor: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_xor_cancel_left_gated_by_policy() {
    let src = "fn f(a: int, b: int) -> int { return (a ^ b) ^ a }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified applies xor_cancel_left: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(x: int, d: int[1..100]) -> int { return ((10 / d) ^ x) ^ (10 / d) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy cancels the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping cancelled operand: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitXor, .. })), "Certified keeps the outer BitXor: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_or_absorption_gated_by_policy() {
    // Both spellings: (x & y) | (x & ~y) and (x & y) | (~y & x) (AndNot).
    // Since S8/B4 the inner (~y & x) / (x & ~y) also passes the gated
    // andn_right/andn_left sites, so each admission below counts the
    // inner BMI rewrite plus the absorption itself (admitted == 2
    // where the absorption admits; the trapping case counts the
    // kept-both andn admission, the absorption deny still records).
    let src = "fn f(a: int, b: int) -> int { return (a & b) | (a & ~b) }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified applies or_absorption: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 2);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(a: int, b: int) -> int { return (a & b) | (~b & a) }\nfn main() -> int { return f(3, 1) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified applies or_absorption (AndNot spelling): {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 2);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(x: int, d: int[1..100]) -> int { return (x & (10 / d)) | (x & ~(10 / d)) }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_div(lf), "Legacy absorbs the trapping operand: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 2);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_div(cf), "Certified preserves the trapping y: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitOr, .. })), "Certified keeps the BitOr: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    // The kept-both andn rewrite still admits (Div evaluated once,
    // trap preserved); only the absorption is denied.
    assert_eq!(cert.report.p7_admitted, 1);
}

#[test]
fn p7_pipeline_const_fold_literal_programs_agree_by_policy() {
    // Literal pairs are folded before superopt_binary runs (earlier
    // passes), so the gated const_fold site is currently unreachable
    // from source programs; pin that both policies still produce the
    // folded literal. The checker form itself (re-evaluation,
    // divergence denies) is pinned at witness level in
    // p7_witness_tests (p7_s5_const_fold_negative_witnesses).
    // Since S7 the folded `let x = 42` is pruned by the newly gated
    // dead_unread_store site after forwarding substitutes it into the
    // return -- that single admission is dead_unread_store's, not
    // const_fold's (the literal already folded upstream).
    let src = "fn f() -> int { let x = 6 * 7; return x }\nfn main() -> int { return f() }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(body_debug(f).contains("Int(42)"), "literal folded under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "only the S7 dead_unread_store pruning admitted under {policy:?}");
    }
}

// ---- S6: statement-level superopt sites ----

#[test]
fn p7_pipeline_self_assign_elimination_admits_by_policy() {
    // x = x after a real write reaches the site (plain let-init shapes are
    // copy-propagated away earlier). Exact-shape witness: admits under
    // both policies; deny side is checker-pinned (site construction is
    // exact by its matches! guard), so no pipeline adversarial exists.
    let src = "fn f(a: int) -> int { let mut x = a; x = a + 1; x = x; return x }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(!body_debug(f).contains("Assign"), "self-assign eliminated under {policy:?}: {:?}", f.body);
        // self_assign_elimination + the S7-gated let_assign_collapse
        // of the adjacent `let x = a; x = a + 1` pair.
        assert_eq!(p.report.p7_admitted, 3, "self_assign_elimination (+collapse) admitted under {policy:?}");
        assert_eq!(p.report.algebraic_rewrites, 1);
    }
}

#[test]
fn p7_pipeline_const_branch_elimination_by_policy() {
    // Literal condition: taken branch spliced, admitted under Certified.
    let src = "fn f(a: int) -> int { if true { return a + 1 } else { return a + 2 } }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(cf).contains("If"), "constant branch spliced under Certified: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 3);
    assert_eq!(cert.report.algebraic_rewrites, 1);

    let src = "fn f(a: int) -> int { if false { return a + 1 } else { return a + 2 } }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(cf).contains("If"), "constant branch spliced under Certified: {:?}", cf.body);
    assert!(body_debug(cf).contains("disp: 2"), "else branch taken: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 3);

    // Non-literal condition (multi-statement branches so branchless-select
    // cannot fire): the If survives under both policies, gate untouched.
    let src = "fn f(c: bool, a: int) -> int { let mut x = 0; if c { x = a; x = x + 1 } else { x = a; x = x + 2 }; return x }\nfn main() -> int { return f(true, 3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(body_debug(f).contains("If"), "non-constant branch kept under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 2, "no stmt rule consulted under {policy:?} (only the two C1 LEA disp-synth admissions in the branch bodies)");
    }
}

#[test]
fn p7_pipeline_branchless_select_assign_gated_by_policy() {
    let src = "fn f(c: bool, a: int, b: int) -> int { let mut x = 0; if c { x = a } else { x = b }; return x }\nfn main() -> int { return f(true, 3, 4) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("Select"), "Certified applies branchless_select: {:?}", cf.body);
    assert!(!body_debug(cf).contains("If"), "branch gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.branchless_selects, 1);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(c: bool, d: int[1..100]) -> int { let mut x = 0; if c { x = 10 / d } else { x = 1 }; return x }\nfn main() -> int { return f(true, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("Select"), "Legacy synthesizes cmov: {:?}", lf.body);
    assert_eq!(legacy.report.branchless_selects, 1);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("If"), "Certified keeps the branch: {:?}", cf.body);
    assert!(body_debug(cf).contains("op: Div"), "trapping arm preserved: {:?}", cf.body);
    assert_eq!(cert.report.branchless_selects, 0);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_branchless_select_return_gated_by_policy() {
    let src = "fn f(c: bool, a: int, b: int) -> int { if c { return a } else { return b } }\nfn main() -> int { return f(true, 3, 4) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("Select"), "Certified applies branchless_select (return): {:?}", cf.body);
    assert!(!body_debug(cf).contains("If"), "branch gone under Certified: {:?}", cf.body);
    assert_eq!(cert.report.branchless_selects, 1);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 0);

    let src = "fn f(c: bool, d: int[1..100]) -> int { if c { return 10 / d } else { return 1 } }\nfn main() -> int { return f(true, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("Select"), "Legacy synthesizes cmov: {:?}", lf.body);
    assert_eq!(legacy.report.branchless_selects, 1);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("If"), "Certified keeps the branch: {:?}", cf.body);
    assert!(body_debug(cf).contains("op: Div"), "trapping arm preserved: {:?}", cf.body);
    assert_eq!(cert.report.branchless_selects, 0);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

// ---- S7: ssa_opt sites (dead stores / collapse / FatPtr) ----

#[test]
fn p7_pipeline_dead_unread_store_branch_gated_by_policy() {
    // Dead let with a trapping initializer inside a branch: Legacy
    // prunes it, Certified keeps it (dce counts drop to zero).
    let src = "fn f(c: bool, d: int[1..100]) -> int { let mut x = 0; if c { let t = 10 / d; x = 1 } else { x = 2 }; return x }\nfn main() -> int { return f(true, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(lf).contains("op: Div"), "Legacy prunes the dead trapping let: {:?}", lf.body);
    assert!(legacy.report.dce_eliminations >= 1, "Legacy dce fired");
    assert!(legacy.report.p7_admitted >= 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Div"), "Certified keeps the trapping let: {:?}", cf.body);
    assert_eq!(cert.report.dce_eliminations, 0, "no dead-store elimination under Certified");
    assert_eq!(cert.report.p7_admitted, 0);
    assert!(cert.report.p7_rejected_dropped_trap >= 1);

    // Pure dead let: both policies reach the same body.
    let src = "fn f(c: bool, a: int) -> int { let mut x = 0; if c { let t = a + 1; x = 1 } else { x = 2 }; return x }\nfn main() -> int { return f(true, 3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(body_debug(lf), body_debug(cf), "pure dead let: identical bodies");
    assert!(cert.report.p7_admitted >= 1, "dead_unread_store admitted under Certified");
}

#[test]
fn p7_pipeline_let_assign_collapse_branch_gated_by_policy() {
    // `let mut y = 10/d; y = 7` inside a branch: Legacy collapses
    // (dropping the trapping initializer), Certified keeps both.
    let src = "fn f(c: bool, d: int[1..100]) -> int { let mut x = 0; if c { let mut y = 10 / d; y = 7; x = y } else { x = 1 }; return x }\nfn main() -> int { return f(true, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("Select"), "Legacy collapses + branchless: {:?}", lf.body);
    assert!(!body_debug(lf).contains("op: Div"), "trapping init collapsed away: {:?}", lf.body);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Div"), "Certified keeps the trapping initializer: {:?}", cf.body);

    // Pure initializer: identical bodies under both policies.
    let src = "fn f(c: bool, a: int) -> int { let mut x = 0; if c { let mut y = a; y = a + 1; x = y } else { x = 1 }; return x }\nfn main() -> int { return f(true, 3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(body_debug(lf), body_debug(cf), "pure collapse: identical bodies");
    assert!(body_debug(cf).contains("Select"), "branchless form reached: {:?}", cf.body);
}

#[test]
fn p7_pipeline_dse_trailing_dead_store_gated_by_policy() {
    // Block-local trailing assignment whose slot is read earlier in
    // the function: the site's block-local test passes, but the
    // function-wide checker denies under Certified.
    let src = "fn f(c: bool, a: int, d: int[1..100]) -> int { let mut r = 0; if c { let mut y = a; let z = y + 1; y = 10 / d; r = z } else { r = 1 }; return r }\nfn main() -> int { return f(true, 3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(lf).contains("op: Div"), "Legacy drops the trailing trapping assign: {:?}", lf.body);
    assert!(legacy.report.dse_eliminations >= 1, "Legacy dse fired");

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(cf).contains("op: Div"), "Certified keeps the trailing assign: {:?}", cf.body);
    assert_eq!(cert.report.dse_eliminations, 0, "trailing dead store gated off");
}

#[test]
fn p7_pipeline_fatptr_projection_unreachable_from_source() {
    // `SliceLen(SliceFromBuf(...))` never forms FatPtrMake(...) in
    // today's lowering, so the fatptr_projection site is unreachable
    // from source (like S5 const_fold): both policies leave the IR
    // untouched; divergence-resistance is pinned at checker level.
    let src = "fn f() -> int { let b = alloc_buf(3); let view: &[int] = slice_from_buf(b, 3); let n = len(view); free_buf(b); return n }\nfn main() -> int { return f() }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(body_debug(f).contains("SliceLen"), "projection untouched under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.ssa_gvn_eliminations, 0, "no GVN projection fired under {policy:?}");
        assert_eq!(p.report.p7_admitted, 0, "fatptr_projection site unreachable from source under {policy:?}");
    }
}

// ---- S8 / B1: unary involutions ----

fn has_double_unary(f: &SirFunc, op: golda::ast::UnaryOp) -> bool {
    func_contains(f, &|e| matches!(e, SirExpr::Unary { op: o1, expr: i1 }
        if *o1 == op && matches!(i1.as_ref(), SirExpr::Unary { op: o2, .. } if *o2 == op)))
}

#[test]
fn p7_pipeline_neg_neg_admits_under_certified() {
    let src = "fn f(a: int) -> int { return -(-a) }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(!has_double_unary(f, golda::ast::UnaryOp::Neg), "neg_neg applied under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "neg_neg admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0);
    }
}

#[test]
fn p7_pipeline_neg_neg_call_operand_gated_by_policy() {
    // Kept-once operand whose class the frame cannot prove (a Call
    // result): Certified keeps the double negation fail-closed;
    // Legacy applies with the OperandType deny recorded. The call
    // itself is evaluated once either way -- only the typing proof
    // is missing.
    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return -(-g(a)) }\nfn main() -> int { return f(3) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_double_unary(lf, golda::ast::UnaryOp::Neg), "Legacy collapses -(-g()): {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1);
    assert_eq!(legacy.report.p7_admitted, 2);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_double_unary(cf, golda::ast::UnaryOp::Neg), "Certified keeps -(-g()): {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_operand_type, 1);
    assert_eq!(cert.report.p7_admitted, 1);
}

#[test]
fn p7_pipeline_not_not_admits_under_certified() {
    let src = "fn f(b: bool) -> bool { return !!b }\nfn main() -> bool { return f(true) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_double_unary(cf, golda::ast::UnaryOp::Not), "Certified applies not_not: {:?}", cf.body);
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 0);
}

// ---- S8 / B2: select collapses ----

#[test]
fn p7_pipeline_select_same_arms_admits_under_certified() {
    let src = "fn f(a: int, b: bool) -> int { return if b { a } else { a } }\nfn main() -> int { return f(3, true) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(!func_contains(f, &|e| matches!(e, SirExpr::Select { .. })), "select_same_arms applied under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "select_same_arms admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_dropped_trap, 0);
    }
}

#[test]
fn p7_pipeline_select_same_arms_trapping_cond_gated_by_policy() {
    // The cond (10 / d) == 0 is side-effect-free (site guard passes)
    // but trapping: dropping its evaluation is unsound, so Certified
    // keeps the Select; Legacy collapses with the deny recorded.
    let src = "fn f(a: int, d: int[1..100]) -> int { return if (10 / d) == 0 { a } else { a } }\nfn main() -> int { return f(3, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!func_contains(lf, &|e| matches!(e, SirExpr::Select { .. })), "Legacy collapses select with trapping cond: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Select { .. })), "Certified keeps Select with trapping cond: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_select_const_arm_unreachable_from_source() {
    // `if true { a } else { 0 }` is folded by the frontend before
    // superopt ever sees a Select, so the select_const_arm site is
    // unreachable from source (like S5 const_fold): both policies
    // leave the folded IR untouched; divergence-resistance is
    // pinned at checker level.
    let src = "fn f(a: int) -> int { return if true { a } else { 0 } }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(!func_contains(f, &|e| matches!(e, SirExpr::Select { .. })), "const select folded before superopt under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 0, "select_const_arm site unreachable from source under {policy:?}");
    }
}

// ---- S8 / B3: div/rem pow2 strength reduction ----

#[test]
fn p7_pipeline_div_pow2_shift_admits_under_certified() {
    // The frontend stamps the refined param interval [0..100] on the
    // Div node; the checker re-reads it from `before` and admits.
    let src = "fn f(a: int[0..100]) -> int { return a / 4 }\nfn main() -> int { return f(9) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Shr, .. })), "div_pow2_shift applied under {policy:?}: {:?}", f.body);
        assert!(!func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. })), "Div lowered under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "div_pow2_shift admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0);
    }
}

#[test]
fn p7_pipeline_rem_pow2_mask_admits_under_certified() {
    let src = "fn f(a: int[0..100]) -> int { return a % 8 }\nfn main() -> int { return f(9) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::BitAnd, .. })), "rem_pow2_mask applied under {policy:?}: {:?}", f.body);
        assert!(!func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Rem, .. })), "Rem lowered under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "rem_pow2_mask admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0);
    }
}

#[test]
fn p7_pipeline_pow2_wrapped_negative_never_reduced() {
    // F1 stamper obligation, pipeline pin: a dividend that can wrap
    // negative (a - 10 over an unrefined int) never earns a nonneg
    // stamp, so neither policy strength-reduces -- (-7)/2 = -3 must
    // not silently become (-7)>>1 = -4.
    for (src, op) in [
        ("fn f(a: int) -> int { let mut n = a - 10\nreturn n / 2 }\nfn main() -> int { return f(3) }", BinOp::Div),
        ("fn f(a: int) -> int { let mut n = a - 10\nreturn n % 4 }\nfn main() -> int { return f(3) }", BinOp::Rem),
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
            let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
            assert!(func_contains(f, &|e| matches!(e, SirExpr::Binary { op: o, .. } if *o == op)), "{op:?} kept under {policy:?}: {:?}", f.body);
            assert!(!func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Shr, .. })), "no Shr under {policy:?}: {:?}", f.body);
            // Admissions: the S9 magic-triple admission for the
            // const divisor (2 / 4) per the C2 gate, one pre-existing
            // gated site, and (since S16) one C14 single-use forward
            // admission forwarding `n` into the Div/Rem; the pow2
            // strength-reduction witness itself never fires (site
            // pre-filter requires lhs_iv.lo >= 0), which the Div-kept
            // / no-Shr shape pins above are the real check.
            assert_eq!(p.report.p7_admitted, 3, "S9 magic + prior gated site + S16 C14 forward; no pow2 witness under {policy:?}");
        }
    }
}

// ---- S8 / B4: BMI idioms ----

#[test]
fn p7_pipeline_bmi_idioms_admit_under_certified() {
    for (src, tag) in [
        ("fn f(a: int, b: int) -> int { return (~a) & b }\nfn main() -> int { return f(3, 5) }", "AndNot"),
        ("fn f(a: int, b: int) -> int { return b & (~a) }\nfn main() -> int { return f(3, 5) }", "AndNot"),
        ("fn f(a: int) -> int { return a & (-a) }\nfn main() -> int { return f(3) }", "Blsi"),
        ("fn f(a: int) -> int { return a & (a - 1) }\nfn main() -> int { return f(3) }", "Blsr"),
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
            let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
            assert!(body_debug(f).contains(tag), "{tag} synthesized under {policy:?}: {:?}", f.body);
            let expected_admitted = if tag == "Blsr" { 2 } else { 1 }; // Blsr's (a - 1) also fires the C1 Sub-disp LEA synth
            assert_eq!(p.report.p7_admitted, expected_admitted, "{tag} admitted under {policy:?}");
            assert_eq!(p.report.hardware_idioms_synthesized, 1);
        }
    }
}

#[test]
fn p7_pipeline_blsi_trapping_operand_gated_by_policy() {
    // x = 10/d evaluates twice in x & (-x); collapsing to one
    // evaluation drops a potentially trapping Div. The site guard
    // (is_side_effect_free) passes -- Div is side-effect-free -- so
    // the checker is the only barrier: Certified keeps the BitAnd.
    let src = "fn f(d: int[1..100]) -> int { return (10 / d) & (-(10 / d)) }\nfn main() -> int { return f(2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("Blsi"), "Legacy synthesizes Blsi: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_dropped_trap, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(cf).contains("Blsi"), "Certified keeps BitAnd: {:?}", cf.body);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Div, .. })), "trapping Div preserved: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_dropped_trap, 1);
    assert_eq!(cert.report.p7_admitted, 0);
    assert_eq!(cert.report.hardware_idioms_synthesized, 0);
}

// ---- S8 / B5: MulHi64/UMulHi64 const_fold ----

#[test]
fn p7_pipeline_mulhi_const_fold_admits_under_certified() {
    // Direct literal args fold at the frontend (comptime), but a
    // copy-propagated literal reaches the gated ssa_opt site at O1;
    // the checker recomputes the hi word and admits under both
    // policies. Signed (-1 * -1) -> 0 vs unsigned -> -2 separates
    // the two forms end to end.
    for (src, want) in [
        ("fn f() -> int { let x = -1\nreturn @mul_hi64(x, x) }\nfn main() -> int { return f() }", 0),
        ("fn f() -> int { let x = -1\nreturn @umul_hi64(x, x) }\nfn main() -> int { return f() }", -2),
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
            let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
            assert!(!func_contains(f, &|e| matches!(e, SirExpr::StdCall { func: golda::stdlib::StdFn::MulHi64 | golda::stdlib::StdFn::UMulHi64, .. })), "mulhi folded under {policy:?}: {:?}", f.body);
            assert!(func_contains(f, &|e| matches!(e, SirExpr::Int(v) if *v == want)), "hi word {want} under {policy:?}: {:?}", f.body);
            assert_eq!(p.report.p7_admitted, 1, "const_fold mulhi admitted under {policy:?}");
            assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
        }
    }
}

// ---- S8 / B6: add reassociation in codegen prep ----

fn acc_slot(f: &SirFunc) -> usize {
    f.locals.iter().position(|l| l.name == "acc").expect("acc local")
}
fn has_flattened_acc_add(f: &SirFunc) -> bool {
    let acc = acc_slot(f);
    func_contains(f, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, lhs, rhs, .. }
        if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == acc)
            && matches!(rhs.as_ref(), SirExpr::Binary { op: BinOp::Add, .. })))
}

#[test]
fn p7_pipeline_add_reassociate_admits_under_certified() {
    // acc must not be copy-propagated away before prep (a plain
    // `acc = a` init is substituted upstream); a*2 init keeps the
    // Var(acc) spine alive for the gated site.
    let src = "fn f(a: int, b: int) -> int { let mut acc = a * 2\nacc = acc + a + b\nreturn acc }\nfn main() -> int { return f(3, 1) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(has_flattened_acc_add(f), "reassociated acc + (a + b) under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "add_reassociate_right admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
    }
}

#[test]
fn p7_pipeline_add_reassociate_aliasing_rest_gated_by_policy() {
    // The rest (10 / acc) + b reads the accumulator slot: Certified
    // keeps the original (acc + (10/acc)) + b nesting; Legacy
    // flattens with the PatternMismatch deny recorded. (Plain
    // acc-reading rests like acc + acc are LEA-fused by superopt
    // before prep; the Div read is the surviving aliasing shape.)
    let src = "fn f(a: int[1..100], b: int) -> int { let mut acc = a * 2\nacc = acc + (10 / acc) + b\nreturn acc }\nfn main() -> int { return f(3, 1) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(has_flattened_acc_add(lf), "Legacy flattens aliased reassociation: {:?}", lf.body);
    assert_eq!(legacy.report.p7_rejected_pattern_mismatch, 1);
    assert_eq!(legacy.report.p7_admitted, 1);

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!has_flattened_acc_add(cf), "Certified keeps original nesting: {:?}", cf.body);
    let acc = acc_slot(cf);
    assert!(func_contains(cf, &|e| matches!(e, SirExpr::Binary { op: BinOp::Add, lhs, .. }
        if matches!(lhs.as_ref(), SirExpr::Binary { op: BinOp::Add, lhs: l2, .. } if matches!(l2.as_ref(), SirExpr::Var(s) if *s == acc)))),
        "Certified keeps (acc + (10/acc)) + b shape: {:?}", cf.body);
    assert_eq!(cert.report.p7_rejected_pattern_mismatch, 1);
    assert_eq!(cert.report.p7_admitted, 0);
}

#[test]
fn p7_pipeline_const_unary_fold_admits_under_certified() {
    // Direct literals fold in the frontend; a copy-propagated literal
    // reaches the gated site at O1 and the checker re-evaluates the
    // fold (like B5 mulhi). Wrong-fold divergence is pinned at
    // checker level (p7_s8_b1_const_unary_fold_witnesses).
    let src = "fn f() -> int { let x = 5\nreturn -x }\nfn main() -> int { return f() }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(func_contains(f, &|e| matches!(e, SirExpr::Int(-5))), "-(5) folded under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 1, "const_unary_fold admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
    }
}

// --- S9/C2: magic-triple verifier sites (trust.rs F5) ---

#[test]
fn p7_pipeline_magic_const_div_rem_admit_under_certified() {
    // Const-divisor magic admission (site a): the superopt note
    // counters now sit behind admit_magic_signed /
    // admit_magic_unsigned, which re-derive the exact triple codegen
    // would emit. Normal signed and unsigned (non-negative
    // dividend) cases admit under Certified with counters; the IR
    // keeps the plain Div/Rem (templating happens in codegen, which
    // re-verifies independently before emitting the magic sequence).
    for (src, tag) in [
        ("fn f(a: int) -> int { return a / 7 }\nfn main() -> int { return f(9) }", "div7 signed"),
        ("fn f(a: int) -> int { return a % 7 }\nfn main() -> int { return f(9) }", "rem7 signed"),
        ("fn f(a: int[0..100]) -> int { return a / 7 }\nfn main() -> int { return f(9) }", "div7 unsigned"),
        ("fn f(a: int[0..100]) -> int { return a % 7 }\nfn main() -> int { return f(9) }", "rem7 unsigned"),
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
            assert_eq!(p.report.p7_admitted, 1, "{tag} admitted under {policy:?}");
            assert_eq!(p.report.magic_divisions_synthesized, 1, "{tag} note under {policy:?}");
            assert_eq!(p.report.p7_rejected_pattern_mismatch, 0, "{tag} no denies under {policy:?}");
        }
    }
}

#[test]
fn p7_pipeline_runtime_magic_refined_admits_under_certified() {
    // Runtime-divisor magic (site b): divisor parameter refined to
    // int[2..100] proves the frame interval >= 2 the checker
    // re-derives from locals, dividend int[0..100] proves >= 0.
    // The rewrite fires under Certified with the admission counted.
    // C9: admitted == 2 -- the divisor-invariance admission (per
    // candidate) plus the per-site frame admission from S9.
    let src = "fn f(a: int[0..100], d: int[2..100]) -> int { let mut s = 0\nfor i in 0..10 { s = s + a / d }\nreturn s }\nfn main() -> int { return f(9, 2) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert!(body_debug(f).contains("RuntimeDivMagic"), "runtime magic rewrite under {policy:?}: {:?}", f.body);
        assert_eq!(p.report.p7_admitted, 2, "invariance + frame admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0, "no denies under {policy:?}");
    }
}

#[test]
fn p7_pipeline_runtime_magic_unproven_local_denied_under_certified() {
    // Adversarial (S9/C2): the divisor reaches the loop through
    // `let d = b + 1` -- LICM still collects it (the derived
    // interval proves >= 2 for rewriting), but the slot's frame
    // type is plain int, so the checker cannot re-derive the
    // divisor interval >= 2 from locals and denies (OperandType).
    // Certified keeps the plain Div with its trap semantics;
    // Legacy rewrites with the deny recorded.
    let src = "fn f(a: int[0..100], b: int[1..100]) -> int { let d = b + 1\nlet mut s = 0\nfor i in 0..10 { s = s + a / d }\nreturn s }\nfn main() -> int { return f(9, 2) }";
    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("RuntimeDivMagic"), "Legacy rewrites: {:?}", lf.body);
    assert!(legacy.report.p7_rejected_operand_type >= 1, "deny recorded under Legacy");

    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(cf).contains("RuntimeDivMagic"), "Certified keeps plain Div: {:?}", cf.body);
    assert!(body_debug(cf).contains("op: Div"), "plain Div preserved under Certified: {:?}", cf.body);
    assert!(cert.report.p7_rejected_operand_type >= 1, "deny recorded under Certified");
    // C9 fail-closed body: the frame deny now leaves NO dead
    // preheader behind (slots allocate lazily on first admitted
    // Div; the Lzcnt preheader let exists only after a rewrite).
    // Before C9 the Certified body still carried the dead
    // __hoist_div_* lets.
    assert!(!body_debug(cf).contains("Lzcnt"), "no dead preheader under Certified: {:?}", cf.body);
    assert!(!cf.locals.iter().any(|l| l.name.contains("hoist_div")), "no dead hoist slots under Certified");
    assert!(body_debug(lf).contains("Lzcnt"), "Legacy keeps preheader: {:?}", lf.body);
}


#[test]
fn p7_pipeline_runtime_divisor_call_kill_denied_under_certified() {
    // C9 divider facility adversarial: the divisor is mentioned by
    // a user call inside the loop (`g(d)`). The site mutation scan
    // tracks only mem writes through calls, so LICM still collects
    // the divisor; the checker re-derivation applies the design's
    // call kill (any Var(d) in a call argument may be mutated
    // through &mut aliasing) and denies invariance. Certified:
    // no rewrite, no preheader, deny recorded. Legacy: rewrite
    // proceeds with the deny recorded. (O1: at O2 the inliner
    // folds the loop before LICM sees it.)
    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int[0..100], d: int[2..100]) -> int { let mut s = 0\nfor i in 0..10 { s = s + a / d + g(d) }\nreturn s }\nfn main() -> int { return f(9, 2) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(!body_debug(cf).contains("RuntimeDivMagic"), "Certified: no rewrite on call kill: {:?}", cf.body);
    assert!(!body_debug(cf).contains("Lzcnt"), "Certified: no preheader on call kill: {:?}", cf.body);
    assert!(!cf.locals.iter().any(|l| l.name.contains("hoist_div")), "Certified: no hoist slots on call kill");
    assert!(cert.report.p7_rejected_operand_type >= 1, "invariance deny recorded (OperandType)");

    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(body_debug(lf).contains("RuntimeDivMagic"), "Legacy rewrites with record: {:?}", lf.body);
    assert!(legacy.report.p7_rejected_operand_type >= 1, "invariance deny recorded under Legacy");
}


#[test]
fn p7_pipeline_licm_let_clean_hoist_admits() {
    // C9 part (1) positive: an invariant, trap-free let hoists
    // under both policies with the checker admission recorded.
    let src = "fn f(a: int, b: int, n: int) -> int { let mut s = 0\nfor i in 0..n { let q = a + b\ns = s + q }\nreturn s }\nfn main() -> int { return f(1, 2, 3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, policy).unwrap();
        assert_eq!(p.report.licm_hoists, 1, "clean let hoisted under {policy:?}");
        assert_eq!(p.report.p7_admitted, 1, "invariance admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0, "no denies under {policy:?}");
    }
}

#[test]
fn p7_pipeline_licm_let_trapping_init_denied_under_certified() {
    // C9 part (1) adversarial (design): `let q = a / d` inside the
    // loop -- the site filter admits it (side-effect-free and
    // invariant reads), so today it hoists into the preheader and
    // a zero-trip loop gains a division. droppable denies under
    // Certified: the let stays in the body (licm_hoists == 0) and
    // part (3) then magic-rewrites the still-in-body Div under
    // its own S9 gate. Legacy keeps today's hoist with the deny
    // recorded.
    let src = "fn f(a: int[0..100], d: int[2..100], n: int) -> int { let mut s = 0\nfor i in 0..n { let q = a / d\ns = s + q }\nreturn s }\nfn main() -> int { return f(9, 2, 3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    let cf = cert.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(cert.report.licm_hoists, 0, "trapping let NOT hoisted under Certified");
    assert!(cert.report.p7_rejected_operand_type >= 1, "droppable deny recorded (OperandType)");
    assert!(body_debug(cf).contains("RuntimeDivMagic"), "part (3) rewrites the in-body Div under Certified: {:?}", cf.body);

    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let lf = legacy.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(legacy.report.licm_hoists, 1, "Legacy keeps the pre-C9 hoist");
    assert!(legacy.report.p7_rejected_operand_type >= 1, "deny recorded under Legacy");
    assert!(!body_debug(lf).contains("RuntimeDivMagic"), "Legacy: no div rewrite (let hoisted whole): {:?}", lf.body);
}

#[test]
fn p7_pipeline_licm_let_index_init_denied_under_certified() {
    // C9 part (1) adversarial, Index form: `let q = values[5]` is
    // invariant-read, but hoisting it would trap on a zero-trip
    // loop. Was: the site predicate counted Index as
    // side-effect-free, the droppable checker denied it under
    // Certified and Legacy hoisted with record. Now (residuals
    // T1): an Index load has no droppable provenance in the SIR
    // expr (base length is not carried), so the site predicate
    // excludes it outright -- LICM never attempts the hoist at
    // either policy and no deny is recorded. Certified outcome
    // (no hoist) is unchanged; Legacy no longer hoists.
    let src = "fn f(n: int) -> int { let mut values: [int; 64] = [0; 64]\nfor i in 0..64 { values[i] = i + n }\nlet mut total = 0\nfor i in 0..n { let q = values[5]\ntotal = total + q }\nreturn total }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    assert_eq!(cert.report.licm_hoists, 0, "index let NOT hoisted under Certified");
    assert_eq!(cert.report.p7_rejected_operand_type, 0, "no attempt, no deny recorded");

    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.licm_hoists, 0, "Legacy no longer hoists Index lets (T1 site exclusion)");
    assert_eq!(legacy.report.p7_rejected_operand_type, 0, "no attempt, no deny recorded");
}

#[test]
fn p7_pipeline_arraysum_hoist_admits_under_certified() {
    // C9 part (2) positive (same shape as the compiler_tests
    // execution pin): the array is filled before the preheader
    // point and never written in the span, so the checker admits
    // and the sum hoists under both policies. The fill loop's
    // writes happen-before the preheader and correctly do not
    // deny.
    let src = "fn f(n: int) -> int { let mut values: [int; 64] = [0; 64]\nfor i in 0..64 { values[i] = i + 1 }\nlet mut total = 0\nfor i in 0..n { total = total + array_sum(values) }\nreturn total }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, policy).unwrap();
        let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
        assert_eq!(p.report.licm_hoists, 1, "array sum hoisted under {policy:?}");
        assert_eq!(p.report.p7_admitted, 2, "base-unwritten admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_operand_type, 0, "no denies under {policy:?}");
        assert!(f.locals.iter().any(|l| l.name.contains("__licm_array_sum_")), "sum slot allocated under {policy:?}");
    }
}


fn any_func_contains_lea(p: &golda::ast::CompiledProgram) -> bool {
    p.funcs.iter().any(|f| body_debug(f).contains("Lea {"))
}

#[test]
fn p7_pipeline_lea_x_add_x_admits() {
    // C1 positive: x+x -> Lea(base=x, index=x, 1, 0) under both
    // policies with the checker admission recorded.
    let src = "fn f(a: int) -> int { return a + a }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        assert_eq!(p.report.algebraic_rewrites, 1, "x+x fused under {policy:?}");
        assert_eq!(p.report.p7_admitted, 1, "lea_identity admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
        assert_eq!(p.report.p7_rejected_operand_type, 0);
        assert!(any_func_contains_lea(&p), "Lea present under {policy:?}");
    }
}

#[test]
fn p7_pipeline_lea_x_add_x_trapping_atom_admits() {
    // C1 coordinator pin at pipeline level: duplicated trapping
    // atom (a/b) at equal count (2 -> 2) admits under Certified --
    // trap behavior preserved by construction.
    let src = "fn f(a: int[0..100], b: int[1..100]) -> int { return a / b + a / b }\nfn main() -> int { return f(9, 2) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        assert_eq!(p.report.algebraic_rewrites, 1, "trapping x+x fused under {policy:?}");
        assert_eq!(p.report.p7_admitted, 1, "admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0, "no deny under {policy:?}");
        assert!(any_func_contains_lea(&p), "Lea present under {policy:?}");
    }
}

#[test]
fn p7_pipeline_lea_mul_const_admits() {
    // C1 positive: a*3 -> Lea(Some(a), a, 2, 0) under both
    // policies (the other five Mul arms share the gate; their
    // shapes are pinned at checker level in lea_identity_tests).
    let src = "fn f(a: int) -> int { return a * 3 }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        assert_eq!(p.report.lea_fusions, 1, "*3 fused under {policy:?}");
        assert_eq!(p.report.p7_admitted, 1, "admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
        assert_eq!(p.report.p7_rejected_operand_type, 0);
    }
}

#[test]
fn p7_pipeline_lea_disp_synths_admit() {
    // C1 positive: x+5 and x-7 disp synth sites under both
    // policies.
    for src in [
        "fn f(a: int) -> int { return a + 5 }\nfn main() -> int { return f(3) }",
        "fn f(a: int) -> int { return a - 7 }\nfn main() -> int { return f(3) }",
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
            assert_eq!(p.report.lea_fusions, 1, "disp synth under {policy:?}: {src}");
            assert_eq!(p.report.p7_admitted, 1, "admitted under {policy:?}");
            assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
            assert_eq!(p.report.p7_rejected_operand_type, 0);
        }
    }
}

#[test]
fn p7_pipeline_lea_call_atom_mul_denied_under_certified() {
    // C1 adversarial: g(a) * 2 -- the Call atom is not int-typed
    // in the frame, so the checker denies OperandType. Certified
    // keeps the Mul (only the inner a+1 disp synth fuses);
    // Legacy fuses with the deny recorded.
    let src = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { return g(a) * 2 }\nfn main() -> int { return f(3) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.lea_fusions, 1, "only inner disp synth under Certified");
    assert_eq!(cert.report.p7_admitted, 1);
    assert_eq!(cert.report.p7_rejected_operand_type, 1, "OperandType deny recorded");
    assert_eq!(cert.report.p7_rejected_pattern_mismatch, 0);

    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.lea_fusions, 2, "Legacy fuses *2 and disp synth");
    assert_eq!(legacy.report.p7_admitted, 2);
    assert_eq!(legacy.report.p7_rejected_operand_type, 1, "deny recorded under Legacy");
}

#[test]
fn p7_pipeline_lea_sub_cancel_trapping_denied_under_certified() {
    // C1 adversarial (design): (a/b + a/b) - (a/b). The x+x
    // fusion forms Lea(Some(a/b), a/b, 1, 0); the Sub-Lea cancel
    // would drop evaluation count 3 -> 1 for a trapping atom --
    // droppable denies PatternMismatch. Certified keeps the
    // Sub(Lea, a/b) (algebraic_rewrites == 1: only x+x applied);
    // Legacy cancels with the deny recorded via the add-cancel
    // witness path (algebraic_rewrites == 2, no Lea left).
    let src = "fn f(a: int[0..100], b: int[1..100]) -> int { return (a / b + a / b) - (a / b) }\nfn main() -> int { return f(9, 2) }";
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Certified).unwrap();
    assert_eq!(cert.report.algebraic_rewrites, 1, "only x+x applied under Certified");
    assert!(cert.report.p7_rejected_pattern_mismatch >= 1, "count-decrease deny recorded");
    assert!(any_func_contains_lea(&cert), "uncancelled Lea kept under Certified");

    let legacy = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, Policy::Legacy).unwrap();
    assert_eq!(legacy.report.algebraic_rewrites, 2, "Legacy cancels");
    assert!(legacy.report.p7_rejected_pattern_mismatch >= 1, "deny recorded under Legacy");
    assert!(!any_func_contains_lea(&legacy), "no Lea left under Legacy");
}

#[test]
fn p7_pipeline_lea_disp_chain_clamps_without_rejects() {
    // a + 2e9 + 2e9: each disp synth fits i32 individually (the
    // outer folds as a nested Lea -- pre-existing site behavior,
    // identity-checked by the gate); no implied-disp overflow
    // pair is ever constructed, so no denies. The checker-side
    // overflow denial is pinned in lea_identity_tests /
    // lea_identity_property_tests.
    let src = "fn f(a: int) -> int { return a + 2000000000 + 2000000000 }\nfn main() -> int { return f(3) }";
    for policy in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O1, policy).unwrap();
        assert_eq!(p.report.lea_fusions, 2, "two disp fusions under {policy:?}");
        assert_eq!(p.report.p7_admitted, 2, "both admitted under {policy:?}");
        assert_eq!(p.report.p7_rejected_pattern_mismatch, 0);
        assert_eq!(p.report.p7_rejected_operand_type, 0);
    }
}
