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

fn cache_entry(function: &SirFunc, cpu: &CpuFeatures) -> CacheEntry {
    CacheEntry {
        input: function.clone(),
        structs: Vec::new(),
        tier: OptTier::O2,
        cpu: cpu.clone(),
        policy: Policy::Legacy,
        output: function.clone(),
        report: SuperoptReport::default(),
    }
}

#[test]
fn function_cache_budgeted_insert_has_retained_size_boundaries() {
    let mut program = program();
    let function = program.funcs.remove(0);
    let cpu = CpuFeatures::baseline();
    let bytes = retained_entry_size(&cache_entry(&function, &cpu)).unwrap();
    assert!(bytes > 0);

    for delta in [-1isize, 0, 1] {
        let adjusted = bytes as i128 + delta as i128;
        assert!(adjusted >= 0);
        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = adjusted as u64;
        let budget = InvocationBudget::with_limits(limits);
        let mut cache = FunctionCache::with_limits(8, usize::MAX);
        let result = cache.insert_with_budget(
            7,
            cache_entry(&function, &cpu),
            &budget,
        );
        if delta < 0 {
            let (error, returned_entry) = result.unwrap_err();
            assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
            assert_eq!(returned_entry.input, function);
            assert_eq!(cache.entries, 0, "failed insertion must not publish");
            assert_eq!(cache.retained_bytes, 0);
            let snapshot = budget.snapshot();
            let failure = budget.failure();
            let result = cache.insert_with_budget(
                7,
                cache_entry(&function, &cpu),
                &budget,
            );
            assert_eq!(result.unwrap_err().0.kind, BudgetErrorKind::AllocationBytes);
            assert_eq!(budget.snapshot(), snapshot);
            assert_eq!(budget.failure(), failure);
            assert_eq!(cache.entries, 0);
        } else {
            result.unwrap();
            assert_eq!(cache.entries, 1);
            assert_eq!(cache.retained_bytes, bytes);
            assert_eq!(budget.snapshot().7, bytes as u64);
            assert!(budget.failure().is_none());
        }
    }
}

#[test]
fn function_cache_refusal_and_legacy_insert_do_not_charge() {
    let mut program = program();
    let function = program.funcs.remove(0);
    let cpu = CpuFeatures::baseline();
    let bytes = retained_entry_size(&cache_entry(&function, &cpu)).unwrap();

    let budget = InvocationBudget::new();
    let mut refused = FunctionCache::with_limits(8, bytes - 1);
    refused
        .insert_with_budget(7, cache_entry(&function, &cpu), &budget)
        .unwrap();
    assert_eq!(refused.entries, 0);
    assert_eq!(budget.snapshot().7, 0);
    assert!(budget.failure().is_none());

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 0;
    let legacy_budget = InvocationBudget::with_limits(limits);
    let mut legacy = FunctionCache::with_limits(8, usize::MAX);
    legacy.insert(7, cache_entry(&function, &cpu));
    assert_eq!(legacy.entries, 1);
    assert_eq!(legacy_budget.snapshot().7, 0);
    assert!(legacy_budget.failure().is_none());
}

#[test]
fn function_cache_budgeted_eviction_matches_legacy_state() {
    let mut program = program();
    let function = program.funcs.remove(0);
    let cpu = CpuFeatures::baseline();
    let budget = InvocationBudget::new();
    let mut budgeted = FunctionCache::with_limits(1, usize::MAX);
    let mut legacy = FunctionCache::with_limits(1, usize::MAX);

    let mut first = cache_entry(&function, &cpu);
    first.tier = OptTier::O1;
    budgeted
        .insert_with_budget(7, first, &budget)
        .unwrap();
    let mut legacy_first = cache_entry(&function, &cpu);
    legacy_first.tier = OptTier::O1;
    legacy.insert(7, legacy_first);

    let mut budgeted_second = cache_entry(&function, &cpu);
    budgeted_second.tier = OptTier::O3;
    budgeted
        .insert_with_budget(7, budgeted_second, &budget)
        .unwrap();
    let mut legacy_second = cache_entry(&function, &cpu);
    legacy_second.tier = OptTier::O3;
    legacy.insert(7, legacy_second);

    assert_eq!(budgeted.entries, legacy.entries);
    assert_eq!(budgeted.retained_bytes, legacy.retained_bytes);
    assert_eq!(budgeted.oldest, legacy.oldest);
    assert_eq!(budgeted.next_id, legacy.next_id);
    assert!(budget.failure().is_none());
}

#[test]
fn phase_c_budget_failure_reassembles_every_function() {
    let source = "pure fn a(x: int) -> int { return x }\n\
                  pure fn b(x: int) -> int { return x }\n\
                  pure fn c(x: int) -> int { return x }\n\
                  pure fn d(x: int) -> int { return x }\n\
                  fn main() -> int { return a(0) + b(0) + c(0) + d(0) }";
    let base = crate::compile_to_sir_with_tier(source, OptTier::O0).unwrap();
    let original_names: Vec<_> = base.funcs.iter().map(|function| function.name.clone()).collect();
    let cpu_for = |label: &str| {
        let mut cpu = CpuFeatures::baseline();
        cpu.profile_name = format!("{label:0<32}");
        cpu
    };

    let mut measured_program = base.clone();
    let measured = InvocationBudget::new();
    crate::tiers::optimize_program_with_tier_with_budget(
        &mut measured_program,
        OptTier::O1,
        &cpu_for("phase_c_healthy"),
        None,
        &measured,
    )
    .unwrap();
    let allocation = measured.snapshot().7;
    assert!(allocation > 0, "Phase C fixture must exercise cache allocation");

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let mut candidate = base.clone();
    let error = crate::tiers::optimize_program_with_tier_with_budget(
        &mut candidate,
        OptTier::O1,
        &cpu_for("phase_c_below"),
        None,
        &budget,
    )
    .unwrap_err();
    assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE);
    assert_eq!(candidate.funcs.len(), base.funcs.len());
    assert_eq!(
        candidate.funcs.iter().map(|function| function.name.clone()).collect::<Vec<_>>(),
        original_names,
        "a failed worker must not drop or reorder input functions"
    );
}

#[test]
fn phase_c_single_function_failure_restores_input() {
    let base = program();
    let cpu_for = |label: &str| {
        let mut cpu = CpuFeatures::baseline();
        cpu.profile_name = format!("{label:0<32}");
        cpu
    };
    let mut measured_program = base.clone();
    let measured = InvocationBudget::new();
    crate::tiers::optimize_program_with_tier_with_budget(
        &mut measured_program,
        OptTier::O1,
        &cpu_for("phase_c_single_healthy"),
        None,
        &measured,
    )
    .unwrap();
    let allocation = measured.snapshot().7;
    assert!(allocation > 0);
    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let mut candidate = base.clone();
    let error = crate::tiers::optimize_program_with_tier_with_budget(
        &mut candidate,
        OptTier::O1,
        &cpu_for("phase_c_single_below"),
        None,
        &budget,
    )
    .unwrap_err();
    assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE);
    assert_eq!(candidate.funcs, base.funcs);
}
