use super::*;
use crate::input_budgets::{
    BudgetErrorKind, InvocationBudget, InvocationBudgetLimits, RESOURCE_DIAGNOSTIC_CODE,
};
use crate::trust::Policy;

fn program() -> CompiledProgram {
    crate::compile_to_sir_with_tier("fn main() -> int { return 0 }", OptTier::O0).unwrap()
}

fn measured_value(budget: &InvocationBudget, kind: &str) -> u128 {
    let snapshot = budget.snapshot();
    match kind {
        "nodes" => snapshot.4 as u128,
        "work" => snapshot.6 as u128,
        "allocation" => snapshot.7 as u128,
        _ => unreachable!(),
    }
}

fn limits_at(value: u128, kind: &str, delta: isize) -> InvocationBudgetLimits {
    let adjusted = value as i128 + delta as i128;
    assert!(adjusted >= 0, "{kind} boundary underflow");
    let mut limits = InvocationBudgetLimits::default();
    match kind {
        "nodes" => limits.ast_nodes = adjusted as usize,
        "work" => limits.ctfe_work = adjusted as usize,
        "allocation" => limits.allocation_bytes = adjusted as u64,
        _ => unreachable!(),
    }
    limits
}

fn expected_kind(kind: &str) -> BudgetErrorKind {
    match kind {
        "nodes" => BudgetErrorKind::AstNodes,
        "work" => BudgetErrorKind::CtfeWork,
        "allocation" => BudgetErrorKind::AllocationBytes,
        _ => unreachable!(),
    }
}

#[test]
fn budgeted_o0_charges_the_existing_verifier_without_adding_a_pass() {
    let mut legacy_program = program();
    let legacy_passes = crate::sir_verify::structural_pass_count();
    crate::tiers::optimize_program_with_tier(
        &mut legacy_program,
        OptTier::O0,
        &CpuFeatures::baseline(),
        None,
    )
    .unwrap();
    let legacy_passes = crate::sir_verify::structural_pass_count() - legacy_passes;

    let mut budgeted_program = program();
    let budget = InvocationBudget::new();
    let before = budget.snapshot();
    let budgeted_passes = crate::sir_verify::structural_pass_count();
    crate::tiers::optimize_program_with_tier_with_budget(
        &mut budgeted_program,
        OptTier::O0,
        &CpuFeatures::baseline(),
        None,
        &budget,
    )
    .unwrap();
    let after = budget.snapshot();
    assert_eq!(crate::sir_verify::structural_pass_count() - budgeted_passes, legacy_passes);
    assert!(after.4 > before.4, "verifier AST-node charge missing");
    assert!(after.6 > before.6, "verifier CTFE-work charge missing");
    assert_eq!(budgeted_program.funcs, legacy_program.funcs);
}

#[test]
fn budgeted_o0_verifier_axes_have_k_minus_1_k_k_plus_1_pins() {
    let mut measured_program = program();
    let measured = InvocationBudget::new();
    crate::tiers::optimize_program_with_tier_with_budget(
        &mut measured_program,
        OptTier::O0,
        &CpuFeatures::baseline(),
        None,
        &measured,
    )
    .unwrap();

    for kind in ["nodes", "work"] {
        let value = measured_value(&measured, kind);
        assert!(value > 0, "{kind} fixture must be measurable");
        for delta in [-1isize, 0, 1] {
            let mut candidate = program();
            let budget = InvocationBudget::with_limits(limits_at(value, kind, delta));
            let result = crate::tiers::optimize_program_with_tier_with_budget(
                &mut candidate,
                OptTier::O0,
                &CpuFeatures::baseline(),
                None,
                &budget,
            );
            if delta < 0 {
                let error = result.unwrap_err();
                assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE, "{kind}");
                assert_eq!(budget.failure().unwrap().kind, expected_kind(kind));
                let snapshot = budget.snapshot();
                let failure = budget.failure();
                let result = crate::tiers::optimize_program_with_tier_with_budget(
                    &mut candidate,
                    OptTier::O0,
                    &CpuFeatures::baseline(),
                    None,
                    &budget,
                );
                assert_eq!(result.unwrap_err().code, RESOURCE_DIAGNOSTIC_CODE);
                assert_eq!(budget.snapshot(), snapshot);
                assert_eq!(budget.failure(), failure);
            } else {
                result.unwrap();
                assert!(budget.failure().is_none(), "{kind} delta {delta}");
            }
        }
    }
}

fn capsule_programs() -> (CompiledProgram, CompiledProgram) {
    (program(), program())
}

#[test]
fn budgeted_capsule_matches_legacy_and_has_three_axis_boundaries() {
    let (baseline, candidate) = capsule_programs();
    let mut legacy_report = SuperoptReport::default();
    let legacy = crate::trust::validate_translation_capsule_with_policy(
        &baseline,
        &candidate,
        Policy::Legacy,
        &mut legacy_report,
    )
    .unwrap();

    let measured = InvocationBudget::new();
    let mut measured_report = SuperoptReport::default();
    let budgeted = crate::trust::validate_translation_capsule_with_policy_with_budget(
        &baseline,
        &candidate,
        Policy::Legacy,
        &mut measured_report,
        &measured,
    )
    .unwrap();
    assert_eq!(budgeted, legacy);
    assert_eq!(measured_report.p7_capsule_admitted, legacy_report.p7_capsule_admitted);
    assert_eq!(measured_report.p7_capsule_rejected, legacy_report.p7_capsule_rejected);

    for kind in ["nodes", "work", "allocation"] {
        let value = measured_value(&measured, kind);
        assert!(value > 0, "{kind} capsule fixture must be measurable");
        for delta in [-1isize, 0, 1] {
            let budget = InvocationBudget::with_limits(limits_at(value, kind, delta));
            let mut report = SuperoptReport::default();
            let result = crate::trust::validate_translation_capsule_with_policy_with_budget(
                &baseline,
                &candidate,
                Policy::Legacy,
                &mut report,
                &budget,
            );
            if delta < 0 {
                let error = result.unwrap_err();
                assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE, "{kind}");
                assert_eq!(budget.failure().unwrap().kind, expected_kind(kind));
                let snapshot = budget.snapshot();
                let failure = budget.failure();
                let result = crate::trust::validate_translation_capsule_with_policy_with_budget(
                    &baseline,
                    &candidate,
                    Policy::Legacy,
                    &mut SuperoptReport::default(),
                    &budget,
                );
                assert_eq!(result.unwrap_err().code, RESOURCE_DIAGNOSTIC_CODE);
                assert_eq!(budget.snapshot(), snapshot);
                assert_eq!(budget.failure(), failure);
            } else {
                result.unwrap();
                assert!(budget.failure().is_none(), "{kind} delta {delta}");
            }
        }
    }
}
