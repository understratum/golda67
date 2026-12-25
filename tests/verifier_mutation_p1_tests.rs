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
                  SirExpr, SirFunc, SirStmt, Type};
use golda::sir_verify::{verify_program, verify_program_with_limits, VerificationLimits};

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
    expect_reject_limits(&p, VerificationLimits { max_nodes: 8, max_depth: 256 }, "function-count");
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
    expect_reject_limits(&p, VerificationLimits { max_nodes: 100, max_depth: 256 }, "branch-count");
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
    expect_reject(&p, "depth");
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
    expect_reject(&p, "depth");
}

// --- CFG count/body-count resource limits ---

#[test]
fn p1_cfg_block_count_limit_rejects_wide_graph() {
    let mut p = valid();
    let blocks = (0..50).map(|i| block(i, SirCfgTerm::ExitCfg)).collect();
    p.funcs[0].body = cfg_graph(blocks);
    expect_reject_limits(&p, VerificationLimits { max_nodes: 10, max_depth: 256 }, "CFG-count");
}

#[test]
fn p1_cfg_body_count_limit_rejects_fat_block() {
    let mut p = valid();
    let mut b = block(0, SirCfgTerm::ExitCfg);
    b.stmts = vec![SirStmt::Expr(SirExpr::Int(0)); 50];
    p.funcs[0].body = cfg_graph(vec![b]);
    expect_reject_limits(&p, VerificationLimits { max_nodes: 10, max_depth: 256 }, "CFG body-count");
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
