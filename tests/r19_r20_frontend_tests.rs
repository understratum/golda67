use golda::ast::TargetOs;
use golda::input_budgets::{
    BudgetErrorKind, InvocationBudget, InvocationBudgetLimits, RESOURCE_DIAGNOSTIC_CODE,
};

const MAX_STACK_SOURCE: &str =
    "fn leaf() -> int { return 1 } fn main() -> int { return @max_stack_bytes(leaf) }";

fn compile_with_work(source: &str, work: usize) -> Result<(), String> {
    let mut limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work;
    golda::compile_source_with_budget(
        source,
        TargetOs::LinuxX86_64,
        InvocationBudget::with_limits(limits),
    )
    .map(|_| ())
    .map_err(|error| error.code.to_string())
}

#[test]
fn max_stack_frontend_exhaustion_is_sticky_e0905() {
    let measured_budget = InvocationBudget::new();
    golda::compile_source_with_budget(
        MAX_STACK_SOURCE,
        TargetOs::LinuxX86_64,
        measured_budget.clone(),
    )
    .unwrap();
    let required_work = measured_budget.snapshot().6;
    assert!(required_work > 0);

    assert_eq!(compile_with_work(MAX_STACK_SOURCE, required_work), Ok(()));
    assert_eq!(compile_with_work(MAX_STACK_SOURCE, required_work + 1), Ok(()));
    assert_eq!(
        compile_with_work(MAX_STACK_SOURCE, required_work - 1),
        Err(RESOURCE_DIAGNOSTIC_CODE.to_string())
    );

    let mut limits = InvocationBudgetLimits::default();
    limits.ctfe_work = required_work - 1;
    let budget = InvocationBudget::with_limits(limits);
    let first = golda::compile_source_with_budget(
        MAX_STACK_SOURCE,
        TargetOs::LinuxX86_64,
        budget.clone(),
    )
    .map(|_| ())
    .map_err(|error| error.code.to_string());
    assert_eq!(first, Err(RESOURCE_DIAGNOSTIC_CODE.to_string()));
    let sticky = budget.failure().unwrap();
    assert_eq!(sticky.kind, BudgetErrorKind::CtfeWork);

    // Reusing the invocation handle must not reset the failure or turn a later
    // compile into an ordinary successful/empty result.
    let repeated = golda::compile_source_with_budget(
        MAX_STACK_SOURCE,
        TargetOs::LinuxX86_64,
        budget.clone(),
    )
    .map(|_| ())
    .map_err(|error| error.code.to_string());
    assert_eq!(repeated, Err(RESOURCE_DIAGNOSTIC_CODE.to_string()));
    assert_eq!(budget.failure(), Some(sticky));
}
