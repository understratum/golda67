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
fn neg(a: SirExpr) -> SirExpr {
    SirExpr::Unary {
        op: UnaryOp::Neg,
        expr: Box::new(a),
    }
}
fn fbin(op: BinOp, a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::FloatBin {
        op,
        lhs: Box::new(a),
        rhs: Box::new(b),
        fast_math: true,
    }
}
fn local() -> LocalSlot {
    LocalSlot {
        name: "x".into(),
        ty: Type::int(),
        qword_count: 1,
    }
}
fn local_float() -> LocalSlot {
    LocalSlot {
        name: "x".into(),
        ty: Type::float(),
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
    // BMI1 enabled: the `~x & y -> AndNot(x, y)` synthesis only pays off on
    // hardware with BANDNOT (BMI1). Without it the calibrated cost model
    // correctly keeps the direct `~x & y` (AndNot's fallback cost equals
    // the two-instruction form).
    let cpu = CpuFeatures {
        bmi1: true,
        ..CpuFeatures::baseline()
    };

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

#[test]
fn recycled_egraph_expanded_rule_library() {
    // New rules added on top of the recycled engine: identity/all-ones for
    // bitwise ops, sign normalization for add/sub, and shift strength
    // reduction into LEA. Each must saturate and extract the cheaper form.
    let cpu = CpuFeatures::baseline();

    let cases: Vec<(&str, SirExpr, Box<dyn Fn(&SirExpr) -> bool>)> = vec![
        // x & 0 -> 0
        ("x & 0", bin(BinOp::BitAnd, v(0), i(0)), Box::new(|e| matches!(e, SirExpr::Int(0)))),
        // x | -1 -> -1
        ("x | -1", bin(BinOp::BitOr, v(0), i(-1)), Box::new(|e| matches!(e, SirExpr::Int(-1)))),
        // 0 - x -> -x
        ("0 - x", bin(BinOp::Sub, i(0), v(0)), Box::new(|e| matches!(e, SirExpr::Unary { op: UnaryOp::Neg, .. }))),
        // x + (-y) -> x - y
        (
            "x + (-y)",
            bin(BinOp::Add, v(0), neg(v(1))),
            Box::new(|e| matches!(e, SirExpr::Binary { op: BinOp::Sub, .. })),
        ),
        // x << 1 -> LEA [x*2]
        ("x << 1", bin(BinOp::Shl, v(0), i(1)), Box::new(|e| matches!(e, SirExpr::Lea { .. }))),
        // x << 3 -> LEA [x*8]
        ("x << 3", bin(BinOp::Shl, v(0), i(3)), Box::new(|e| matches!(e, SirExpr::Lea { .. }))),
    ];

    for (name, expr, pred) in cases {
        let mut fun = function(
            &format!("egraph_{name}"),
            Type::int(),
            vec![local(); 2],
            vec![SirStmt::Return(Some(expr))],
        );
        let mut report = SuperoptReport::default();
        golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
        assert!(
            report.egraph_saturations >= 1,
            "{name}: recycled E-graph must produce unions (got {})",
            report.egraph_saturations
        );
        let SirStmt::Return(Some(out)) = &fun.body[0] else {
            unreachable!()
        };
        assert!(
            has_node(out, &pred),
            "{name}: expected optimized form, got {:?}",
            out
        );
    }
}

#[test]
fn recycled_egraph_calibrated_cost_model_picks_hardware_forms() {
    // The calibrated cost model (code_bytes * 10 + latency, aligned with
    // cost_model::profile_sir_expr) must pick genuinely hardware-cheaper
    // forms: FMA contraction over separate Mul+Add, and hardware popcnt
    // over a software fallback.
    let cpu_fma = CpuFeatures {
        fma: true,
        ..CpuFeatures::baseline()
    };

    // (a * b) + c with fast_math -> Fma (1 instruction, latency 4) beats
    // separate FloatBin Mul + FloatBin Add.
    let expr = fbin(BinOp::Add, fbin(BinOp::Mul, v(0), v(1)), v(2));
    let mut fun = function(
        "egraph_fma",
        Type::float(),
        vec![local_float(); 3],
        vec![SirStmt::Return(Some(expr))],
    );
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &cpu_fma, &mut report);
    assert!(
        report.egraph_saturations >= 1,
        "FMA contraction must saturate (got {})",
        report.egraph_saturations
    );
    let SirStmt::Return(Some(out)) = &fun.body[0] else {
        unreachable!()
    };
    assert!(
        has_node(out, &|e| matches!(e, SirExpr::Fma { .. })),
        "calibrated model must extract Fma, got {:?}",
        out
    );

    // Hardware popcnt must beat the software fallback when the CPU has it.
    let cpu_popcnt = CpuFeatures {
        popcnt: true,
        ..CpuFeatures::baseline()
    };
    let mut fun2 = function(
        "egraph_popcnt",
        Type::int(),
        vec![local(); 1],
        vec![SirStmt::Return(Some(SirExpr::Popcnt(Box::new(v(0)))))],
    );
    let mut report2 = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun2, &cpu_popcnt, &mut report2);
    let SirStmt::Return(Some(out2)) = &fun2.body[0] else {
        unreachable!()
    };
    // With popcnt hardware, Popcnt is the cheapest form and stays selected.
    assert!(
        has_node(out2, &|e| matches!(e, SirExpr::Popcnt(_))),
        "calibrated model must keep hardware Popcnt, got {:?}",
        out2
    );
}

#[test]
fn recycled_egraph_locality_gate_skips_non_rewriteable_expressions() {
    // Locality: expressions with no rewriteable operations (leaves, opaque
    // data movement) must be skipped — no saturation is attempted, and the
    // skip counter is bumped. Rewriteable expressions still saturate.
    let cpu = CpuFeatures {
        bmi1: true,
        ..CpuFeatures::baseline()
    };

    // (a) A bare leaf: returning a `Var` — nothing to rewrite.
    let mut leaf_fn = function(
        "egraph_locality_leaf",
        Type::int(),
        vec![local(); 1],
        vec![SirStmt::Return(Some(v(0)))],
    );
    let mut leaf_rep = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut leaf_fn, &cpu, &mut leaf_rep);
    assert_eq!(
        leaf_rep.egraph_saturations, 0,
        "leaf expression must not saturate"
    );
    assert!(
        leaf_rep.egraph_skipped_by_locality >= 1,
        "leaf must be counted as skipped by locality (got {})",
        leaf_rep.egraph_skipped_by_locality
    );

    // (b) A rewriteable expression: `x + x` must still saturate and
    //     extract to LEA, proving the gate does not suppress real work.
    let mut add_fn = function(
        "egraph_locality_add",
        Type::int(),
        vec![local(); 2],
        vec![SirStmt::Return(Some(bin(BinOp::Add, v(0), v(0))))],
    );
    let mut add_rep = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut add_fn, &cpu, &mut add_rep);
    assert!(
        add_rep.egraph_saturations >= 1,
        "rewriteable expression must still saturate (got {})",
        add_rep.egraph_saturations
    );
    let SirStmt::Return(Some(out)) = &add_fn.body[0] else {
        unreachable!()
    };
    assert!(
        has_node(out, &|e| matches!(e, SirExpr::Lea { .. })),
        "rewriteable x+x must still extract to LEA, got {:?}",
        out
    );
}
