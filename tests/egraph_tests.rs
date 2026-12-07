#![forbid(unsafe_code)]
//! Unit tests for the E-graph mid-end. These exercise egg-style recycled
//! equality saturation + cost-model extraction directly on constructed
//! `SirFunc` trees, bypassing the full frontend/SSA pipeline. This pins the
//! behavior of the recycling engine: saturation must still fire its rules and
//! extraction must still pick the machine-cheaper form.

use golda::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type, UnaryOp};
use golda::cpu::CpuFeatures;
use golda::span::Span;

fn v(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn i(x: i64) -> SirExpr {
    SirExpr::Int(x)
}
fn bin(op: BinOp, a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(a),
        rhs: Box::new(b),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn not(a: SirExpr) -> SirExpr {
    SirExpr::Unary {
        op: UnaryOp::BitNot,
        expr: Box::new(a),
    }
}
fn local() -> LocalSlot {
    LocalSlot {
        name: "x".into(),
        ty: Type::int(),
        qword_count: 1,
    }
}
fn function(name: &str, ret_ty: Type, locals: Vec<LocalSlot>, body: Vec<SirStmt>) -> SirFunc {
    SirFunc {
        name: name.into(),
        params: vec![],
        ret_ty,
        is_pure: false,
        is_async: false,
        locals,
        body,
        span: Span::new(0, 0),
    }
}

/// Recursively test whether any node in the tree matches `pred`.
fn has_node<F: Fn(&SirExpr) -> bool>(e: &SirExpr, pred: &F) -> bool {
    pred(e) || golda::sir_verify::expr_children(e).any(|c| has_node(c, pred))
}

#[test]
fn recycled_egraph_saturates_and_extracts_optimizations() {
    let cpu = CpuFeatures::baseline();

    // Three expressions the E-graph uniquely optimizes via its rule library:
    //   x + x      -> LEA [x*2]            (add self => 3-operand LEA)
    //   a * 5      -> LEA [a + a*4]       (strength reduction into LEA)
    //   ~x & y     -> AndNot(x, y)        (BMI1 synthesis)
    let d1 = bin(BinOp::Add, v(0), v(0));
    let d2 = bin(BinOp::Mul, v(2), i(5));
    let d3 = bin(BinOp::BitAnd, not(v(0)), v(1));

    let body = vec![
        SirStmt::Let { slot: 0, init: d1 },
        SirStmt::Let { slot: 1, init: d2 },
        SirStmt::Let { slot: 2, init: d3 },
        SirStmt::Return(Some(i(0))),
    ];

    let mut fun = function("egraph_unit", Type::int(), vec![local(); 3], body);
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);

    assert!(
        report.egraph_saturations >= 1,
        "recycled E-graph must produce unions (got {})",
        report.egraph_saturations
    );

    let SirStmt::Let { init: d1_out, .. } = &fun.body[0] else {
        unreachable!()
    };
    assert!(
        has_node(d1_out, &|e| matches!(e, SirExpr::Lea { .. })),
        "x + x must extract to a LEA node, got {:?}",
        d1_out
    );

    let SirStmt::Let { init: d3_out, .. } = &fun.body[2] else {
        unreachable!()
    };
    assert!(
        has_node(d3_out, &|e| matches!(e, SirExpr::AndNot(..))),
        "~x & y must extract to an AndNot node (BMI1), got {:?}",
        d3_out
    );
}
