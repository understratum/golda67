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
fn min(a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Min(Box::new(a), Box::new(b))
}
fn max(a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Max(Box::new(a), Box::new(b))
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

/// Asserts that `expr` saturates and extracts to a form matching `pred`.
fn assert_extracts(expr: SirExpr, pred: impl Fn(&SirExpr) -> bool, what: &str) {
    let cpu = CpuFeatures {
        bmi1: true,
        ..CpuFeatures::baseline()
    };
    let mut fun = function(
        &format!("egraph_{what}"),
        Type::int(),
        vec![local(); 4],
        vec![SirStmt::Return(Some(expr))],
    );
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
    assert!(
        report.egraph_saturations >= 1,
        "{what}: E-graph must saturate (got {})",
        report.egraph_saturations
    );
    let SirStmt::Return(Some(out)) = &fun.body[0] else {
        unreachable!()
    };
    assert!(
        has_node(out, &pred),
        "{what}: expected optimized form, got {:?}",
        out
    );
}

#[test]
fn recycled_egraph_full_rule_library_expanded_cases() {
    // Cover the broader rewrite-rule surface beyond the first expanded-library
    // batch: xor cancellation, and/or identity/absorption, sub identities,
    // min/max collapse, unary double-negation / double-bitnot cancellation,
    // constant folding, and shift strength reduction.

    // `(x ^ y) ^ y -> x` (xor-self-cancellation)
    assert_extracts(
        bin(BinOp::BitXor, bin(BinOp::BitXor, v(0), v(1)), v(1)),
        |e| matches!(e, SirExpr::Var(_)),
        "xor_cancel",
    );

    // `x ^ 0 -> x` (xor identity)
    assert_extracts(
        bin(BinOp::BitXor, v(0), i(0)),
        |e| matches!(e, SirExpr::Var(_)),
        "xor_identity",
    );

    // `x & x -> x` (and-self)
    assert_extracts(
        bin(BinOp::BitAnd, v(0), v(0)),
        |e| matches!(e, SirExpr::Var(_)),
        "and_self",
    );

    // `x | x -> x` (or-self)
    assert_extracts(
        bin(BinOp::BitOr, v(0), v(0)),
        |e| matches!(e, SirExpr::Var(_)),
        "or_self",
    );

    // `x - x -> 0` (sub-self)
    assert_extracts(
        bin(BinOp::Sub, v(0), v(0)),
        |e| matches!(e, SirExpr::Int(_)),
        "sub_self",
    );

    // `min(x, x) -> x` (min collapse)
    assert_extracts(min(v(0), v(0)), |e| matches!(e, SirExpr::Var(_)), "min_collapse");

    // `max(x, x) -> x` (max collapse)
    assert_extracts(max(v(0), v(0)), |e| matches!(e, SirExpr::Var(_)), "max_collapse");

    // `~(~x) -> x` (double bit-not cancellation)
    assert_extracts(not(not(v(0))), |e| matches!(e, SirExpr::Var(_)), "double_bitnot");

    // `-(-x) -> x` (double negation cancellation)
    assert_extracts(neg(neg(v(0))), |e| matches!(e, SirExpr::Var(_)), "double_neg");

    // `5 + 7 -> 12` (constant folding)
    assert_extracts(
        bin(BinOp::Add, i(5), i(7)),
        |e| matches!(e, SirExpr::Int(12)),
        "const_fold_add",
    );

    // `x << 2 -> LEA [x*4]` (shift strength reduction, k=2)
    assert_extracts(
        bin(BinOp::Shl, v(0), i(2)),
        |e| matches!(e, SirExpr::Lea { .. }),
        "shl2_lea",
    );

    // `a * 2 -> LEA [a*2]` (mul strength reduction into LEA)
    assert_extracts(
        bin(BinOp::Mul, v(0), i(2)),
        |e| matches!(e, SirExpr::Lea { .. }),
        "mul2_lea",
    );

    // `a * 4 -> LEA [a*4]` (mul strength reduction into LEA, k=4)
    assert_extracts(
        bin(BinOp::Mul, v(0), i(4)),
        |e| matches!(e, SirExpr::Lea { .. }),
        "mul4_lea",
    );

    // `x + (y*2) -> LEA [x + y*2]` (LEA base+index synthesis via Add rule)
    assert_extracts(
        bin(BinOp::Add, v(0), bin(BinOp::Mul, v(1), i(2))),
        |e| matches!(e, SirExpr::Lea { .. }),
        "add_lea_fusion",
    );

    // `x & (x - 1) -> Blsr(x)` (BMI1 blsr synthesis: clear lowest set bit)
    assert_extracts(
        bin(BinOp::BitAnd, v(0), bin(BinOp::Sub, v(0), i(1))),
        |e| matches!(e, SirExpr::Blsr(_)),
        "blsr_synthesis",
    );
}

#[test]
fn recycled_egraph_extraction_is_deterministic() {
    // Equality saturation + extraction must be deterministic: same input +
    // same CPU -> same extracted output, every time. The extraction DP is
    // fixed-budget with stable tie-breaks, and the recycling loop only
    // processes dirty classes in sorted order.
    let cpu = CpuFeatures {
        bmi1: true,
        ..CpuFeatures::baseline()
    };

    let make = || {
        let mut fun = function(
            "egraph_determinism",
            Type::int(),
            vec![local(); 4],
            vec![SirStmt::Return(Some(
                bin(BinOp::Add, bin(BinOp::Mul, v(0), i(5)), bin(BinOp::Shl, v(1), i(3))),
            ))],
        );
        let mut report = SuperoptReport::default();
        golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
        (fun, report)
    };

    let (f1, r1) = make();
    let (f2, r2) = make();

    assert_eq!(
        r1.egraph_saturations, r2.egraph_saturations,
        "saturation count must be deterministic"
    );
    let SirStmt::Return(Some(o1)) = &f1.body[0] else {
        unreachable!()
    };
    let SirStmt::Return(Some(o2)) = &f2.body[0] else {
        unreachable!()
    };
    assert_eq!(
        o1, o2,
        "extraction must be deterministic across runs:\n  run1: {:?}\n  run2: {:?}",
        o1, o2
    );
}

#[test]
fn recycled_egraph_locality_counts_opaque_expressions() {
    // A pure opaque binary (`And`) with no rewriteable operands must be
    // skipped by the locality gate, counted in the skip counter, and left
    // untouched — its operands are opaque to the rule library.
    let cpu = CpuFeatures {
        bmi1: true,
        ..CpuFeatures::baseline()
    };
    // `Var & Var` — BitAnd is opaque-only at the top (insert_sir maps it to
    // Opaque since it's not in the rewriteable set for And/Or/Div/Rem/SafeDiv)?
    // Actually BitAnd IS rewriteable (x&0, x&-1, BMI1 synthesis). Use `And`
    // (logical) which is opaque.
    let mut fun = function(
        "egraph_locality_opaque",
        Type::int(),
        vec![local(); 2],
        vec![SirStmt::Return(Some(bin(BinOp::And, v(0), v(1))))],
    );
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
    // `And` (logical) is opaque to insert_sir -> locality skips it.
    assert_eq!(
        report.egraph_saturations, 0,
        "opaque logical And must not saturate"
    );
    assert!(
        report.egraph_skipped_by_locality >= 1,
        "opaque expression must be counted as skipped (got {})",
        report.egraph_skipped_by_locality
    );
}

#[test]
fn budget_exhaustion_is_deterministic_and_fallible() {
    use golda::egraph::{EGraph, EGraphLimits};
    let expr = bin(BinOp::Add, v(0), i(0));
    for limits in [
        EGraphLimits { max_nodes: 1, ..Default::default() },
        EGraphLimits { max_candidates: 0, ..Default::default() },
        EGraphLimits { max_work: 0, ..Default::default() },
    ] {
        for _ in 0..3 {
            let mut graph = EGraph::new();
            let root = graph.insert_sir(&expr);
            assert_eq!(graph.saturate_with_limits(&CpuFeatures::baseline(), 4, limits), None);
            assert_eq!(graph.extract_best(root, &CpuFeatures::baseline()), None);
        }
    }
    let mut graph = EGraph::new();
    let root = graph.insert_sir(&expr);
    assert_eq!(graph.extract_best_with_limits(root, &CpuFeatures::baseline(), EGraphLimits { max_output_nodes: 0, ..Default::default() }), None);
    assert_eq!(graph.extract_best_with_limits(root, &CpuFeatures::baseline(), EGraphLimits { max_depth: 0, ..Default::default() }), None);
}

#[test]
fn egraph_deep_input_never_replaces_a_subtree_with_zero() {
    let mut expr = v(0);
    for _ in 0..160 { expr = bin(BinOp::Add, expr, i(1)); }
    let original = expr.clone();
    let mut fun = function("deep", Type::int(), vec![local()], vec![SirStmt::Return(Some(expr))]);
    golda::egraph::saturate_function_egraph(&mut fun, &CpuFeatures::baseline(), &mut SuperoptReport::default());
    assert_eq!(fun.body, vec![SirStmt::Return(Some(original))]);
}

#[test]
fn egraph_never_erases_effects_or_traps_hidden_in_opaque_operands() {
    use golda::stdlib::StdFn;
    let effect = SirExpr::StdCall { func: StdFn::Println, args: vec![i(123)] };
    let call = SirExpr::Call { func_name: "effect".into(), args: vec![] };
    let trap = bin(BinOp::Div, v(0), i(0));
    for operand in [effect, call, trap] {
        let expr = bin(BinOp::Mul, operand, i(0));
        let mut fun = function("preserve", Type::int(), vec![local()], vec![SirStmt::Return(Some(expr.clone()))]);
        golda::egraph::saturate_function_egraph(&mut fun, &CpuFeatures::baseline(), &mut SuperoptReport::default());
        assert_eq!(fun.body, vec![SirStmt::Return(Some(expr))]);
    }
}

#[test]
fn bounded_egraph_output_is_repeatable() {
    let expr = bin(BinOp::Add, bin(BinOp::Mul, v(0), i(5)), bin(BinOp::Add, v(1), i(0)));
    let mut outputs = Vec::new();
    for _ in 0..20 {
        let mut fun = function("repeat", Type::int(), vec![local(), local()], vec![SirStmt::Return(Some(expr.clone()))]);
        golda::egraph::saturate_function_egraph(&mut fun, &CpuFeatures::baseline(), &mut SuperoptReport::default());
        outputs.push(fun.body);
    }
    assert!(outputs.windows(2).all(|pair| pair[0] == pair[1]));
}

#[test]
fn exhausted_budget_keeps_the_entire_original_expression() {
    use golda::egraph::{EGraphLimits, saturate_function_egraph_with_limits};
    let expr = bin(BinOp::Add, v(0), i(0));
    for limits in [
        EGraphLimits { max_nodes: 1, ..Default::default() },
        EGraphLimits { max_candidates: 0, ..Default::default() },
        EGraphLimits { max_work: 0, ..Default::default() },
        EGraphLimits { max_output_nodes: 0, ..Default::default() },
    ] {
        let mut fun = function("budget", Type::int(), vec![local()], vec![SirStmt::Return(Some(expr.clone()))]);
        let mut report = SuperoptReport::default();
        saturate_function_egraph_with_limits(&mut fun, &CpuFeatures::baseline(), &mut report, limits);
        assert_eq!(fun.body, vec![SirStmt::Return(Some(expr.clone()))]);
        assert_eq!(report.egraph_saturations, 0);
    }
}

#[test]
fn extraction_preserves_deep_valid_arithmetic_without_inventing_zero() {
    fn eval(e: &SirExpr, args: &[i64]) -> i64 {
        match e {
            SirExpr::Int(n) => *n,
            SirExpr::Var(slot) => args[*slot],
            SirExpr::Binary { op: BinOp::Add, lhs, rhs, .. } => eval(lhs, args).wrapping_add(eval(rhs, args)),
            SirExpr::Binary { op: BinOp::Sub, lhs, rhs, .. } => eval(lhs, args).wrapping_sub(eval(rhs, args)),
            SirExpr::Lea { base, index, scale, disp } => base.as_deref().map_or(0, |x| eval(x, args)).wrapping_add(eval(index, args).wrapping_mul(*scale as i64)).wrapping_add(*disp as i64),
            other => panic!("unexpected egraph expression {other:?}"),
        }
    }
    let mut nested = v(0);
    for slot in 1..40 { nested = bin(BinOp::Sub, nested, v(slot)); }
    let input = bin(BinOp::Add, nested, i(0));
    let mut fun = function("deep_valid", Type::int(), vec![local(); 40], vec![SirStmt::Return(Some(input.clone()))]);
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &CpuFeatures::baseline(), &mut report);
    assert!(report.egraph_saturations > 0, "the expression should exercise extraction");
    let SirStmt::Return(Some(actual)) = &fun.body[0] else { panic!("missing return") };
    for seed in [-100, -1, 0, 1, 100, i64::MAX] {
        let args: Vec<_> = (0..40).map(|i| seed.wrapping_add(i * 13)).collect();
        assert_eq!(eval(actual, &args), eval(&input, &args), "seed {seed}");
    }
}

// ---------------------------------------------------------------------------
// S12 stage-1 exit gating: FMA precondition (hard deny) + F3 expr capsule
// admission at the extraction site (`admit_egraph_extraction`).
// ---------------------------------------------------------------------------

fn fbin_fm(op: BinOp, a: SirExpr, b: SirExpr, fast_math: bool) -> SirExpr {
    SirExpr::FloatBin { op, lhs: Box::new(a), rhs: Box::new(b), fast_math }
}
fn fb(x: f64) -> SirExpr {
    SirExpr::FloatBits(x.to_bits())
}
fn bx(e: SirExpr) -> Box<SirExpr> {
    Box::new(e)
}
fn empty_frame() -> golda::trust::ExprCapsuleFrame<'static> {
    golda::trust::ExprCapsuleFrame { func_map: std::collections::HashMap::new(), strings: &[] }
}
fn counters(report: &SuperoptReport) -> (usize, usize) {
    (report.p7_capsule_rejected, report.p7_capsule_admitted)
}

#[test]
fn fma_precondition_denies_non_fast_math_with_provable_divergence() {
    use golda::egraph::fma_contraction_permitted;

    // Provable ULP divergence: a = b = 1 + 2^-27, c = -(1 + 2^-26).
    // Unfused: fl(fl(a*b) + c) = fl((1 + 2^-26) - (1 + 2^-26)) = 0.
    // Fused:   fl(a*b + c exact) = 2^-54 (the 2^-54 tail survives).
    let a = 1.0f64 + 2f64.powi(-27);
    let b = a;
    let c = -(1.0f64 + 2f64.powi(-26));
    let unfused = a * b + c;
    let fused = a.mul_add(b, c);
    assert_eq!(unfused, 0.0);
    assert_eq!(fused, 2f64.powi(-54));
    assert_ne!(unfused.to_bits(), fused.to_bits(), "the contraction must be observably different");

    let mul_false = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, fb(a), fb(b), false), fb(c), true);
    assert!(!fma_contraction_permitted(&mul_false), "Mul without fast_math must deny");
    let add_false = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, fb(a), fb(b), true), fb(c), false);
    assert!(!fma_contraction_permitted(&add_false), "Add without fast_math must deny");
    let all_true = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, fb(a), fb(b), true), fb(c), true);
    assert!(fma_contraction_permitted(&all_true), "full fast_math pattern must permit");

    // Non-pattern float ops do not block: only Mul/Add consume the license.
    let with_div = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, fb(a), fb(b), true), fbin_fm(BinOp::Div, fb(c), fb(2.0), false), true);
    assert!(fma_contraction_permitted(&with_div));
}

#[test]
fn admit_extraction_hard_denies_fma_without_fast_math_any_policy() {
    use golda::egraph::admit_egraph_extraction;
    use golda::trust::Policy;

    // Vars pattern without fast_math permission -> Fma candidate.
    // Hard deny under EVERY policy; no capsule counters move.
    let before = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, v(0), v(1), false), v(2), true);
    let candidate = SirExpr::Fma { a: bx(v(0)), b: bx(v(1)), c: bx(v(2)) };
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut report = SuperoptReport::default();
        assert!(!admit_egraph_extraction(&before, &candidate, &empty_frame(), policy, &mut report),
            "non-fast_math FMA contraction must hard-deny under {policy:?}");
        assert_eq!(counters(&report), (0, 0), "hard deny records no capsule counters");
    }

    // With fast_math permission the precondition passes and the capsule
    // algebra decides: sampled float-bit envs diverge (case-mismatch),
    // so Legacy admits-with-record and Certified refuses.
    let before = fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, v(0), v(1), true), v(2), true);
    let mut report = SuperoptReport::default();
    assert!(admit_egraph_extraction(&before, &candidate, &empty_frame(), Policy::Legacy, &mut report));
    assert_eq!(counters(&report), (1, 1));
    let mut report = SuperoptReport::default();
    assert!(!admit_egraph_extraction(&before, &candidate, &empty_frame(), Policy::Certified, &mut report));
    assert_eq!(counters(&report), (1, 0));
}

#[test]
fn admit_extraction_certified_denies_diverging_candidate() {
    use golda::egraph::admit_egraph_extraction;
    use golda::trust::Policy;

    let before = bin(BinOp::Add, v(0), i(1));
    let diverging = bin(BinOp::Add, v(0), i(2));
    let mut report = SuperoptReport::default();
    assert!(!admit_egraph_extraction(&before, &diverging, &empty_frame(), Policy::Certified, &mut report));
    assert_eq!(counters(&report), (1, 0));
    let mut report = SuperoptReport::default();
    assert!(admit_egraph_extraction(&before, &diverging, &empty_frame(), Policy::Legacy, &mut report),
        "Legacy admits-with-record, as today");
    assert_eq!(counters(&report), (1, 1));

    // A genuinely equivalent candidate passes the capsule everywhere.
    let equivalent = bin(BinOp::Add, i(1), v(0));
    let mut report = SuperoptReport::default();
    assert!(admit_egraph_extraction(&before, &equivalent, &empty_frame(), Policy::Certified, &mut report));
    assert_eq!(counters(&report), (0, 1));
}

#[test]
fn admit_extraction_identical_passes_through_without_capsule() {
    use golda::egraph::admit_egraph_extraction;
    use golda::trust::Policy;

    let before = bin(BinOp::Add, v(0), bin(BinOp::Mul, v(1), i(3)));
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut report = SuperoptReport::default();
        assert!(admit_egraph_extraction(&before, &before.clone(), &empty_frame(), policy, &mut report));
        assert_eq!(counters(&report), (0, 0), "identical extraction must not run the capsule");
    }
    // Identical Fma on both sides: pass-through (no new contraction).
    let fma = SirExpr::Fma { a: bx(v(0)), b: bx(v(1)), c: bx(v(2)) };
    let mut report = SuperoptReport::default();
    assert!(admit_egraph_extraction(&fma, &fma.clone(), &empty_frame(), Policy::Certified, &mut report));
    assert_eq!(counters(&report), (0, 0));
}

#[test]
fn saturate_certified_keeps_unfused_fma_const() {
    // Site-level pin of the whole gate on the provably-divergent
    // constants (fast_math=true, so the precondition passes; the
    // capsule is what refuses under Certified).
    let a = 1.0f64 + 2f64.powi(-27);
    let c = -(1.0f64 + 2f64.powi(-26));
    let cpu = CpuFeatures { fma: true, ..CpuFeatures::baseline() };
    let mk = || fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, fb(a), fb(a), true), fb(c), true);

    let mut fun = function("s12_certified", Type::float(), vec![local_float(); 3], vec![SirStmt::Return(Some(mk()))]);
    let mut report = SuperoptReport::default();
    report.p7_policy = golda::trust::Policy::Certified;
    golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
    let SirStmt::Return(Some(out)) = &fun.body[0] else { unreachable!() };
    assert!(!has_node(out, &|e| matches!(e, SirExpr::Fma { .. })), "Certified must keep the unfused form, got {out:?}");
    assert!(has_node(out, &|e| matches!(e, SirExpr::FloatBin { op: BinOp::Mul, .. })), "original Mul must survive intact");
    assert_eq!(report.fma_contractions, 0);
    assert_eq!(counters(&report), (1, 0));
    assert!(report.egraph_saturations >= 1, "saturation accounting unchanged on deny path");

    // Legacy twin: same program contracts (admit-with-record).
    let mut fun = function("s12_legacy", Type::float(), vec![local_float(); 3], vec![SirStmt::Return(Some(mk()))]);
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut fun, &cpu, &mut report);
    let SirStmt::Return(Some(out)) = &fun.body[0] else { unreachable!() };
    assert!(has_node(out, &|e| matches!(e, SirExpr::Fma { .. })), "Legacy must contract, got {out:?}");
    assert_eq!(report.fma_contractions, 1);
    assert_eq!(counters(&report), (1, 1));
}

#[test]
fn saturate_certified_applies_equivalent_int_extraction() {
    fn eval(e: &SirExpr, x: i64) -> i64 {
        match e {
            SirExpr::Int(n) => *n,
            SirExpr::Var(_) => x,
            SirExpr::Binary { op: BinOp::Add, lhs, rhs, .. } => eval(lhs, x).wrapping_add(eval(rhs, x)),
            SirExpr::Lea { index, scale, disp, .. } => eval(index, x).wrapping_mul(i64::from(*scale)).wrapping_add(i64::from(*disp)),
            other => panic!("unexpected extracted form {other:?}"),
        }
    }
    let input = bin(BinOp::Add, bin(BinOp::Add, v(0), i(1)), i(2));
    let mut fun = function("s12_int", Type::int(), vec![local(); 1], vec![SirStmt::Return(Some(input.clone()))]);
    let mut report = SuperoptReport::default();
    report.p7_policy = golda::trust::Policy::Certified;
    golda::egraph::saturate_function_egraph(&mut fun, &CpuFeatures::baseline(), &mut report);
    let SirStmt::Return(Some(out)) = &fun.body[0] else { unreachable!() };
    assert!(has_node(out, &|e| matches!(e, SirExpr::Lea { .. })), "equivalent extraction must apply under Certified, got {out:?}");
    assert_eq!(counters(&report), (0, 1), "capsule accepted on all sampled cases");
    for x in [-5i64, 0, 1, 41, i64::MAX] {
        assert_eq!(eval(out, x), eval(&input, x), "extracted form must compute x+3 at {x}");
    }
}

#[test]
fn admit_extraction_fma_precondition_fires_when_before_has_fma() {
    use golda::egraph::{admit_egraph_extraction, fma_contraction_permitted};
    use golda::trust::Policy;

    // S12 debt regression: the precondition trigger is candidate-side.
    // Before already contains a licensed Fma AND a non-fast_math
    // Mul/Add pattern; the candidate keeps the first Fma and adds a
    // contraction of the second pattern. The precondition must fire
    // (hard deny, zero counters) even though an Fma was already present.
    let before = bin(
        BinOp::Add,
        SirExpr::Fma { a: bx(v(0)), b: bx(v(1)), c: bx(v(2)) },
        fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, v(3), v(4), false), v(5), true),
    );
    assert!(!fma_contraction_permitted(&before));
    let candidate = bin(
        BinOp::Add,
        SirExpr::Fma { a: bx(v(0)), b: bx(v(1)), c: bx(v(2)) },
        SirExpr::Fma { a: bx(v(3)), b: bx(v(4)), c: bx(v(5)) },
    );
    for policy in [Policy::Legacy, Policy::Certified] {
        let mut report = SuperoptReport::default();
        assert!(!admit_egraph_extraction(&before, &candidate, &empty_frame(), policy, &mut report),
            "second contraction on non-fast_math pattern must hard-deny under {policy:?}");
        assert_eq!(counters(&report), (0, 0));
    }

    // Control: same shape with the Mul licensed -> precondition passes
    // and the capsule decides (Legacy admits; counters move).
    let before_ok = bin(
        BinOp::Add,
        SirExpr::Fma { a: bx(v(0)), b: bx(v(1)), c: bx(v(2)) },
        fbin_fm(BinOp::Add, fbin_fm(BinOp::Mul, v(3), v(4), true), v(5), true),
    );
    assert!(fma_contraction_permitted(&before_ok));
    let mut report = SuperoptReport::default();
    assert!(admit_egraph_extraction(&before_ok, &candidate, &empty_frame(), Policy::Legacy, &mut report));
    assert!(report.p7_capsule_admitted >= 1, "capsule must have run and recorded");
}
