#![forbid(unsafe_code)]

use golda::ast::{CompiledProgram, OptTier, SirExpr, SirStmt};
use golda::input_budgets::{
    BudgetErrorKind, InvocationBudget, InvocationBudgetLimits,
};
use golda::verified::VerifiedRevision;

fn source() -> CompiledProgram {
    golda::compile_to_sir_with_tier(
        "pure fn f(x: int) -> int { return x }\n\
         pure fn g(y: int) -> int { return y }\n\
         fn main() -> int { return f(0) + g(0) }",
        OptTier::O0,
    )
    .unwrap()
}

fn limits_with_nodes(value: usize) -> InvocationBudgetLimits {
    let mut limits = InvocationBudgetLimits::default();
    limits.ast_nodes = value;
    limits
}

fn limits_with_work(value: usize) -> InvocationBudgetLimits {
    let mut limits = InvocationBudgetLimits::default();
    limits.ctfe_work = value;
    limits
}

#[test]
fn budgeted_verifier_is_differential_and_charges_both_axes() {
    let program = source();
    let legacy = golda::sir_verify::verify_program_with_stats(&program).unwrap();
    let budget = InvocationBudget::new();
    let budgeted =
        golda::sir_verify::verify_program_with_stats_with_budget(&program, &budget).unwrap();

    assert_eq!(format!("{:?}", legacy), format!("{:?}", budgeted));
    let snapshot = budget.snapshot();
    assert!(snapshot.4 > 0, "verifier AST-node charge");
    assert!(snapshot.6 > 0, "verifier work charge");
    assert!(budget.failure().is_none());
}

#[test]
fn budgeted_revision_preserves_structural_call_edges() {
    // Runtime arguments keep these user calls as SIR Call nodes.
    let program = golda::compile_to_sir_with_tier(
        "fn f2(n:int)->int{return n+2}\n\
         fn f1(n:int)->int{return f2(n)+1}\n\
         fn main()->int{let mut s=0\n\
         let mut i=0\n\
         while i<2 {s=s+f1(i)\n\
         i=i+1\n}\n\
         return s}\n",
        OptTier::O0,
    )
    .unwrap();
    let legacy = VerifiedRevision::new(program.clone()).unwrap();
    assert_eq!(
        legacy.call_edges(),
        &[
            ("f1".to_string(), "f2".to_string()),
            ("main".to_string(), "f1".to_string()),
        ]
    );

    let budget = InvocationBudget::new();
    let budgeted = VerifiedRevision::new_with_budget(program, &budget).unwrap();
    assert_eq!(budgeted.call_edges(), legacy.call_edges());

    // Exercise the commit path as well as direct budgeted construction.
    let mut transaction = legacy.edit();
    transaction.program_mut_with_budget(&budget).unwrap();
    let committed = transaction.commit_with_budget(&budget).unwrap();
    assert_eq!(committed.call_edges(), legacy.call_edges());
}

#[test]
fn verifier_node_and_work_boundaries_are_exact_and_sticky() {
    let program = source();
    let measured = InvocationBudget::new();
    golda::sir_verify::verify_program_with_stats_with_budget(&program, &measured).unwrap();
    let measured_snapshot = measured.snapshot();
    let nodes = measured_snapshot.4;
    let work = measured_snapshot.6;
    assert!(nodes > 0 && work > 0);

    for (axis, kind) in [
        (0, BudgetErrorKind::AstNodes),
        (1, BudgetErrorKind::CtfeWork),
    ] {
        let measured_value = if axis == 0 { nodes } else { work };
        for delta in [-1isize, 0, 1] {
            let value = (measured_value as isize + delta) as usize;
            let limits = if axis == 0 {
                limits_with_nodes(value)
            } else {
                limits_with_work(value)
            };
            let budget = InvocationBudget::with_limits(limits);
            let result =
                golda::sir_verify::verify_program_with_stats_with_budget(&program, &budget);
            if delta < 0 {
                let error = result.unwrap_err();
                assert_eq!(error.code, "E0905", "axis {axis}, delta {delta}");
                assert_eq!(budget.failure().unwrap().kind, kind);
                let first_snapshot = budget.snapshot();
                let first_failure = budget.failure();
                let second = golda::sir_verify::verify_program_with_stats_with_budget(
                    &program, &budget,
                )
                .unwrap_err();
                assert_eq!(second.code, "E0905");
                assert_eq!(budget.snapshot(), first_snapshot);
                assert_eq!(budget.failure(), first_failure);
            } else {
                result.unwrap();
                assert!(budget.failure().is_none(), "axis {axis}, delta {delta}");
            }
        }
    }
}

#[test]
fn clone_and_commit_share_the_same_invocation_budget() {
    let baseline = VerifiedRevision::new(source()).unwrap();
    let budget = InvocationBudget::new();
    let mut transaction = baseline.edit();
    transaction.program_mut_with_budget(&budget).unwrap();
    let after_clone = budget.snapshot();
    assert!(after_clone.4 > 0);
    assert!(after_clone.6 > 0);

    let next = transaction.commit_with_budget(&budget).unwrap();
    assert!(!baseline.same_revision(&next));
    let after_commit = budget.snapshot();
    assert!(after_commit.4 > after_clone.4);
    assert!(after_commit.6 > after_clone.6);
    assert!(budget.failure().is_none());
}

#[test]
fn untouched_budgeted_commit_shares_the_baseline_without_verifier_charges() {
    let baseline = VerifiedRevision::new(source()).unwrap();
    let budget = InvocationBudget::new();
    let next = baseline.edit().commit_with_budget(&budget).unwrap();
    assert!(baseline.same_revision(&next));
    let snapshot = budget.snapshot();
    assert_eq!(snapshot.4, 0);
    assert_eq!(snapshot.6, 0);
    assert!(budget.failure().is_none());
}

#[test]
fn invalid_candidate_is_rejected_without_publishing_or_poisoning_a_healthy_budget() {
    let baseline = VerifiedRevision::new(source()).unwrap();
    let before = format!("{:?}", baseline.program());
    let budget = InvocationBudget::new();
    let mut transaction = baseline.edit();
    transaction
        .program_mut_with_budget(&budget)
        .unwrap()
        .funcs[0]
        .body = vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];

    let error = transaction
        .commit_with_budget(&budget)
        .err()
        .expect("invalid candidate must be rejected");
    assert_eq!(error.code, "E0901");
    assert!(budget.failure().is_none());
    assert_eq!(format!("{:?}", baseline.program()), before);
}

#[test]
fn poisoned_budget_precedes_candidate_validation_and_cannot_publish() {
    let baseline = VerifiedRevision::new(source()).unwrap();
    let budget = InvocationBudget::with_limits(limits_with_nodes(0));
    assert!(budget.charge_ast_node().is_err());

    let error = baseline
        .edit()
        .commit_with_budget(&budget)
        .err()
        .expect("a poisoned budget must reject commit");
    assert_eq!(error.code, "E0905");
    assert_eq!(budget.failure().unwrap().kind, BudgetErrorKind::AstNodes);
    assert!(baseline.edit().commit_with_budget(&budget).is_err());
}
