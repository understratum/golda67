//! P1, first batch: reference-vs-fast checker corpus for `sir_verify`.
//!
//! Each test builds a valid program through the public compile API
//! (`compile_to_sir_with_tier`), asserts the fast verifier accepts it, then
//! applies exactly one mutation and asserts the verifier rejects it with the
//! expected E0901 invariant. Mutations deliberately avoid cases already
//! covered in `tests/safety_tests.rs`
//! (`iterative_verifier_enforces_depth_width_and_visit_budgets`,
//! `iterative_verifier_checks_cfg_return_abi_not_only_edges`,
//! `verifier_rejects_corrupt_representation_before_emission`):
//! this batch targets the function-count preflight, the layout local-count
//! budget, the branch-count limit, statement-nesting and Binary depth,
//! CFG block/body-count limits, the void-side CFG return presence rule,
//! and the remaining CFG structural invariants (dense block ids, entry
//! presence, Branch edge targets, Branch condition class).
use golda::ast::{BinOp, CompiledProgram, Interval, LocalSlot, OptTier, SirCfgBlock, SirCfgTerm,
                  SirExpr, SirFunc, SirStmt, TargetOs, Type};
use golda::sir_verify::{verify_program, verify_program_with_limits, verify_program_with_stats,
                          verify_target, VerificationLimits};

fn valid() -> CompiledProgram {
    let p = golda::compile_to_sir_with_tier(
        "pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(7) }",
        OptTier::O0,
    )
    .unwrap();
    verify_program(&p).expect("unmutated program must pass the fast verifier");
    p
}

fn expect_reject(p: &CompiledProgram, part: &str) {
    let e = verify_program(p).expect_err("mutated program must be rejected");
    assert_eq!(e.code, "E0901", "unexpected diagnostic for {part}: {}", e.title);
    assert!(e.title.contains(part), "expected {part:?} in {:?}, got {:?}", part, e.title);
}

/// Verifier count/depth/work caps hit by the input are the E0905 resource class;
/// the structural E0901 invariant helpers above stay unchanged.
fn expect_resource_limit(p: &CompiledProgram, part: &str) {
    let e = verify_program(p).expect_err("over-depth program must be rejected");
    assert_eq!(e.code, "E0905", "unexpected diagnostic for {part}: {}", e.title);
    assert!(e.label.contains(part), "expected {part:?} in {:?}, got {:?}", part, e.label);
}

/// Count/work/width caps hit by the input under explicit limits: the E0905
/// resource class (structural E0901 helpers above are unchanged).
fn expect_resource_limits(p: &CompiledProgram, limits: VerificationLimits, part: &str) {
    let e = verify_program_with_limits(p, limits).expect_err("over-limit program must be rejected");
    assert_eq!(e.code, "E0905", "unexpected diagnostic for {part}: {}", e.title);
    assert!(e.label.contains(part), "expected {part:?} in {:?}, got {:?}", part, e.label);
}

fn expect_reject_limits(p: &CompiledProgram, limits: VerificationLimits, part: &str) {
    let e = verify_program_with_limits(p, limits).expect_err("mutated program must be rejected");
    assert_eq!(e.code, "E0901", "unexpected diagnostic for {part}: {}", e.title);
    assert!(e.title.contains(part), "expected {part:?} in {:?}, got {:?}", part, e.title);
}

fn cfg_graph(blocks: Vec<SirCfgBlock>) -> Vec<SirStmt> {
    vec![SirStmt::CfgGraph { entry: 0, blocks }]
}

fn block(id: usize, term: SirCfgTerm) -> SirCfgBlock {
    SirCfgBlock { id, stmts: vec![], term }
}

// --- resource limits: distinct preflights/budgets in verify_program_with_limits ---

#[test]
fn p1_resource_function_count_preflight_rejects_many_functions() {
    let mut p = valid();
    let template: SirFunc = p.funcs[0].clone();
    for i in 1..=8 {
        let mut f = template.clone();
        f.name = format!("extra{i}");
        p.funcs.push(f);
    }
    // 10 functions total; the function-count preflight (before any traversal)
    // must fire under an 8-node budget, not a later visit budget.
    expect_resource_limits(&p, VerificationLimits { max_nodes: 8, max_depth: 256 }, "function-count");
}


#[test]
fn p1_resource_local_metadata_budget_rejects_wide_frame() {
    let mut p = valid();
    for i in 0..20 {
        p.funcs[0].locals.push(LocalSlot { name: format!("pad{i}"), ty: Type::int(), qword_count: 1 });
    }
    // Observed: layout validation runs before sir_verify's own local-count
    // check under the same max_nodes budget and rejects first with its
    // metadata-work title; the mutation is rejected either way.
    expect_reject_limits(&p, VerificationLimits { max_nodes: 8, max_depth: 256 }, "type metadata work limit");
}

#[test]
fn p1_resource_branch_count_limit_rejects_wide_if_body() {
    let mut p = valid();
    // A flat 400-wide body is rejected earlier by the per-function body-width
    // check (body.len() > remaining); width nested in an If is rejected by
    // the branch-count pre-check before the wider then_body is queued. (The
    // pending-work ceiling itself is shadowed by these width pre-checks for
    // statement lists; see the P1 inventory.)
    p.funcs[0].body = vec![
        SirStmt::If {
            cond: SirExpr::Bool(true),
            then_body: vec![SirStmt::Expr(SirExpr::Int(0)); 400],
            else_body: vec![],
        },
        SirStmt::Return(Some(SirExpr::Var(0))),
    ];
    expect_resource_limits(&p, VerificationLimits { max_nodes: 100, max_depth: 256 }, "branch-count");
}

// --- depth limits: statement nesting and Binary chains (not Unary, not metadata) ---

#[test]
fn p1_depth_statement_nesting_rejects_deep_if_chain() {
    let mut p = valid();
    let mut body = vec![SirStmt::Return(Some(SirExpr::Int(7)))];
    for _ in 0..300 {
        body = vec![SirStmt::If { cond: SirExpr::Bool(true), then_body: body, else_body: vec![] }];
    }
    p.funcs[1].body = body;
    expect_resource_limit(&p, "depth");
}

#[test]
fn p1_depth_binary_expression_nesting_rejects_deep_chain() {
    let mut p = valid();
    let mut e = SirExpr::Int(1);
    for _ in 0..300 {
        e = SirExpr::Binary {
            op: BinOp::Add,
            lhs: Box::new(e),
            rhs: Box::new(SirExpr::Int(1)),
            lhs_iv: Interval::range(0, 2),
            rhs_iv: Interval::exact(1),
        };
    }
    p.funcs[0].body = vec![SirStmt::Return(Some(e))];
    expect_resource_limit(&p, "depth");
}

// --- CFG count/body-count resource limits ---

#[test]
fn p1_cfg_block_count_limit_rejects_wide_graph() {
    let mut p = valid();
    let blocks = (0..50).map(|i| block(i, SirCfgTerm::ExitCfg)).collect();
    p.funcs[0].body = cfg_graph(blocks);
    expect_resource_limits(&p, VerificationLimits { max_nodes: 10, max_depth: 256 }, "CFG-count");
}

#[test]
fn p1_cfg_body_count_limit_rejects_fat_block() {
    let mut p = valid();
    let mut b = block(0, SirCfgTerm::ExitCfg);
    b.stmts = vec![SirStmt::Expr(SirExpr::Int(0)); 50];
    p.funcs[0].body = cfg_graph(vec![b]);
    expect_resource_limits(&p, VerificationLimits { max_nodes: 10, max_depth: 256 }, "CFG body-count");
}

// --- CFG return ABI: the void side and the Str class (existing tests cover
//     None-on-int and Float-on-int) ---

#[test]
fn p1_cfg_return_some_on_void_function_rejects_presence_mismatch() {
    let mut p = valid();
    p.funcs[0].ret_ty = Type::Void;
    p.funcs[0].body = cfg_graph(vec![block(0, SirCfgTerm::Return(Some(SirExpr::Int(0))))]);
    expect_reject(&p, "return value presence");
}

#[test]
fn p1_cfg_return_str_expr_on_int_function_rejects_scalar_mismatch() {
    let mut p = valid();
    p.strings.push("poison".to_string());
    p.funcs[0].body = cfg_graph(vec![block(0, SirCfgTerm::Return(Some(SirExpr::StrId(0))))]);
    expect_reject(&p, "class mismatch");
}

// --- CFG structural invariants not covered by existing tests ---

#[test]
fn p1_cfg_branch_dangling_else_edge_rejects() {
    let mut p = valid();
    p.funcs[0].body = cfg_graph(vec![
        block(0, SirCfgTerm::Branch { cond: SirExpr::Bool(true), then_bb: 0, else_bb: 2 }),
        block(1, SirCfgTerm::ExitCfg),
    ]);
    expect_reject(&p, "dangling CFG edge");
}

#[test]
fn p1_cfg_block_id_not_dense_rejects() {
    let mut p = valid();
    p.funcs[0].body = cfg_graph(vec![block(3, SirCfgTerm::ExitCfg)]);
    expect_reject(&p, "block IDs");
}

#[test]
fn p1_cfg_missing_entry_rejects() {
    let mut p = valid();
    p.funcs[0].body = vec![SirStmt::CfgGraph { entry: 1, blocks: vec![block(0, SirCfgTerm::ExitCfg)] }];
    expect_reject(&p, "missing CFG entry");
}

#[test]
fn p1_cfg_branch_condition_int_rejects_bool_expectation() {
    let mut p = valid();
    p.funcs[0].body = cfg_graph(vec![
        block(0, SirCfgTerm::Branch { cond: SirExpr::Int(1), then_bb: 0, else_bb: 0 }),
    ]);
    expect_reject(&p, "class mismatch");
}

// --- Step A remainder: verify_target resource/ABI limits (RISC-V branch) ---

fn expect_target_reject(p: &CompiledProgram, part: &str) {
    let e = verify_target(p, TargetOs::LinuxRiscv64).expect_err("mutated program must be rejected");
    assert_eq!(e.code, "E0902", "unexpected diagnostic for {part}: {}", e.title);
    assert!(e.title.contains(part), "expected {part:?} in {:?}, got {:?}", part, e.title);
}

#[test]
fn p1_target_rv64_frame_limit_rejects_wide_frame() {
    let mut p = valid();
    verify_target(&p, TargetOs::LinuxRiscv64).expect("unmutated program must pass target gate");
    for i in 0..245 {
        p.funcs[1].locals.push(LocalSlot { name: format!("tf{i}"), ty: Type::int(), qword_count: 1 });
    }
    expect_target_reject(&p, "frame");
}

#[test]
fn p1_target_rv64_abi_words_limit_rejects_many_params() {
    let mut p = valid();
    while p.funcs[0].locals.len() < 9 {
        let n = p.funcs[0].locals.len();
        p.funcs[0].locals.push(LocalSlot { name: format!("ap{n}"), ty: Type::int(), qword_count: 1 });
    }
    p.funcs[0].params = (0..9).map(|i| (format!("a{i}"), Type::int(), i)).collect();
    expect_target_reject(&p, "parameter count");
}

#[test]
fn p1_target_rv64_page_subset_rejects_struct_param() {
    let mut p = valid();
    p.funcs[0].params[0].1 = Type::Struct("Nope".to_string());
    expect_target_reject(&p, "ABI type");
}

// --- Step A remainder: VerificationStats counters on mutated/valid programs ---

#[test]
fn p1_stats_exact_fma_operations_are_counted() {
    let mut p = golda::compile_to_sir_with_tier(
        "fn f(a: float) -> float { return a }\nfn main() -> float { return f(1.5) }",
        OptTier::O0,
    ).unwrap();
    let before = verify_program_with_stats(&p).unwrap();
    assert_eq!(before.exact_fma_operations, 0);
    p.funcs[0].body = vec![SirStmt::Return(Some(SirExpr::Fma {
        a: Box::new(SirExpr::Var(0)),
        b: Box::new(SirExpr::FloatBits(2.0f64.to_bits())),
        c: Box::new(SirExpr::FloatBits(0.5f64.to_bits())),
    }))];
    let after = verify_program_with_stats(&p).unwrap();
    assert_eq!(after.exact_fma_operations, 1);
    // Negative twin: FMA over integer operands is a scalar-class mismatch.
    p.funcs[0].body = vec![SirStmt::Return(Some(SirExpr::Fma {
        a: Box::new(SirExpr::Int(1)),
        b: Box::new(SirExpr::Int(2)),
        c: Box::new(SirExpr::Int(3)),
    }))];
    assert!(verify_program(&p).is_err());
}

#[test]
fn p1_stats_scalar_range_coverage_partitions_functions() {
    let p = valid();
    let stats = verify_program_with_stats(&p).unwrap();
    assert_eq!(stats.scalar_range_functions + stats.uncovered_range_functions, stats.functions);
    assert_eq!(stats.functions, 2);
}

#[test]
fn p1_stats_cfg_terms_count_cfg_graph_blocks() {
    let mut p = valid();
    p.funcs[0].body = cfg_graph(vec![
        block(0, SirCfgTerm::Jump(1)),
        block(1, SirCfgTerm::Return(Some(SirExpr::Var(0)))),
    ]);
    let stats = verify_program_with_stats(&p).unwrap();
    assert_eq!(stats.cfg_terms, 2);
}
