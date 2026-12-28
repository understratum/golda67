#![forbid(unsafe_code)]

use golda::ast::TargetOs;
use golda::frontend::SinglePassCompiler;
use golda::input_budgets::{InvocationBudget, InvocationBudgetLimits};

fn compile_with_limits(source: &str, limits: InvocationBudgetLimits) -> Result<(), String> {
    SinglePassCompiler::new_with_budget(
        source,
        TargetOs::LinuxX86_64,
        InvocationBudget::with_limits(limits),
    )
    .compile_unoptimized()
    .map(|_| ())
    .map_err(|diagnostic| diagnostic.code.to_string())
}

fn compile_allocation_and_work(source: &str) -> (u64, usize) {
    let budget = InvocationBudget::new();
    SinglePassCompiler::new_with_budget(source, TargetOs::LinuxX86_64, budget.clone())
        .compile_unoptimized()
        .unwrap();
    let snapshot = budget.snapshot();
    (snapshot.7, snapshot.6)
}

#[test]
fn injected_source_limit_is_exact_and_fail_closed() {
    let source = "fn main() -> int { return 0 }";
    let mut limits = InvocationBudgetLimits::default();
    limits.source_bytes = source.len() as u64;
    assert_eq!(compile_with_limits(source, limits), Ok(()));

    limits.source_bytes = source.len() as u64 - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn frontend_perfect_hash_boundaries_are_exact() {
    let source = "fn main() -> int { return @perfect_hash(\"a\", \"x\", \"y\") }";
    let mut limits = InvocationBudgetLimits::default();
    limits.perfect_hash_keys = 2;
    limits.perfect_hash_key_bytes = 2;
    assert_eq!(compile_with_limits(source, limits), Ok(()));

    limits.perfect_hash_keys = 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));

    limits.perfect_hash_keys = 2;
    limits.perfect_hash_key_bytes = 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn lexer_token_limit_is_exact_and_shared() {
    use golda::lexer::{Lexer, TokenKind};

    let mut limits = InvocationBudgetLimits::default();
    limits.tokens = 2;
    let budget = InvocationBudget::with_limits(limits);
    let mut lexer = Lexer::new_with_budget("a b", budget);
    assert!(matches!(lexer.next_token().unwrap().kind, TokenKind::Ident(_)));
    assert!(matches!(lexer.next_token().unwrap().kind, TokenKind::Ident(_)));
    assert!(matches!(lexer.next_token().unwrap().kind, TokenKind::Eof));

    limits.tokens = 1;
    let budget = InvocationBudget::with_limits(limits);
    let mut lexer = Lexer::new_with_budget("a b", budget);
    assert!(lexer.next_token().is_ok());
    assert_eq!(lexer.next_token().unwrap_err().code, "E0905");
}

#[test]
fn cyclic_and_overflowing_type_layouts_are_refused() {
    use golda::ast::{StructDef, Type};
    use golda::input_budgets::BudgetErrorKind;
    use golda::span::Span;

    let budget = InvocationBudget::new();
    let structs = vec![StructDef {
        name: "Cycle".to_string(),
        fields: vec![("next".to_string(), Type::Struct("Cycle".to_string()))],
        span: Span::new(0, 0),
    }];
    let error = Type::Struct("Cycle".to_string())
        .checked_byte_size(&structs, &budget)
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::TypeCycle);

    let error = Type::Array(Box::new(Type::int()), usize::MAX)
        .checked_byte_size(&[], &InvocationBudget::new())
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::ArithmeticOverflow);
}

#[test]
fn parser_and_macro_limits_return_resource_diagnostics() {
    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 1;
    assert_eq!(
        compile_with_limits("fn main() -> int { return (((1))) }", limits),
        Err("E0905".to_string())
    );

    let source = "macro id(x) => x\nfn main() -> int { return id(1) }";
    assert_eq!(
        compile_with_limits(source, InvocationBudgetLimits::default()),
        Ok(())
    );
    let mut limits = InvocationBudgetLimits::default();
    limits.macro_output_bytes = 0;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn repeat_layout_limit_is_checked_before_allocation() {
    let source = "fn main() -> int { let x = [black_box(1); 2]; return 0 }";
    // Token payloads are invocation allocations too.  Measure the complete
    // boundary instead of assuming that only the repeated value is charged.
    let (total, _) = compile_allocation_and_work(source);
    assert!(total > 0);
    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = total;
    assert_eq!(compile_with_limits(source, limits), Ok(()));
    limits.allocation_bytes = total - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn nested_statement_blocks_use_the_shared_depth_limit() {
    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 8;
    let source = "fn main() -> int { ".to_string()
        + &"{".repeat(32)
        + " return 0; "
        + &"}".repeat(32)
        + " }";
    assert_eq!(compile_with_limits(&source, limits), Err("E0905".to_string()));
}

#[test]
fn resource_failure_is_not_hidden_by_a_speculative_fallback() {
    // A tiny token budget forces a lazy-syntax lookahead to fail before the
    // ordinary parser gets a chance to handle the declaration.  The compile
    // boundary must still report E0905 rather than an unrelated syntax error.
    let mut limits = InvocationBudgetLimits::default();
    limits.tokens = 4;
    let source = "pure fn helper(x: int) -> int { return x + 1 }\nfn main() -> int { return helper(1) }";
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn deeply_nested_parentheses_fail_before_stack_exhaustion() {
    let source = "fn main() -> int { return ".to_string()
        + &"(".repeat(600)
        + "1"
        + &")".repeat(600)
        + " }";
    assert_eq!(compile_with_limits(&source, InvocationBudgetLimits::default()), Err("E0905".to_string()));
}

#[test]
fn deeply_nested_parentheses_honor_a_small_guard() {
    let source = "fn main() -> int { return ".to_string()
        + &"(".repeat(100)
        + "1"
        + &")".repeat(100)
        + " }";
    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 32;
    assert_eq!(compile_with_limits(&source, limits), Err("E0905".to_string()));
}

#[test]
fn deep_but_within_budget_parentheses_remain_valid() {
    let source = "fn main() -> int { return ".to_string()
        + &"(".repeat(256)
        + "1"
        + &")".repeat(256)
        + " }";
    assert_eq!(compile_with_limits(&source, InvocationBudgetLimits::default()), Ok(()));
}

#[test]
fn deeply_nested_word_unary_operators_fail_closed() {
    let source = "fn main() -> int { return ".to_string()
        + &"not ".repeat(600)
        + "true }";
    assert_eq!(compile_with_limits(&source, InvocationBudgetLimits::default()), Err("E0905".to_string()));
}

#[test]
fn deeply_nested_layout_type_fails_closed() {
    use golda::ast::Type;
    let mut ty = Type::int();
    for _ in 0..600 {
        ty = Type::Array(Box::new(ty), 1);
    }
    let error = ty.checked_byte_size(&[], &InvocationBudget::new()).unwrap_err();
    assert_eq!(error.kind, golda::input_budgets::BudgetErrorKind::NestingDepth);
}

#[test]
fn source_preflight_does_not_charge_or_clone() {
    use golda::input_budgets::BudgetErrorKind;
    let mut limits = InvocationBudgetLimits::default();
    limits.source_bytes = 4;
    let budget = InvocationBudget::with_limits(limits);
    budget.ensure_source_capacity(4).unwrap();
    assert_eq!(budget.snapshot().0, 0);
    let error = budget.ensure_source_capacity(5).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::SourceBytes);
    assert_eq!(budget.snapshot().0, 0);
}

#[test]
fn zero_sized_huge_repeat_cannot_bypass_allocation_limit() {
    use golda::input_budgets::BudgetErrorKind;
    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 16;
    let budget = InvocationBudget::with_limits(limits);
    let error = budget.charge_allocation(usize::MAX, 0).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert_eq!(budget.snapshot().7, 0);
}

#[test]
fn outer_comment_and_nesting_guards_have_exact_boundaries() {
    use golda::lexer::Lexer;
    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 0;
    let budget = InvocationBudget::with_limits(limits);
    let mut lexer = Lexer::new_with_budget("/* outer */ x", budget);
    assert_eq!(lexer.peek().unwrap_err().code, "E0905");

    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 2;
    let budget = InvocationBudget::with_limits(limits);
    let _outer = budget.enter_nesting().unwrap();
    let _inner = budget.enter_nesting().unwrap();
    assert_eq!(budget.snapshot().5, 2);
}

#[test]
fn sir_entry_point_reports_resource_error_without_needing_source_clone() {
    use golda::ast::OptTier;
    let source = "fn main() -> int { return 0 }";
    let mut limits = InvocationBudgetLimits::default();
    limits.source_bytes = source.len() as u64 - 1;
    let error = golda::compile_to_sir_with_tier_and_budget(
        source,
        OptTier::O0,
        InvocationBudget::with_limits(limits),
    )
    .unwrap_err();
    assert!(error.contains("E0905"), "{error}");
}

#[test]
fn comptime_value_worklist_is_charged_before_reservation() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    let value = ComptimeVal::Array(vec![ComptimeVal::Int(1); 8]);
    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 1;
    limits.ast_nodes = 1_000;
    let budget = InvocationBudget::with_limits(limits);
    let error = value.checked_allocation_size(&budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert_eq!(budget.snapshot().7, 0);
}

#[test]
fn first_resource_failure_is_sticky_across_later_operations() {
    use golda::input_budgets::{BudgetError, BudgetErrorKind};
    let mut limits = InvocationBudgetLimits::default();
    limits.tokens = 0;
    let budget = InvocationBudget::with_limits(limits);
    let first = budget.charge_tokens(1).unwrap_err();
    assert_eq!(first.kind, BudgetErrorKind::Tokens);
    let later = budget.charge_ctfe_work(usize::MAX).unwrap_err();
    assert_eq!(later, first);
    let nesting = budget.enter_nesting().unwrap_err();
    assert_eq!(nesting, first);
    let diagnostic = budget.resource_diagnostic(
        golda::span::Span::new(0, 0),
        &BudgetError::overflow("later failure must not replace the first"),
    );
    assert_eq!(diagnostic.code, "E0905");
    assert_eq!(budget.failure(), Some(first));
}

#[test]
fn deep_valid_unary_expression_survives_public_compilation() {
    let source = "fn main() -> int { return ".to_string()
        + &"- ".repeat(200)
        + "black_box(1) }";
    let artifact = golda::compile_source_with_options(
        &source,
        TargetOs::LinuxX86_64,
        golda::cpu::CpuFeatures::baseline(),
        golda::ast::OptTier::O0,
        None,
    )
    .unwrap();
    assert!(!artifact.bytes.is_empty());
}

#[test]
fn literal_ctfe_repeat_charge_is_exact_before_cloning() {
    use golda::ast::ComptimeVal;
    let source = "fn main() -> int { let x = [1; 2]; return 0 }";
    let value = ComptimeVal::Int(1);
    let value_size = value
        .checked_allocation_size(&InvocationBudget::new())
        .unwrap();
    let worklist_bytes = std::mem::size_of::<(&ComptimeVal, usize)>();
    // One measurement worklist slot, the array's local layout, and two
    // complete cloned ComptimeVal payloads.  The full invocation also charges
    // lexer-owned token payloads, so measure that complete boundary below.
    let repeat_charge = worklist_bytes + 2 * 8 + 2 * value_size;
    let (total, _) = compile_allocation_and_work(source);
    assert!(total as usize >= repeat_charge);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = total - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
    limits.allocation_bytes = total;
    assert_eq!(compile_with_limits(source, limits), Ok(()));
}

#[test]
fn bit_layout_rejects_huge_zero_sized_and_oversized_arrays() {
    use golda::ast::Type;
    use golda::input_budgets::{BudgetErrorKind, InvocationBudget};
    let huge = Type::Array(Box::new(Type::Void), usize::MAX);
    let error = huge.checked_bit_size(&[], &InvocationBudget::new()).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 7;
    let error = Type::int()
        .checked_bit_size(&[], &InvocationBudget::with_limits(limits))
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
}

#[test]
fn macro_definition_and_argument_capture_share_budget() {
    let source = "macro id(x) => x\nfn main() -> int { return id(1) }";
    let mut limits = InvocationBudgetLimits::default();
    limits.macro_capture_bytes = 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
    limits.macro_capture_bytes = 2;
    assert_eq!(compile_with_limits(source, limits), Ok(()));
}

#[test]
fn comptime_type_derivation_checks_depth_before_traversal() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;

    let mut value = ComptimeVal::Int(1);
    for _ in 0..600 {
        value = ComptimeVal::Array(vec![value]);
    }
    let mut limits = InvocationBudgetLimits::default();
    limits.nesting_depth = 16;
    let budget = InvocationBudget::with_limits(limits);
    let error = value.to_type_with_budget(&budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::NestingDepth);

    let value = ComptimeVal::Array(vec![ComptimeVal::Int(1), ComptimeVal::Int(3)]);
    let budget = InvocationBudget::new();
    assert_eq!(value.to_type_with_budget(&budget).unwrap(), value.to_type());
}

#[test]
fn struct_preflight_charges_fields_before_reading_names() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;

    let value = ComptimeVal::Struct(
        "S".to_string(),
        (0..8).map(|i| (format!("field{i}"), ComptimeVal::Int(i))).collect(),
    );
    let mut limits = InvocationBudgetLimits::default();
    limits.ast_nodes = 1;
    let budget = InvocationBudget::with_limits(limits);
    let error = value.checked_allocation_size(&budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AstNodes);
    assert_eq!(budget.snapshot().4, 1);
    assert_eq!(
        budget.snapshot().7 as usize,
        std::mem::size_of::<(&ComptimeVal, usize)>()
    );
}

#[test]
fn nested_type_layout_depth_boundary_is_exact() {
    use golda::ast::Type;
    use golda::input_budgets::BudgetErrorKind;

    let mut ty = Type::int();
    for _ in 0..8 {
        ty = Type::Array(Box::new(ty), 1);
    }
    let mut limits = InvocationBudgetLimits::default();
    // The base int plus eight array nodes occupy nine levels.
    limits.nesting_depth = 9;
    assert!(ty.checked_byte_size(&[], &InvocationBudget::with_limits(limits)).is_ok());
    limits.nesting_depth = 8;
    let error = ty
        .checked_byte_size(&[], &InvocationBudget::with_limits(limits))
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::NestingDepth);
}

#[test]
fn nested_macro_budgets_have_exact_shared_boundaries() {
    let source = "macro id(x) => x\nmacro wrap(x) => id(x)\nfn main() -> int { return wrap(1) }";
    let budget = InvocationBudget::with_limits(InvocationBudgetLimits::default());
    SinglePassCompiler::new_with_budget(
        source,
        TargetOs::LinuxX86_64,
        budget.clone(),
    )
    .compile_unoptimized()
    .unwrap();
    let snapshot = budget.snapshot();
    assert!(snapshot.1 > 0 && snapshot.2 > 0 && snapshot.3 > 0);

    for over_limit in [false, true] {
        let mut limits = InvocationBudgetLimits::default();
        limits.macro_output_bytes = snapshot.1 - u64::from(over_limit);
        let expected = if over_limit { Err("E0905".to_string()) } else { Ok(()) };
        assert_eq!(compile_with_limits(source, limits), expected);

        limits = InvocationBudgetLimits::default();
        limits.macro_capture_bytes = snapshot.2 - u64::from(over_limit);
        assert_eq!(compile_with_limits(source, limits), expected);

        limits = InvocationBudgetLimits::default();
        limits.tokens = snapshot.3 - usize::from(over_limit);
        assert_eq!(compile_with_limits(source, limits), expected);
    }
}

#[test]
fn type_derivation_charges_iterative_allocations_at_the_boundary() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;

    let value = ComptimeVal::Array(vec![ComptimeVal::Int(1), ComptimeVal::Int(3)]);
    let measurement = InvocationBudget::new();
    value.to_type_with_budget(&measurement).unwrap();
    let total = measurement.snapshot().7;
    assert!(total > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = total;
    assert!(value
        .to_type_with_budget(&InvocationBudget::with_limits(limits))
        .is_ok());

    limits.allocation_bytes = total - 1;
    let error = value
        .to_type_with_budget(&InvocationBudget::with_limits(limits))
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);

    // Isolate the second traversal: preflight and the owned-graph charge must
    // fit, while the first worklist reservation must be rejected without
    // growing the allocation counter any further.
    let preflight = InvocationBudget::new();
    let owned_size = value.checked_allocation_size(&preflight).unwrap();
    let before_type_traversal = preflight.snapshot().7 + owned_size as u64;
    limits.allocation_bytes = before_type_traversal;
    let budget = InvocationBudget::with_limits(limits);
    let error = value.to_type_with_budget(&budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert_eq!(budget.snapshot().7, before_type_traversal);
}

#[test]
fn direct_budget_apis_preserve_the_first_resource_failure() {
    use golda::ast::ComptimeVal;
    use golda::comptime_mega::{synthesize_perfect_hash_with_budget, PerfectHashError};
    use golda::input_budgets::BudgetErrorKind;

    let mut limits = InvocationBudgetLimits::default();
    limits.tokens = 0;
    limits.nesting_depth = 0;
    limits.perfect_hash_keys = 0;
    let budget = InvocationBudget::with_limits(limits);
    let first = budget.charge_tokens(1).unwrap_err();
    assert_eq!(first.kind, BudgetErrorKind::Tokens);

    let error = ComptimeVal::Int(1)
        .checked_allocation_size(&budget)
        .unwrap_err();
    assert_eq!(error, first);
    let error = synthesize_perfect_hash_with_budget(&["a".to_string()], &budget)
        .unwrap_err();
    assert!(matches!(error, PerfectHashError::Resource(ref error) if *error == first));
}

#[test]
fn budgeted_std_scanner_charges_before_worklist_growth() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    use golda::stdlib::StdFn;

    let args = vec![ComptimeVal::Array(vec![ComptimeVal::Int(1); 4])];
    let measurement = InvocationBudget::new();
    assert_eq!(
        StdFn::ArraySum
            .eval_comptime_with_budget(&args, &measurement)
            .unwrap(),
        Some(ComptimeVal::Int(4))
    );
    let allocation = measurement.snapshot().7;
    assert!(allocation > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    assert!(StdFn::ArraySum
        .eval_comptime_with_budget(&args, &InvocationBudget::with_limits(limits))
        .unwrap()
        .is_some());

    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let error = StdFn::ArraySum
        .eval_comptime_with_budget(&args, &budget)
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert!(budget.snapshot().7 < allocation);
}

#[test]
fn budgeted_get_or_charges_the_complete_recursive_clone() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    use golda::stdlib::StdFn;

    let args = vec![
        ComptimeVal::Array(vec![ComptimeVal::Array(vec![ComptimeVal::Str(
            "payload".to_string(),
        )])]),
        ComptimeVal::Int(0),
        ComptimeVal::Int(0),
    ];
    let measurement = InvocationBudget::new();
    let expected = StdFn::GetOr
        .eval_comptime_with_budget(&args, &measurement)
        .unwrap();
    assert!(matches!(expected, Some(ComptimeVal::Array(_))));
    let allocation = measurement.snapshot().7;
    let work = measurement.snapshot().6;

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    limits.ctfe_work = work;
    assert_eq!(
        StdFn::GetOr
            .eval_comptime_with_budget(&args, &InvocationBudget::with_limits(limits))
            .unwrap(),
        expected
    );

    limits.allocation_bytes = allocation - 1;
    let error = StdFn::GetOr
        .eval_comptime_with_budget(&args, &InvocationBudget::with_limits(limits))
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
}

#[test]
fn budgeted_string_result_is_charged_before_its_allocation() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    use golda::stdlib::StdFn;

    let args = vec![ComptimeVal::Str("  x  ".to_string())];
    let measurement = InvocationBudget::new();
    assert_eq!(
        StdFn::StrTrim
            .eval_comptime_with_budget(&args, &measurement)
            .unwrap(),
        Some(ComptimeVal::Str("x".to_string()))
    );
    let allocation = measurement.snapshot().7;
    let work = measurement.snapshot().6;
    assert!(allocation > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    limits.ctfe_work = work;
    assert!(StdFn::StrTrim
        .eval_comptime_with_budget(&args, &InvocationBudget::with_limits(limits))
        .unwrap()
        .is_some());

    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let error = StdFn::StrTrim
        .eval_comptime_with_budget(&args, &budget)
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert_eq!(budget.snapshot().7, 0);
}

#[test]
fn budgeted_std_work_is_shared_and_numeric_loops_are_charged() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    use golda::stdlib::StdFn;

    let args = vec![ComptimeVal::Int(-1)];
    let measurement = InvocationBudget::new();
    StdFn::Abs
        .eval_comptime_with_budget(&args, &measurement)
        .unwrap();
    let work = measurement.snapshot().6;
    let mut limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work;
    let budget = InvocationBudget::with_limits(limits);
    assert!(StdFn::Abs
        .eval_comptime_with_budget(&args, &budget)
        .unwrap()
        .is_some());
    let error = StdFn::Abs
        .eval_comptime_with_budget(&args, &budget)
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::CtfeWork);

    let pow_args = vec![ComptimeVal::Int(2), ComptimeVal::Int(3)];
    let measurement = InvocationBudget::new();
    StdFn::Pow
        .eval_comptime_with_budget(&pow_args, &measurement)
        .unwrap();
    let work = measurement.snapshot().6;
    limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work - 1;
    let error = StdFn::Pow
        .eval_comptime_with_budget(&pow_args, &InvocationBudget::with_limits(limits))
        .unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::CtfeWork);
}

#[test]
fn budgeted_crc_rounds_are_charged_at_exact_boundaries() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;
    use golda::stdlib::StdFn;

    let cases = [
        (StdFn::Crc32Int, vec![ComptimeVal::Int(0x0123_4567_89ab_cdef)]),
        (StdFn::Crc32c, vec![ComptimeVal::Str("crc-rounds".to_string())]),
    ];
    for (func, args) in cases {
        let measurement = InvocationBudget::new();
        assert!(func
            .eval_comptime_with_budget(&args, &measurement)
            .unwrap()
            .is_some());
        let work = measurement.snapshot().6;
        assert!(work > 0);

        let mut limits = InvocationBudgetLimits::default();
        limits.ctfe_work = work;
        assert!(func
            .eval_comptime_with_budget(&args, &InvocationBudget::with_limits(limits.clone()))
            .unwrap()
            .is_some());

        limits.ctfe_work = work - 1;
        let budget = InvocationBudget::with_limits(limits);
        let error = func
            .eval_comptime_with_budget(&args, &budget)
            .unwrap_err();
        assert_eq!(error.kind, BudgetErrorKind::CtfeWork);
        assert!(budget.failure().is_some());
    }
}

#[test]
fn layout_cycle_set_charges_growth_and_preserves_lawful_reuse() {
    use golda::ast::{StructDef, Type};
    use golda::input_budgets::BudgetErrorKind;
    use golda::span::Span;

    let structs = vec![
        StructDef {
            name: "Leaf".to_string(),
            fields: vec![("value".to_string(), Type::int())],
            span: Span::new(0, 0),
        },
        StructDef {
            name: "Pair".to_string(),
            fields: vec![
                ("left".to_string(), Type::Struct("Leaf".to_string())),
                ("right".to_string(), Type::Struct("Leaf".to_string())),
            ],
            span: Span::new(0, 0),
        },
    ];
    let ty = Type::Struct("Pair".to_string());
    let measurement = InvocationBudget::new();
    assert!(ty.checked_byte_size(&structs, &measurement).is_ok());
    let allocation = measurement.snapshot().7;
    assert!(allocation > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    assert!(ty
        .checked_byte_size(&structs, &InvocationBudget::with_limits(limits))
        .is_ok());

    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let error = ty.checked_byte_size(&structs, &budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
    assert!(budget.snapshot().7 < allocation);
}

#[test]
fn format_template_parser_charges_allocation_and_work_at_exact_boundaries() {
    use golda::comptime_mega::{
        parse_fmt_template, parse_fmt_template_with_budget, FmtTemplateError,
    };
    use golda::input_budgets::BudgetErrorKind;

    let template = "a{{b}}={1 + 2}!";
    let measurement = InvocationBudget::new();
    let expected = parse_fmt_template_with_budget(template, &measurement).unwrap();
    assert_eq!(expected, parse_fmt_template(template).unwrap());
    let allocation = measurement.snapshot().7;
    let work = measurement.snapshot().6;
    assert!(allocation > 0 && work > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    limits.ctfe_work = work;
    assert!(parse_fmt_template_with_budget(
        template,
        &InvocationBudget::with_limits(limits),
    )
    .is_ok());

    limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation - 1;
    let budget = InvocationBudget::with_limits(limits);
    let error = parse_fmt_template_with_budget(template, &budget).unwrap_err();
    assert!(matches!(
        error,
        FmtTemplateError::Resource(ref error) if error.kind == BudgetErrorKind::AllocationBytes
    ));
    assert!(budget.failure().is_some());

    limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work - 1;
    let error = parse_fmt_template_with_budget(
        template,
        &InvocationBudget::with_limits(limits),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        FmtTemplateError::Resource(ref error) if error.kind == BudgetErrorKind::CtfeWork
    ));
}

#[test]
fn fmt_intrinsic_uses_shared_allocation_and_work_budget() {
    let source = "fn main() -> int { let text = @fmt(\"value={1}\"); return 0 }";
    let (allocation, work) = compile_allocation_and_work(source);
    assert!(allocation > 0 && work > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    limits.ctfe_work = work;
    assert_eq!(compile_with_limits(source, limits), Ok(()));

    limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));

    limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

#[test]
fn comptime_split_at_charges_scan_and_result_clone() {
    let source = "fn main() -> int { let text = @comptime_split_at(\"a,b\", \",\", 1); return 0 }";
    let (allocation, work) = compile_allocation_and_work(source);
    assert!(allocation > 0 && work > 0);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation;
    limits.ctfe_work = work;
    assert_eq!(compile_with_limits(source, limits), Ok(()));

    limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = allocation - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));

    limits = InvocationBudgetLimits::default();
    limits.ctfe_work = work - 1;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
}

static PHASE4_NEXT_DIR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Phase4TempDir(std::path::PathBuf);

impl Phase4TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "golda_phase4a_{label}_{}_{}",
            std::process::id(),
            PHASE4_NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Phase4TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn phase4_file_limits() -> InvocationBudgetLimits {
    let mut limits = InvocationBudgetLimits::default();
    // File invocations charge raw module sources, rather than charging the
    // bundled copy a second time.  Use the existing aggregate import ceiling.
    limits.source_bytes = golda::input_budgets::INVOCATION_IMPORT_SOURCE_MAX_BYTES;
    limits
}

fn phase4_compile_file(
    path: &std::path::Path,
    budget: InvocationBudget,
) -> Result<golda::BuildArtifact, String> {
    golda::compile_file_with_options_and_budget(
        path,
        golda::ast::TargetOs::LinuxX86_64,
        golda::cpu::CpuFeatures::baseline(),
        golda::ast::OptTier::O0,
        None,
        budget,
    )
}

#[test]
fn multi_module_tokens_ast_and_ctfe_have_exact_shared_boundaries() {
    let dir = Phase4TempDir::new("multi");
    let entry_source = "import \"a\"\nimport \"b\"\nfn main() -> int { return A + B }\n";
    let a_source = "comptime fn a(x: int) -> int { return x + 1 }\nconst A = a(1)\n";
    let b_source = "comptime fn b(x: int) -> int { return x + 2 }\nconst B = b(1)\n";
    let one_source = "import \"a\"\nfn main() -> int { return A }\n";
    let entry = dir.0.join("entry.gld");
    std::fs::write(&entry, entry_source).unwrap();
    std::fs::write(dir.0.join("a.gld"), a_source).unwrap();
    std::fs::write(dir.0.join("b.gld"), b_source).unwrap();
    let one = dir.0.join("one.gld");
    std::fs::write(&one, one_source).unwrap();

    let measurement_budget = InvocationBudget::new_for_imports();
    let measurement = phase4_compile_file(&entry, measurement_budget.clone()).unwrap();
    let snapshot = measurement_budget.snapshot();
    assert_eq!(
        golda::input_budgets::INVOCATION_IMPORT_SOURCE_MAX_BYTES,
        golda::input_budgets::IMPORT_AGGREGATE_MAX_BYTES
    );
    let one_budget = InvocationBudget::new_for_imports();
    phase4_compile_file(&one, one_budget.clone()).unwrap();
    let one_snapshot = one_budget.snapshot();

    // The second module adds real lexer, parser/type and CTFE work; it does
    // not receive a fresh allowance of its own.
    assert!(snapshot.3 > one_snapshot.3, "tokens: {snapshot:?} vs {one_snapshot:?}");
    assert!(snapshot.4 > one_snapshot.4, "AST/type nodes: {snapshot:?} vs {one_snapshot:?}");
    assert!(snapshot.6 > one_snapshot.6, "CTFE: {snapshot:?} vs {one_snapshot:?}");
    assert!(snapshot.6 > 0);
    // Raw module bytes are charged once; the bundled copy is not charged again.
    assert_eq!(
        snapshot.0 as usize,
        entry_source.len() + a_source.len() + b_source.len()
    );

    for counter in 0..3 {
        let exact = match counter {
            0 => snapshot.3,
            1 => snapshot.4,
            _ => snapshot.6,
        };
        let mut limits = phase4_file_limits();
        match counter {
            0 => limits.tokens = exact,
            1 => limits.ast_nodes = exact,
            _ => limits.ctfe_work = exact,
        }
        let budget = InvocationBudget::with_limits(limits);
        let artifact = phase4_compile_file(&entry, budget.clone()).unwrap();
        assert_eq!(artifact.bytes.as_slice(), measurement.bytes.as_slice());
        let actual = match counter {
            0 => budget.snapshot().3,
            1 => budget.snapshot().4,
            _ => budget.snapshot().6,
        };
        assert_eq!(actual, exact);

        // N units of work fit exactly; N units with a limit of N-1 is the
        // one-unit-over aggregate rejection case.
        let mut over = phase4_file_limits();
        match counter {
            0 => over.tokens = exact - 1,
            1 => over.ast_nodes = exact - 1,
            _ => over.ctfe_work = exact - 1,
        }
        let error = phase4_compile_file(
            &entry,
            InvocationBudget::with_limits(over),
        )
        .err()
        .expect("over-limit compilation must fail");
        assert!(error.contains("E0905"), "counter {counter}: {error}");
    }

    let mut exact_source = phase4_file_limits();
    exact_source.source_bytes = snapshot.0;
    let budget = InvocationBudget::with_limits(exact_source);
    let artifact = phase4_compile_file(&entry, budget.clone()).unwrap();
    assert_eq!(artifact.bytes.as_slice(), measurement.bytes.as_slice());
    assert_eq!(budget.snapshot().0, snapshot.0);
    exact_source.source_bytes -= 1;
    let error = phase4_compile_file(
        &entry,
        InvocationBudget::with_limits(exact_source),
    )
    .err()
    .expect("over-limit source compilation must fail");
    assert!(error.contains("E0905"), "aggregate source: {error}");
}

#[test]
fn repeated_and_cyclic_imports_do_not_amplify_shared_work() {
    let canonical_dir = Phase4TempDir::new("canonical");
    let repeated_dir = Phase4TempDir::new("repeated");
    let shared_source =
        "comptime fn shared_value(x: int) -> int { return x + 3 }\nconst SHARED = shared_value(0)\n";
    let left_source = "import \"shared\"\nimport \"entry\"\ncomptime fn left_value(x: int) -> int { return x + 1 }\nconst LEFT = left_value(0)\n";
    let right_source = "import \"shared\"\ncomptime fn right_value(x: int) -> int { return x + 2 }\nconst RIGHT = right_value(0)\n";
    let main_source = "fn main() -> int { return LEFT + RIGHT + SHARED }\n";
    let canonical_entry = format!("import \"left\"\nimport \"right\"\n{main_source}");
    let repeated_entry = format!(
        "import \"left\"\nimport \"left\"\nimport \"right\"\nimport \"shared\"\nimport \"entry\"\n{main_source}"
    );

    for (dir, entry_source) in [
        (&canonical_dir, canonical_entry.as_str()),
        (&repeated_dir, repeated_entry.as_str()),
    ] {
        std::fs::write(dir.0.join("entry.gld"), entry_source).unwrap();
        std::fs::write(dir.0.join("shared.gld"), shared_source).unwrap();
        std::fs::write(dir.0.join("left.gld"), left_source).unwrap();
        std::fs::write(dir.0.join("right.gld"), right_source).unwrap();
    }

    let canonical_budget = InvocationBudget::new_for_imports();
    let canonical = phase4_compile_file(&canonical_dir.0.join("entry.gld"), canonical_budget.clone())
        .unwrap();
    let repeated_budget = InvocationBudget::new_for_imports();
    let repeated = phase4_compile_file(&repeated_dir.0.join("entry.gld"), repeated_budget.clone())
        .unwrap();
    let canonical_snapshot = canonical_budget.snapshot();
    let repeated_snapshot = repeated_budget.snapshot();

    // The visited set suppresses duplicate and back edges exactly as before;
    // they do not produce another copy of declarations or another CTFE pass.
    assert_eq!(canonical.bytes.as_slice(), repeated.bytes.as_slice());
    assert_eq!(
        (canonical_snapshot.3, canonical_snapshot.4, canonical_snapshot.6),
        (repeated_snapshot.3, repeated_snapshot.4, repeated_snapshot.6)
    );
    assert!(canonical_snapshot.3 > 0 && canonical_snapshot.4 > 0 && canonical_snapshot.6 > 0);
    assert_eq!(
        repeated_snapshot.0,
        canonical_snapshot.0 + (repeated_entry.len() - canonical_entry.len()) as u64
    );

    // Even with the larger raw entry buffer, the same token boundary accepts
    // the repeated/cyclic graph and produces the same artifact bytes.
    let mut limits = phase4_file_limits();
    limits.tokens = canonical_snapshot.3;
    let budget = InvocationBudget::with_limits(limits);
    let artifact = phase4_compile_file(&repeated_dir.0.join("entry.gld"), budget.clone()).unwrap();
    assert_eq!(artifact.bytes.as_slice(), canonical.bytes.as_slice());
    assert_eq!(budget.snapshot().3, canonical_snapshot.3);
}

#[test]
fn phase4b_nested_repeat_boundaries_are_exact_and_shared() {
    let source = "fn main() -> int { let x = [[1; 2]; 3]; return 0 }";
    let run = |limits: InvocationBudgetLimits| {
        let budget = InvocationBudget::with_limits(limits);
        let result = SinglePassCompiler::new_with_budget(
            source,
            TargetOs::LinuxX86_64,
            budget.clone(),
        )
        .compile_unoptimized()
        .map(|_| ())
        .map_err(|diagnostic| diagnostic.code.to_string());
        (result, budget.snapshot().7)
    };

    let (result, total) = run(InvocationBudgetLimits::default());
    assert_eq!(result, Ok(()));
    assert!(total > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.allocation_bytes = total;
    let (result, actual) = run(exact);
    assert_eq!(result, Ok(()));
    assert_eq!(actual, total, "nested repeats must share one aggregate charge");

    let mut over = InvocationBudgetLimits::default();
    over.allocation_bytes = total - 1;
    assert_eq!(run(over).0, Err("E0905".to_string()));
}

#[test]
fn phase4b_huge_repeat_and_arithmetic_overflow_do_not_allocate() {
    let source = "fn main() -> int { let x = [1; 9223372036854775807]; return 0 }";
    let budget = InvocationBudget::new();
    let error = SinglePassCompiler::new_with_budget(
        source,
        TargetOs::LinuxX86_64,
        budget.clone(),
    )
    .compile_unoptimized()
    .err()
    .expect("huge repeat must be rejected");
    assert_eq!(error.code, "E0905");

    let budget = InvocationBudget::new();
    let error = budget.charge_allocation(usize::MAX, usize::MAX).unwrap_err();
    assert_eq!(error.kind, golda::input_budgets::BudgetErrorKind::ArithmeticOverflow);
    assert_eq!(error.message, "repeat/clone byte count overflow");
    assert_eq!(budget.snapshot().7, 0);
}

#[test]
fn phase4b_decoded_string_growth_has_an_exact_boundary() {
    use golda::lexer::{Lexer, TokenKind};

    let mut exact = InvocationBudgetLimits::default();
    exact.allocation_bytes = 3;
    let budget = InvocationBudget::with_limits(exact);
    let mut lexer = Lexer::new_with_budget("\"abc\"", budget.clone());
    assert!(matches!(lexer.next_token().unwrap().kind, TokenKind::Str(ref text) if text == "abc"));
    assert_eq!(budget.snapshot().7, 3);

    let mut over = InvocationBudgetLimits::default();
    over.allocation_bytes = 2;
    let budget = InvocationBudget::with_limits(over);
    let mut lexer = Lexer::new_with_budget("\"abc\"", budget.clone());
    assert_eq!(lexer.next_token().unwrap_err().code, "E0905");
    assert_eq!(budget.snapshot().7, 0);
}

#[test]
fn phase4b_regex_resources_are_checked_before_allocation() {
    use golda::comptime_mega::{
        compile_regex_with_budget, CompiledRegex, RegexFastPath, RegexNode,
    };
    use golda::input_budgets::BudgetErrorKind;

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 0;
    let budget = InvocationBudget::with_limits(limits);
    assert!(compile_regex_with_budget("a*", &budget).is_err());
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::AllocationBytes)
    );

    let regex = CompiledRegex {
        root: RegexNode::Repeat {
            inner: Box::new(RegexNode::Empty),
            min: usize::MAX,
            max: None,
        },
        fast_path: RegexFastPath::General,
    };
    let budget = InvocationBudget::new();
    let error = regex.find_first_with_budget("x", &budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::ArithmeticOverflow);
}

#[test]
fn phase4b_perfect_hash_table_allocation_has_an_exact_boundary() {
    use golda::comptime_mega::synthesize_perfect_hash_with_budget;
    use golda::input_budgets::BudgetErrorKind;

    let keys = vec!["a".to_string(), "b".to_string()];
    let measurement = InvocationBudget::new();
    let expected = synthesize_perfect_hash_with_budget(&keys, &measurement).unwrap();
    let total = measurement.snapshot().7;
    assert!(total > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.allocation_bytes = total;
    let budget = InvocationBudget::with_limits(exact);
    let actual = synthesize_perfect_hash_with_budget(&keys, &budget).unwrap();
    assert_eq!(actual.slots, expected.slots);
    assert_eq!(budget.snapshot().7, total);

    let mut over = InvocationBudgetLimits::default();
    over.allocation_bytes = total - 1;
    let budget = InvocationBudget::with_limits(over);
    let error = synthesize_perfect_hash_with_budget(&keys, &budget).unwrap_err();
    assert!(matches!(
        error,
        golda::comptime_mega::PerfectHashError::Resource(ref error)
            if error.kind == BudgetErrorKind::AllocationBytes
    ));
}

#[test]
fn phase4b_struct_clone_charges_field_slots_and_payload() {
    use golda::ast::ComptimeVal;
    use golda::input_budgets::BudgetErrorKind;

    let value = ComptimeVal::Struct(
        "S".to_string(),
        vec![("field".to_string(), ComptimeVal::Str("payload".to_string()))],
    );
    let measurement = InvocationBudget::new();
    assert_eq!(value.clone_with_budget(&measurement).unwrap(), value);
    let total = measurement.snapshot().7;
    assert!(total > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.allocation_bytes = total;
    assert!(value
        .clone_with_budget(&InvocationBudget::with_limits(exact))
        .is_ok());

    let mut over = InvocationBudgetLimits::default();
    over.allocation_bytes = total - 1;
    let budget = InvocationBudget::with_limits(over);
    let error = value.clone_with_budget(&budget).unwrap_err();
    assert_eq!(error.kind, BudgetErrorKind::AllocationBytes);
}

#[test]
fn phase4b_import_repeat_boundaries_share_the_invocation_budget() {
    let dir = Phase4TempDir::new("phase4b-repeat");
    let entry = dir.0.join("entry.gld");
    let entry_source = "import \"a\"\nfn main() -> int { return 0 }\n";
    let imported_source = "const A = [[1; 2]; 3]\n";
    std::fs::write(&entry, entry_source).unwrap();
    std::fs::write(dir.0.join("a.gld"), imported_source).unwrap();

    let run = |limits: InvocationBudgetLimits| {
        let budget = InvocationBudget::with_limits(limits);
        let result = phase4_compile_file(&entry, budget.clone());
        (result, budget.snapshot().7, budget.snapshot().0)
    };
    let (measurement, total, source) = run(phase4_file_limits());
    let measurement = measurement.unwrap();
    assert!(total > 0);
    assert_eq!(source as usize, entry_source.len() + imported_source.len());

    let mut exact = phase4_file_limits();
    exact.allocation_bytes = total;
    let (artifact, actual, _) = run(exact);
    let artifact = artifact.unwrap();
    assert_eq!(artifact.bytes.as_slice(), measurement.bytes.as_slice());
    assert_eq!(actual, total);

    let mut over = phase4_file_limits();
    over.allocation_bytes = total - 1;
    let (error, _, _) = run(over);
    assert!(error.err().expect("over-limit import must fail").contains("E0905"));
}

#[test]
fn phase4b_regex_compile_and_match_boundaries_are_exact() {
    use golda::comptime_mega::{compile_regex, compile_regex_with_budget};
    use golda::input_budgets::BudgetErrorKind;

    let pattern = "^(ab|a)+b$";
    let measurement = InvocationBudget::new();
    let compiled = compile_regex_with_budget(pattern, &measurement).unwrap();
    let compile_snapshot = measurement.snapshot();
    assert!(compile_snapshot.6 > 0 && compile_snapshot.7 > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.ctfe_work = compile_snapshot.6;
    exact.allocation_bytes = compile_snapshot.7;
    let budget = InvocationBudget::with_limits(exact);
    let exact_compiled = compile_regex_with_budget(pattern, &budget).unwrap();
    assert_eq!(budget.snapshot().6, compile_snapshot.6);
    assert_eq!(budget.snapshot().7, compile_snapshot.7);
    assert_eq!(exact_compiled.find_first("abab"), compiled.find_first("abab"));

    let mut over_work = exact;
    over_work.ctfe_work -= 1;
    let budget = InvocationBudget::with_limits(over_work);
    assert!(compile_regex_with_budget(pattern, &budget).is_err());
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::CtfeWork)
    );

    let mut over_allocation = exact;
    over_allocation.allocation_bytes -= 1;
    let budget = InvocationBudget::with_limits(over_allocation);
    assert!(compile_regex_with_budget(pattern, &budget).is_err());
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::AllocationBytes)
    );

    let match_measurement = InvocationBudget::new();
    let expected = compiled
        .find_first_with_budget("abab", &match_measurement)
        .unwrap();
    assert_eq!(expected, compiled.find_first("abab"));
    let match_snapshot = match_measurement.snapshot();
    assert!(match_snapshot.6 > 0 && match_snapshot.7 > 0);

    let mut exact_match = InvocationBudgetLimits::default();
    exact_match.ctfe_work = match_snapshot.6;
    exact_match.allocation_bytes = match_snapshot.7;
    let budget = InvocationBudget::with_limits(exact_match);
    assert_eq!(
        compiled.find_first_with_budget("abab", &budget).unwrap(),
        expected
    );
    assert_eq!(budget.snapshot().6, match_snapshot.6);
    assert_eq!(budget.snapshot().7, match_snapshot.7);

    let mut over_match_work = exact_match;
    over_match_work.ctfe_work -= 1;
    let budget = InvocationBudget::with_limits(over_match_work);
    assert!(compiled.find_first_with_budget("abab", &budget).is_err());
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::CtfeWork)
    );

    let mut over_match_allocation = exact_match;
    over_match_allocation.allocation_bytes -= 1;
    let budget = InvocationBudget::with_limits(over_match_allocation);
    assert!(compiled.find_first_with_budget("abab", &budget).is_err());
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::AllocationBytes)
    );

    let mut sticky_limits = InvocationBudgetLimits::default();
    sticky_limits.tokens = 0;
    let budget = InvocationBudget::with_limits(sticky_limits);
    let first = budget.charge_tokens(1).unwrap_err();
    assert_eq!(
        compiled.find_first_with_budget("abab", &budget).unwrap_err(),
        first
    );
    assert_eq!(
        compile_regex_with_budget(pattern, &budget).unwrap_err(),
        first.message
    );

    // The two early semantic shape checks remain ahead of resource charging.
    let mut no_resources = InvocationBudgetLimits::default();
    no_resources.ctfe_work = 0;
    no_resources.allocation_bytes = 0;
    let budget = InvocationBudget::with_limits(no_resources);
    assert_eq!(
        compile_regex_with_budget(&"(".repeat(17), &budget).unwrap_err(),
        "regex group nesting exceeds 16"
    );
    assert!(budget.failure().is_none());
    assert_eq!(
        compile_regex_with_budget(&"a".repeat(513), &budget).unwrap_err(),
        "regex pattern exceeds 512-byte compile-time budget"
    );
    assert!(budget.failure().is_none());
    assert_eq!(
        compile_regex_with_budget("[bad", &InvocationBudget::new()).unwrap_err(),
        compile_regex("[bad").unwrap_err()
    );
}

#[test]
fn phase4b_perfect_hash_work_boundaries_and_legacy_errors() {
    use golda::comptime_mega::{
        synthesize_perfect_hash, synthesize_perfect_hash_with_budget, PerfectHashError,
    };
    use golda::input_budgets::BudgetErrorKind;

    let keys = vec!["a".to_string(), "b".to_string()];
    let measurement = InvocationBudget::new();
    let expected = synthesize_perfect_hash_with_budget(&keys, &measurement).unwrap();
    let snapshot = measurement.snapshot();
    assert!(snapshot.6 > 0 && snapshot.7 > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.ctfe_work = snapshot.6;
    exact.allocation_bytes = snapshot.7;
    let budget = InvocationBudget::with_limits(exact);
    let actual = synthesize_perfect_hash_with_budget(&keys, &budget).unwrap();
    assert_eq!(actual.slots, expected.slots);
    assert_eq!(budget.snapshot().6, snapshot.6);
    assert_eq!(budget.snapshot().7, snapshot.7);

    let mut over_work = exact;
    over_work.ctfe_work -= 1;
    let budget = InvocationBudget::with_limits(over_work);
    assert!(matches!(
        synthesize_perfect_hash_with_budget(&keys, &budget),
        Err(PerfectHashError::Resource(ref error))
            if error.kind == BudgetErrorKind::CtfeWork
    ));

    let mut over_allocation = exact;
    over_allocation.allocation_bytes -= 1;
    let budget = InvocationBudget::with_limits(over_allocation);
    assert!(matches!(
        synthesize_perfect_hash_with_budget(&keys, &budget),
        Err(PerfectHashError::Resource(ref error))
            if error.kind == BudgetErrorKind::AllocationBytes
    ));

    let duplicate = vec!["same".to_string(), "same".to_string()];
    let legacy = synthesize_perfect_hash(&duplicate).unwrap_err();
    assert!(legacy.contains("duplicate key"));
    let budget = InvocationBudget::new();
    assert!(matches!(
        synthesize_perfect_hash_with_budget(&duplicate, &budget),
        Err(PerfectHashError::Invalid(ref message)) if *message == legacy
    ));
    assert!(budget.failure().is_none());
}

#[test]
fn phase4b_diagnostic_suggestions_preserve_legacy_api_and_sticky_errors() {
    use golda::diag::{suggest_closest, suggest_closest_with_budget};
    use golda::input_budgets::BudgetErrorKind;

    let candidates = vec!["alpha", "beta"];
    assert_eq!(suggest_closest("alp", candidates.clone()), Some("alpha"));
    let measurement = InvocationBudget::new();
    let expected = suggest_closest_with_budget(
        "alp",
        candidates.iter().copied(),
        &measurement,
    )
    .unwrap();
    assert_eq!(expected, suggest_closest("alp", candidates.clone()));
    let snapshot = measurement.snapshot();
    assert!(snapshot.6 > 0 && snapshot.7 > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.ctfe_work = snapshot.6;
    exact.allocation_bytes = snapshot.7;
    let budget = InvocationBudget::with_limits(exact);
    assert_eq!(
        suggest_closest_with_budget("alp", candidates.iter().copied(), &budget).unwrap(),
        expected
    );
    assert_eq!(budget.snapshot().6, snapshot.6);
    assert_eq!(budget.snapshot().7, snapshot.7);

    let mut over_work = exact;
    over_work.ctfe_work -= 1;
    let budget = InvocationBudget::with_limits(over_work);
    assert_eq!(
        suggest_closest_with_budget("alp", candidates.iter().copied(), &budget)
            .unwrap_err()
            .kind,
        BudgetErrorKind::CtfeWork
    );

    let mut sticky_limits = InvocationBudgetLimits::default();
    sticky_limits.tokens = 0;
    let budget = InvocationBudget::with_limits(sticky_limits);
    let first = budget.charge_tokens(1).unwrap_err();
    assert_eq!(
        suggest_closest_with_budget("", std::iter::empty(), &budget).unwrap_err(),
        first
    );
}

#[test]
fn phase4b_owned_token_payloads_have_exact_boundaries() {
    use golda::lexer::{Lexer, TokenKind};
    use golda::input_budgets::BudgetErrorKind;

    for (source, expected) in [("abc", 3u64), ("@abc", 3u64), ("1_0.0", 4u64)] {
        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = expected;
        let budget = InvocationBudget::with_limits(limits);
        let mut lexer = Lexer::new_with_budget(source, budget.clone());
        let token = lexer.next_token().unwrap();
        assert!(matches!(
            token.kind,
            TokenKind::Ident(_) | TokenKind::Intrinsic(_) | TokenKind::FloatBits(_)
        ));
        assert_eq!(budget.snapshot().7, expected);

        let mut over = InvocationBudgetLimits::default();
        over.allocation_bytes = expected - 1;
        let budget = InvocationBudget::with_limits(over);
        let mut lexer = Lexer::new_with_budget(source, budget.clone());
        assert_eq!(lexer.next_token().unwrap_err().code, "E0905");
        assert_eq!(budget.snapshot().7, 0);
        assert_eq!(
            budget.failure().map(|error| error.kind),
            Some(BudgetErrorKind::AllocationBytes)
        );
    }
}

#[test]
fn phase4b_cursor_and_lexer_clones_cannot_bypass_allocation_budget() {
    use golda::lexer::Lexer;
    use golda::input_budgets::BudgetErrorKind;

    let measurement = InvocationBudget::new();
    let mut lexer = Lexer::new_with_budget("abc", measurement.clone());
    assert!(lexer.peek().is_ok());
    assert!(lexer.save_cursor_with_budget().is_ok());
    assert_eq!(measurement.snapshot().7, 6);

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 5;
    let budget = InvocationBudget::with_limits(limits);
    let mut lexer = Lexer::new_with_budget("abc", budget.clone());
    assert!(lexer.peek().is_ok());
    assert_eq!(lexer.save_cursor_with_budget().unwrap_err().code, "E0905");
    assert_eq!(budget.snapshot().7, 3);
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::AllocationBytes)
    );

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 5;
    let budget = InvocationBudget::with_limits(limits);
    let mut lexer = Lexer::new_with_budget("abc", budget.clone());
    assert!(lexer.peek().is_ok());
    let mut cloned = lexer.clone();
    assert_eq!(cloned.peek().unwrap_err().code, "E0905");
    assert_eq!(
        budget.failure().map(|error| error.kind),
        Some(BudgetErrorKind::AllocationBytes)
    );
}

#[test]
fn phase4b_dynamic_regex_source_is_byte_identical_and_checked() {
    use golda::comptime_mega::{
        compile_regex, synthesize_regex_golda_fns,
        synthesize_regex_golda_fns_with_budget, CompiledRegex, RegexFastPath, RegexNode,
    };
    use golda::input_budgets::BudgetErrorKind;

    let compiled = compile_regex("^(ab|a)+b$").unwrap();
    let expected = synthesize_regex_golda_fns("rx", &compiled.root);
    let measurement = InvocationBudget::new();
    let actual = synthesize_regex_golda_fns_with_budget("rx", &compiled.root, &measurement)
        .unwrap();
    assert_eq!(actual, expected);
    let snapshot = measurement.snapshot();
    assert!(snapshot.6 > 0 && snapshot.7 > 0);

    let mut exact = InvocationBudgetLimits::default();
    exact.ctfe_work = snapshot.6;
    exact.allocation_bytes = snapshot.7;
    let budget = InvocationBudget::with_limits(exact);
    assert_eq!(
        synthesize_regex_golda_fns_with_budget("rx", &compiled.root, &budget).unwrap(),
        expected
    );
    assert_eq!(budget.snapshot().6, snapshot.6);
    assert_eq!(budget.snapshot().7, snapshot.7);

    let mut over_work = exact;
    over_work.ctfe_work -= 1;
    let budget = InvocationBudget::with_limits(over_work);
    assert_eq!(
        synthesize_regex_golda_fns_with_budget("rx", &compiled.root, &budget)
            .unwrap_err()
            .kind,
        BudgetErrorKind::CtfeWork
    );

    let mut over_allocation = exact;
    over_allocation.allocation_bytes -= 1;
    let budget = InvocationBudget::with_limits(over_allocation);
    assert_eq!(
        synthesize_regex_golda_fns_with_budget("rx", &compiled.root, &budget)
            .unwrap_err()
            .kind,
        BudgetErrorKind::AllocationBytes
    );

    let huge = CompiledRegex {
        root: RegexNode::Repeat {
            inner: Box::new(RegexNode::Empty),
            min: usize::MAX,
            max: None,
        },
        fast_path: RegexFastPath::General,
    };
    let budget = InvocationBudget::new();
    assert_eq!(
        synthesize_regex_golda_fns_with_budget("rx", &huge.root, &budget)
            .unwrap_err()
            .kind,
        BudgetErrorKind::ArithmeticOverflow
    );
}
