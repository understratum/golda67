#![forbid(unsafe_code)]

use golda::ast::*;
use golda::input_budgets::{BudgetErrorKind, InvocationBudget, InvocationBudgetLimits};
use golda::span::Span;
use golda::verified::VerifiedRevision;

fn empty_probe() -> CompiledProgram {
    CompiledProgram {
        funcs: vec![],
        strings: vec![],
        structs: vec![],
        enums: vec![],
        report: SuperoptReport::default(),
    }
}

fn metadata_probe() -> CompiledProgram {
    let mut program = empty_probe();
    program.strings = vec!["pool-one".into(), "pool-two".into()];
    program.structs = vec![StructDef {
        name: "Pair".into(),
        fields: vec![
            ("left".into(), Type::Ref(Box::new(Type::int()))),
            ("right".into(), Type::Array(Box::new(Type::Bool), 4)),
        ],
        span: Span::new(0, 0),
    }];
    program.enums = vec![EnumDef {
        name: "Choice".into(),
        variants: vec![("First".into(), 0), ("Second".into(), 1)],
        span: Span::new(0, 0),
    }];
    program.report.notes = vec!["metadata note".into()];
    program
}

fn nested_probe() -> CompiledProgram {
    let nested_type = Type::Array(
        Box::new(Type::Slice {
            elem: Box::new(Type::Struct("Pair".into())),
            mutable: false,
        }),
        2,
    );
    let call = SirExpr::Call {
        func_name: "nested-call".into(),
        args: vec![SirExpr::Int(1), SirExpr::Var(0)],
    };
    let binary = SirExpr::Binary {
        op: BinOp::Add,
        lhs: Box::new(call),
        rhs: Box::new(SirExpr::ArrayLit {
            slot: 0,
            elems: vec![SirExpr::Int(2), SirExpr::Int(3)],
        }),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    };
    let function = SirFunc {
        name: "nested".into(),
        params: vec![("arg".into(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: true,
        is_async: false,
        locals: vec![LocalSlot {
            name: "arg".into(),
            ty: nested_type,
            qword_count: 2,
        }],
        body: vec![SirStmt::If {
            cond: SirExpr::Bool(true),
            then_body: vec![SirStmt::Return(Some(binary))],
            else_body: vec![SirStmt::Return(None)],
        }],
        span: Span::new(0, 0),
    };
    let mut funcs = Vec::with_capacity(3);
    funcs.push(function);
    let mut strings = Vec::with_capacity(3);
    strings.push("pool".into());
    let mut program = empty_probe();
    program.funcs = funcs;
    program.strings = strings;
    program.structs = metadata_probe().structs;
    program.enums = metadata_probe().enums;
    program.report.notes = vec!["first note".into(), "second note".into()];
    program
}

fn measure(label: &str, program: &CompiledProgram) -> (usize, (u64, u64, u64, usize, usize, usize, usize, u64)) {
    let budget = InvocationBudget::new();
    let size = program.checked_clone_allocation_size(&budget).unwrap();
    let snapshot = budget.snapshot();
    println!(
        "CLONE_PROBE {label} bytes={size} ast_nodes={} ctfe_work={} allocation_charge=0",
        snapshot.4, snapshot.6
    );
    (size, snapshot)
}

#[test]
fn probe_fixture_deep_clone_measurements() {
    let empty = empty_probe();
    let (empty_size, empty_snapshot) = measure("empty", &empty);
    assert_eq!(empty_size, 0);
    assert_eq!(empty_snapshot.4, 0);
    assert_eq!(empty_snapshot.6, 0);

    let metadata = metadata_probe();
    let (metadata_size, _) = measure("metadata", &metadata);
    assert!(metadata_size > 0);

    let nested = nested_probe();
    let (nested_size, nested_snapshot) = measure("nested", &nested);
    assert!(nested_size > metadata_size);
    assert!(nested_snapshot.4 > 0);
    assert!(nested_snapshot.6 > 0);
}

#[test]
fn budgeted_clone_matches_derived_clone_and_charges_once() {
    let program = nested_probe();
    let measurement_budget = InvocationBudget::new();
    let expected = program
        .checked_clone_allocation_size(&measurement_budget)
        .unwrap();
    let measured = measurement_budget.snapshot();
    assert_eq!(measured.7, 0);

    let legacy = program.clone();
    let budget = InvocationBudget::new();
    let cloned = program.clone_with_budget(&budget).unwrap();
    assert_eq!(format!("{legacy:?}"), format!("{cloned:?}"));
    let snapshot = budget.snapshot();
    assert_eq!(snapshot.4, measured.4);
    assert_eq!(snapshot.6, measured.6);
    assert_eq!(snapshot.7, expected as u64);
}

#[test]
fn empty_budgeted_clone_is_zero_cost() {
    let mut limits = InvocationBudgetLimits::default();
    limits.ast_nodes = 0;
    limits.ctfe_work = 0;
    limits.allocation_bytes = 0;
    let budget = InvocationBudget::with_limits(limits);
    let cloned = empty_probe().clone_with_budget(&budget).unwrap();
    assert_eq!(format!("{:?}", empty_probe()), format!("{cloned:?}"));
    let snapshot = budget.snapshot();
    assert_eq!(snapshot.4, 0);
    assert_eq!(snapshot.6, 0);
    assert_eq!(snapshot.7, 0);
}

#[test]
fn clone_boundaries_are_sticky_on_all_existing_axes() {
    let program = nested_probe();
    let measurement_budget = InvocationBudget::new();
    let bytes = program
        .checked_clone_allocation_size(&measurement_budget)
        .unwrap();
    let measured = measurement_budget.snapshot();
    let charges = [measured.4 as u64, measured.6 as u64, bytes as u64];
    assert!(charges.iter().all(|charge| *charge > 1));

    for (axis, kind) in [
        (0, BudgetErrorKind::AstNodes),
        (1, BudgetErrorKind::CtfeWork),
        (2, BudgetErrorKind::AllocationBytes),
    ] {
        let mut limits = InvocationBudgetLimits::default();
        match axis {
            0 => limits.ast_nodes = (charges[axis] - 1) as usize,
            1 => limits.ctfe_work = (charges[axis] - 1) as usize,
            _ => limits.allocation_bytes = charges[axis] - 1,
        }
        let budget = InvocationBudget::with_limits(limits);
        let error = program.clone_with_budget(&budget).unwrap_err();
        assert_eq!(error.kind, kind);
        assert_eq!(budget.failure().unwrap().kind, kind);
        let before = budget.snapshot();
        let failure = budget.failure();
        assert!(program.clone_with_budget(&budget).is_err());
        assert_eq!(budget.snapshot(), before);
        assert_eq!(budget.failure(), failure);

        let mut exact_limits = InvocationBudgetLimits::default();
        match axis {
            0 => exact_limits.ast_nodes = charges[axis] as usize,
            1 => exact_limits.ctfe_work = charges[axis] as usize,
            _ => exact_limits.allocation_bytes = charges[axis],
        }
        let exact_budget = InvocationBudget::with_limits(exact_limits);
        let cloned = program.clone_with_budget(&exact_budget).unwrap();
        assert_eq!(format!("{program:?}"), format!("{cloned:?}"));
    }
}

fn revision_source() -> CompiledProgram {
    golda::compile_to_sir_with_tier(
        "pure fn f(x: int) -> int { return x }\npure fn g(y: int) -> int { return y }\nfn main() -> int { return f(0) + g(0) }",
        OptTier::O0,
    )
    .unwrap()
}

#[test]
fn revision_candidate_clone_is_lazy_and_not_recharged() {
    let baseline = VerifiedRevision::new(revision_source()).unwrap();
    let budget = InvocationBudget::new();
    let mut transaction = baseline.edit();
    assert_eq!(budget.snapshot().7, 0);

    {
        let candidate = transaction.program_mut_with_budget(&budget).unwrap();
        assert_eq!(format!("{candidate:?}"), format!("{:?}", baseline.program()));
    }
    let once = budget.snapshot();
    assert!(once.7 > 0);
    {
        let candidate = transaction.program_mut_with_budget(&budget).unwrap();
        assert_eq!(format!("{candidate:?}"), format!("{:?}", baseline.program()));
    }
    assert_eq!(budget.snapshot(), once);

    let legacy_candidate = baseline.program().clone();
    assert_eq!(
        format!("{:?}", &*transaction.whole_program_mut()),
        format!("{legacy_candidate:?}")
    );
}

#[test]
fn revision_clone_and_phase_b_snapshot_charges_are_additive() {
    let original = metadata_probe();

    let mut clone_budget = InvocationBudget::new();
    let mut separate = original.clone_with_budget(&clone_budget).unwrap();
    let clone_snapshot = clone_budget.snapshot();
    let mut separate_report = SuperoptReport::default();
    let mut phase_budget = InvocationBudget::new();
    golda::whole_prog::run_whole_program_opt_with_budget(
        &mut separate,
        &mut separate_report,
        &phase_budget,
    )
    .unwrap();
    let phase_snapshot = phase_budget.snapshot();

    let mut combined_budget = InvocationBudget::new();
    let mut combined = original.clone_with_budget(&combined_budget).unwrap();
    let mut combined_report = SuperoptReport::default();
    golda::whole_prog::run_whole_program_opt_with_budget(
        &mut combined,
        &mut combined_report,
        &combined_budget,
    )
    .unwrap();
    let combined_snapshot = combined_budget.snapshot();

    assert_eq!(combined_snapshot.4, clone_snapshot.4 + phase_snapshot.4);
    assert_eq!(combined_snapshot.6, clone_snapshot.6 + phase_snapshot.6);
    assert_eq!(combined_snapshot.7, clone_snapshot.7 + phase_snapshot.7);
    assert_eq!(format!("{separate:?}"), format!("{combined:?}"));
    assert_eq!(format!("{separate_report:?}"), format!("{combined_report:?}"));
}
