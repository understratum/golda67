use super::*;
use crate::ast::{LocalSlot, TargetOs, Type};
use crate::frontend::SinglePassCompiler;
use crate::input_budgets::{
    BudgetErrorKind, InvocationBudget, InvocationBudgetLimits, RESOURCE_DIAGNOSTIC_CODE,
};
use crate::trust::Policy;

fn source_text(prefix: &str) -> String {
    format!(
        "pure fn {p}_f(x: int) -> int {{ return x }}\n\
         pure fn {p}_g(y: int) -> int {{ return y }}\n\
         fn main() -> int {{ return {p}_f(0) + {p}_g(0) }}",
        p = prefix
    )
}

fn source_program(prefix: &str) -> CompiledProgram {
    crate::compile_to_sir_with_tier(&source_text(prefix), OptTier::O0).unwrap()
}

fn encoded_profile(prefix: &str) -> String {
    use std::fmt::Write as _;
    // Cache retention includes CPU strings.  Hex encoding gives every test a
    // unique identity while padding every identity to the same length keeps
    // cold-run retained-byte measurements comparable across boundary fixtures.
    let mut encoded = String::with_capacity(256);
    for byte in prefix.bytes() {
        write!(&mut encoded, "{byte:02x}").unwrap();
    }
    assert!(encoded.len() <= 256, "test cache identity is too long");
    encoded.extend(std::iter::repeat('0').take(256 - encoded.len()));
    encoded
}

fn cpu_for(prefix: &str) -> CpuFeatures {
    let mut cpu = CpuFeatures::baseline();
    // A unique cache identity keeps the cold/warm assertions independent of
    // other tests which use the process-global incremental cache.
    cpu.profile_name = encoded_profile(prefix);
    cpu
}

fn without_cache_hits(report: &SuperoptReport) -> SuperoptReport {
    let mut normalized = report.clone();
    // Cache hits are an observation of the test's cold/warm ordering, not an
    // optimization result. All other report fields remain byte-compared.
    normalized.incremental_cache_hits = 0;
    normalized
}

fn assert_same_output(
    left: &CompiledProgram,
    left_report: &SuperoptReport,
    right: &CompiledProgram,
    right_report: &SuperoptReport,
) {
    assert_eq!(left.funcs, right.funcs);
    assert_eq!(left.strings, right.strings);
    assert_eq!(left.structs, right.structs);
    assert_eq!(left.enums, right.enums);
    assert_eq!(
        format!("{:?}", without_cache_hits(&left.report)),
        format!("{:?}", without_cache_hits(&right.report))
    );
    assert_eq!(
        format!("{:?}", without_cache_hits(left_report)),
        format!("{:?}", without_cache_hits(right_report))
    );
}

fn legacy(
    program: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    policy: Policy,
) -> SuperoptReport {
    if policy == Policy::Legacy {
        optimize_program_with_tier(program, tier, cpu, None).unwrap()
    } else {
        optimize_program_with_tier_policy(program, tier, cpu, None, policy).unwrap()
    }
}

fn budgeted(
    program: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    policy: Policy,
    budget: &InvocationBudget,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    if policy == Policy::Legacy {
        optimize_program_with_tier_with_budget(program, tier, cpu, None, budget)
    } else {
        optimize_program_with_tier_policy_with_budget(
            program, tier, cpu, None, policy, budget,
        )
    }
}

fn limits_at(measured: &InvocationBudget, kind: &str, delta: isize) -> InvocationBudgetLimits {
    let snapshot = measured.snapshot();
    let mut limits = InvocationBudgetLimits::default();
    let value = match kind {
        "nodes" => snapshot.4 as i128,
        "work" => snapshot.6 as i128,
        "allocation" => snapshot.7 as i128,
        _ => unreachable!(),
    } + delta as i128;
    assert!(value >= 0, "{kind} boundary underflow");
    match kind {
        "nodes" => limits.ast_nodes = value as usize,
        "work" => limits.ctfe_work = value as usize,
        "allocation" => limits.allocation_bytes = value as u64,
        _ => unreachable!(),
    }
    limits
}

fn measured_value(measured: &InvocationBudget, kind: &str) -> u128 {
    let snapshot = measured.snapshot();
    match kind {
        "nodes" => snapshot.4 as u128,
        "work" => snapshot.6 as u128,
        "allocation" => snapshot.7 as u128,
        _ => unreachable!(),
    }
}

fn poisoned_budget() -> InvocationBudget {
    let mut limits = InvocationBudgetLimits::default();
    limits.ast_nodes = 0;
    let budget = InvocationBudget::with_limits(limits);
    assert_eq!(
        budget.charge_ast_node().unwrap_err().kind,
        BudgetErrorKind::AstNodes
    );
    budget
}

#[test]
fn tier_budgeted_differential_o2_o3_cold_and_warm() {
    for tier in [OptTier::O2, OptTier::O3] {
        for budgeted_first in [false, true] {
            let prefix = format!("r24_diff_{tier:?}_{budgeted_first}");
            let base = source_program(&prefix);
            let cpu = cpu_for(&prefix);
            let mut legacy_program = base.clone();
            let mut budgeted_program = base.clone();
            let budget = InvocationBudget::new();

            let (legacy_report, budgeted_report) = if budgeted_first {
                let budgeted_report = budgeted(
                    &mut budgeted_program,
                    tier,
                    &cpu,
                    Policy::Legacy,
                    &budget,
                )
                .unwrap();
                let legacy_report = legacy(&mut legacy_program, tier, &cpu, Policy::Legacy);
                (legacy_report, budgeted_report)
            } else {
                let legacy_report = legacy(&mut legacy_program, tier, &cpu, Policy::Legacy);
                let budgeted_report = budgeted(
                    &mut budgeted_program,
                    tier,
                    &cpu,
                    Policy::Legacy,
                    &budget,
                )
                .unwrap();
                (legacy_report, budgeted_report)
            };
            assert_same_output(
                &legacy_program,
                &legacy_report,
                &budgeted_program,
                &budgeted_report,
            );
            if budgeted_first {
                assert_eq!(budgeted_report.incremental_cache_hits, 0);
            } else {
                assert!(budgeted_report.incremental_cache_hits > 0);
            }

            // A fresh invocation handle must see the same result when Phase C
            // is served from the now-warm incremental cache.
            let mut warm_program = base.clone();
            let warm_budget = InvocationBudget::new();
            let warm_report = budgeted(
                &mut warm_program,
                tier,
                &cpu,
                Policy::Legacy,
                &warm_budget,
            )
            .unwrap();
            assert_same_output(
                &legacy_program,
                &legacy_report,
                &warm_program,
                &warm_report,
            );
            assert!(warm_report.incremental_cache_hits > 0);
            assert!(warm_budget.failure().is_none());
        }
    }
}

#[test]
fn tier_budgeted_policy_variant_matches_legacy() {
    for policy in [Policy::Legacy, Policy::Experimental, Policy::Certified] {
        let prefix = format!("r24_policy_{policy:?}");
        let base = source_program(&prefix);
        let cpu = cpu_for(&prefix);
        let mut legacy_program = base.clone();
        let legacy_report = legacy(&mut legacy_program, OptTier::O2, &cpu, policy);

        let mut budgeted_program = base.clone();
        let budget = InvocationBudget::new();
        let budgeted_report = budgeted(
            &mut budgeted_program,
            OptTier::O2,
            &cpu,
            policy,
            &budget,
        )
        .unwrap();
        assert_same_output(
            &legacy_program,
            &legacy_report,
            &budgeted_program,
            &budgeted_report,
        );
        assert!(budget.failure().is_none());
    }
}

#[test]
fn tier_budgeted_exact_node_work_allocation_boundaries_and_sticky_reuse() {
    for tier in [OptTier::O2, OptTier::O3] {
        let prefix = format!("r24_boundaries_{tier:?}");
        let base = source_program(&prefix);
        let cpu = cpu_for(&prefix);
        let mut measured_program = base.clone();
        let measured = InvocationBudget::new();
        budgeted(&mut measured_program, tier, &cpu, Policy::Legacy, &measured).unwrap();

        for kind in ["nodes", "work", "allocation"] {
            assert!(measured_value(&measured, kind) > 0, "{kind} fixture");
            for delta in [-1isize, 0, 1] {
                let mut program = base.clone();
                let budget = InvocationBudget::with_limits(limits_at(&measured, kind, delta));
                // Use a fresh cache identity for every boundary so k is the
                // cold-run charge, not a limit masked by an earlier warm hit.
                let boundary_cpu = cpu_for(&format!("{prefix}_{kind}_{delta}"));
                let result = budgeted(
                    &mut program,
                    tier,
                    &boundary_cpu,
                    Policy::Legacy,
                    &budget,
                );
                if delta < 0 {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE, "{kind}");
                    let expected_kind = match kind {
                        "nodes" => BudgetErrorKind::AstNodes,
                        "work" => BudgetErrorKind::CtfeWork,
                        "allocation" => BudgetErrorKind::AllocationBytes,
                        _ => unreachable!(),
                    };
                    assert_eq!(budget.failure().unwrap().kind, expected_kind);
                    let first_snapshot = budget.snapshot();
                    let first_failure = budget.failure();
                    let after_first = format!("{:?}", program);

                    let second = budgeted(
                        &mut program,
                        tier,
                        &boundary_cpu,
                        Policy::Legacy,
                        &budget,
                    )
                    .unwrap_err();
                    assert_eq!(second.code, RESOURCE_DIAGNOSTIC_CODE);
                    assert_eq!(budget.snapshot(), first_snapshot);
                    assert_eq!(budget.failure(), first_failure);
                    assert_eq!(format!("{:?}", program), after_first);
                } else {
                    result.unwrap();
                    assert!(budget.failure().is_none(), "{kind} delta {delta}");
                }
            }
        }
    }
}

fn scoped_identity_program() -> CompiledProgram {
    let mut program = crate::compile_to_sir_with_tier(
        "fn main() -> int { return 7 }",
        OptTier::O0,
    )
    .unwrap();
    program.funcs[0].locals.push(LocalSlot {
        name: "owner".to_string(),
        ty: Type::ScopedFutexWord,
        qword_count: 1,
    });
    program
}

#[test]
fn poisoned_budget_precedes_o0_and_scoped_identity_early_returns() {
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let prefix = format!("r24_scoped_{tier:?}");
        let base = scoped_identity_program();
        let cpu = cpu_for(&prefix);
        let before = base.clone();
        assert_eq!(reject_scoped_optimization(&base).unwrap_err().code, "E0901");

        let mut legacy_program = base.clone();
        let legacy_report = legacy(&mut legacy_program, tier, &cpu, Policy::Legacy);
        let mut healthy_program = base.clone();
        let healthy_budget = InvocationBudget::new();
        let healthy_report = budgeted(
            &mut healthy_program,
            tier,
            &cpu,
            Policy::Legacy,
            &healthy_budget,
        )
        .unwrap();
        assert_same_output(
            &legacy_program,
            &legacy_report,
            &healthy_program,
            &healthy_report,
        );
        assert_eq!(healthy_program.funcs, before.funcs);

        let poisoned = poisoned_budget();
        let mut rejected = base.clone();
        let before_rejected = format!("{:?}", rejected);
        let error = budgeted(
            &mut rejected,
            tier,
            &cpu,
            Policy::Legacy,
            &poisoned,
        )
        .unwrap_err();
        assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE);
        assert_eq!(format!("{:?}", rejected), before_rejected);
    }
}

#[test]
fn frontend_and_phase_b_share_one_invocation_budget() {
    let prefix = "r24_frontend_tier_shared";
    let source = source_text(prefix);
    let frontend_budget = InvocationBudget::new();
    SinglePassCompiler::new_with_budget(
        &source,
        TargetOs::LinuxX86_64,
        frontend_budget.clone(),
    )
    .compile_unoptimized()
    .unwrap();
    let frontend = frontend_budget.snapshot();

    let full_budget = InvocationBudget::new();
    SinglePassCompiler::with_cpu_and_tier_and_budget(
        &source,
        TargetOs::LinuxX86_64,
        cpu_for(&format!("{prefix}_full")),
        OptTier::O2,
        full_budget.clone(),
    )
    .compile()
    .map(|_| ())
    .unwrap();
    let full = full_budget.snapshot();
    assert!(full.4 > frontend.4, "Phase B must add AST-node charges");
    assert!(full.6 > frontend.6, "Phase B must add work charges");
    assert!(full.7 > frontend.7, "Phase B must add allocation charges");

    for kind in ["nodes", "work", "allocation"] {
        let full_value = measured_value(&full_budget, kind);
        let mut limits = InvocationBudgetLimits::default();
        match kind {
            "nodes" => limits.ast_nodes = (full_value - 1) as usize,
            "work" => limits.ctfe_work = (full_value - 1) as usize,
            "allocation" => limits.allocation_bytes = (full_value - 1) as u64,
            _ => unreachable!(),
        }
        let error = SinglePassCompiler::with_cpu_and_tier_and_budget(
            &source,
            TargetOs::LinuxX86_64,
            cpu_for(&format!("{prefix}_{kind}_below")),
            OptTier::O2,
            InvocationBudget::with_limits(limits),
        )
        .compile()
        .map(|_| ())
        .unwrap_err();
        assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE, "{kind}");

        let mut exact = InvocationBudgetLimits::default();
        match kind {
            "nodes" => exact.ast_nodes = full_value as usize,
            "work" => exact.ctfe_work = full_value as usize,
            "allocation" => exact.allocation_bytes = full_value as u64,
            _ => unreachable!(),
        }
        SinglePassCompiler::with_cpu_and_tier_and_budget(
            &source,
            TargetOs::LinuxX86_64,
            cpu_for(&format!("{prefix}_{kind}_exact")),
            OptTier::O2,
            InvocationBudget::with_limits(exact),
        )
        .compile()
        .map(|_| ())
        .unwrap();
    }

    // The public lib entry point must opt into the same Phase-B path rather
    // than silently retaining the legacy unbudgeted wrapper.
    let lib_budget = InvocationBudget::new();
    crate::compile_source_with_options_and_budget(
        &source,
        TargetOs::LinuxX86_64,
        cpu_for(&format!("{prefix}_lib")),
        OptTier::O2,
        None,
        lib_budget.clone(),
    )
    .map(|_| ())
    .unwrap();
    let lib = lib_budget.snapshot();
    assert!(lib.4 > frontend.4, "lib must share AST-node charges");
    assert!(lib.6 > frontend.6, "lib must share work charges");
    assert!(lib.7 > frontend.7, "lib must share allocation charges");
}

fn cache_has_profile(prefix: &str) -> bool {
    let expected = encoded_profile(prefix);
    let guard = INCREMENTAL_FUNC_CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    guard.as_ref().is_some_and(|cache| {
        cache.buckets.values().flatten().any(|slot| {
            slot.entry.cpu.profile_name == expected
        })
    })
}

#[test]
fn phase_b_e0905_stops_before_phase_c_cache_publication() {
    let prefix = "r24_phase_c_stop";
    let base = source_program(prefix);
    let cpu = cpu_for(prefix);
    assert!(!cache_has_profile(prefix));

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 0;
    let rejected_budget = InvocationBudget::with_limits(limits);
    let mut rejected = base.clone();
    let error = budgeted(
        &mut rejected,
        OptTier::O2,
        &cpu,
        Policy::Legacy,
        &rejected_budget,
    )
    .unwrap_err();
    assert_eq!(error.code, RESOURCE_DIAGNOSTIC_CODE);
    assert!(
        !cache_has_profile(prefix),
        "Phase B failure must not publish Phase C cache entries"
    );

    // The same fixture reaches Phase C with a healthy budget, proving that
    // the cache observation above is not simply an empty-cache false positive.
    let mut healthy = base.clone();
    let healthy_budget = InvocationBudget::new();
    budgeted(&mut healthy, OptTier::O2, &cpu, Policy::Legacy, &healthy_budget).unwrap();
    assert!(cache_has_profile(prefix));
}
