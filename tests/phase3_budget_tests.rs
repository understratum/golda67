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
    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = 16;
    assert_eq!(compile_with_limits(source, limits), Ok(()));
    limits.allocation_bytes = 15;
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
    // complete cloned ComptimeVal payloads.
    let exact = worklist_bytes + 2 * 8 + 2 * value_size;

    let mut limits = InvocationBudgetLimits::default();
    limits.allocation_bytes = (exact - 1) as u64;
    assert_eq!(compile_with_limits(source, limits), Err("E0905".to_string()));
    limits.allocation_bytes = exact as u64;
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
