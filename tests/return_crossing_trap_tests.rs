#![forbid(unsafe_code)]
//! Residuals package T2 (audit finding 7): adversarial probe for
//! Return-crossing DCE and the nontermination contract.
//!
//! Attempted shapes (raw SIR -- the frontend rejects
//! unproven-nonzero `/` at E0101, so trapping Div is a raw-SIR
//! shape, exactly the audit's evidence class): each shape is
//! evaluated with the reference evaluator before/after the
//! scalar LICM/DCE pipeline (`run_ssa_mem_licm_dce` +
//! `finalize_scalar_codegen_prep`, the same entry tiers use)
//! under Certified and Legacy.
//!
//! 1. `dead_div`: dead trapping store before the return.
//! 2. `c14_guard`: C14 forwarding shape -- Div let, early-return
//!    guard, later use (slice-2 droppable gate).
//! 3. `licm_guard`: invariant trapping let after an in-loop
//!    return guard (LICM hoist would trap before the guard).
//! 4. `read_after_return`: the only read sits after a Return
//!    (function-wide deadness scans crossing Return).
//! 5. `dead_chain`: dead Div overwritten twice (DSE chain).
//! 6. `while_true_retained`: nontermination preservation.
//! 7. `licm_call_no_hoist`: invariant effectful Call after an
//!    in-loop return guard (observation count must stay 0).
//!
//! Measured outcome (probe, pre-pin): no Certified
//! counterexample -- every trapping shape keeps its trap and
//! the guard shapes keep their untrapped result under
//! Certified. Under Legacy the checker-gated paths admit with
//! record (documented policy semantics, same as slices 1-2);
//! after the T1 predicate tightening the *site* guards no
//! longer even attempt trapping forms, which the per-shape
//! Legacy asserts below record as measured. No production code
//! changed for T2 (STOP rule: no counterexample, no invented
//! fix); these pins lock the attempted shapes.

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::reference_eval::{self, Value as RefValue};
use golda::span::Span;
use golda::stdlib::StdFn;
use golda::trust::Policy;

fn iv() -> Interval {
    Interval::full_i64()
}
fn v(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn i(x: i64) -> SirExpr {
    SirExpr::Int(x)
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: iv(),
        rhs_iv: iv(),
    }
}
fn div(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Div, a, b)
}
fn add(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Add, a, b)
}
fn ret(e: SirExpr) -> SirStmt {
    SirStmt::Return(Some(e))
}
fn let_(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}

fn func(name: &str, nparams: usize, total: usize, body: Vec<SirStmt>) -> SirFunc {
    let mut locals = Vec::new();
    let mut params = Vec::new();
    for s in 0..total.max(nparams) {
        locals.push(LocalSlot {
            name: format!("l{s}"),
            ty: Type::int(),
            qword_count: 1,
        });
        if s < nparams {
            params.push((format!("p{s}"), Type::int(), s));
        }
    }
    SirFunc {
        name: name.to_string(),
        params,
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals,
        body,
        span: Span::default(),
    }
}

fn prog(f: SirFunc) -> CompiledProgram {
    let is_main = f.name == "main";
    let mut funcs = vec![f];
    if !is_main {
        funcs.push(func("main", 0, 0, vec![ret(i(0))]));
    }
    CompiledProgram {
        funcs,
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    }
}

fn pass(p: &CompiledProgram, pol: Policy) -> CompiledProgram {
    let mut q = p.clone();
    for f in &mut q.funcs {
        let mut rep = SuperoptReport::default();
        rep.p7_policy = pol;
        golda::ssa_opt::run_ssa_mem_licm_dce(f, &mut rep);
        golda::ssa_opt::finalize_scalar_codegen_prep(f, &mut rep);
    }
    q
}

fn eval_f(p: &CompiledProgram, fname: &str, args: &[i64]) -> Result<i64, String> {
    let vals: Vec<RefValue> = args.iter().map(|a| RefValue::Int(*a)).collect();
    let mut fuel = 1_000_000usize;
    match reference_eval::evaluate(p, fname, &vals, &mut fuel) {
        Ok(RefValue::Int(x)) => Ok(x),
        Ok(other) => Err(format!("Ok({other:?})")),
        Err(e) => Err(format!("Err({e:?})")),
    }
}

fn trap_preserved(shape: &str, p: &CompiledProgram, fname: &str, args: &[i64]) {
    assert_eq!(
        eval_f(p, fname, args),
        Err("Err(ZeroDivisor)".to_string()),
        "{shape}: original must trap on d=0"
    );
    for pol in [Policy::Certified, Policy::Legacy] {
        let after = eval_f(&pass(p, pol), fname, args);
        assert_eq!(
            after,
            Err("Err(ZeroDivisor)".to_string()),
            "{shape} {pol:?}: trap must be preserved after the ssa pipeline"
        );
    }
}

#[test]
fn dead_div_trap_preserved() {
    let p = prog(func("f", 1, 2, vec![let_(1, div(i(10), v(0))), ret(i(0))]));
    trap_preserved("dead_div", &p, "f", &[0]);
}

#[test]
fn c14_guard_trap_preserved() {
    let p = prog(func(
        "f",
        2,
        3,
        vec![
            let_(2, div(i(10), v(0))),
            SirStmt::If {
                cond: bin(BinOp::Ne, v(1), i(0)),
                then_body: vec![ret(i(7))],
                else_body: vec![],
            },
            ret(v(2)),
        ],
    ));
    trap_preserved("c14_guard", &p, "f", &[0, 1]);
}

#[test]
fn read_after_return_trap_preserved() {
    let p = prog(func(
        "f",
        1,
        2,
        vec![let_(1, div(i(10), v(0))), ret(i(0)), SirStmt::Expr(v(1))],
    ));
    trap_preserved("read_after_return", &p, "f", &[0]);
}

#[test]
fn dead_chain_trap_preserved() {
    let p = prog(func(
        "f",
        1,
        2,
        vec![
            let_(1, div(i(10), v(0))),
            assign(1, i(3)),
            assign(1, i(4)),
            ret(i(0)),
        ],
    ));
    trap_preserved("dead_chain", &p, "f", &[0]);
}

#[test]
fn licm_guard_not_hoisted() {
    // done=1: the guard returns s=0 before the Div evaluates on
    // the first iteration. Hoisting the invariant Div above the
    // loop would trap with d=0.
    let p = prog(func(
        "f",
        3,
        6,
        vec![
            let_(3, i(0)),
            let_(4, i(0)),
            SirStmt::While {
                cond: bin(BinOp::Lt, v(4), v(1)),
                body: vec![
                    SirStmt::If {
                        cond: bin(BinOp::Ne, v(2), i(0)),
                        then_body: vec![ret(v(3))],
                        else_body: vec![],
                    },
                    let_(5, div(i(10), v(0))),
                    assign(3, add(v(3), v(5))),
                    assign(4, add(v(4), i(1))),
                ],
            },
            ret(v(3)),
        ],
    ));
    assert_eq!(eval_f(&p, "f", &[0, 5, 1]), Ok(0), "original must not trap");
    for pol in [Policy::Certified, Policy::Legacy] {
        assert_eq!(
            eval_f(&pass(&p, pol), "f", &[0, 5, 1]),
            Ok(0),
            "licm_guard {pol:?}: guard result preserved, no hoisted trap"
        );
    }
}

#[test]
fn while_true_retained_both_policies() {
    let p = prog(func(
        "f",
        1,
        2,
        vec![
            let_(1, i(0)),
            SirStmt::While {
                cond: SirExpr::Bool(true),
                body: vec![assign(1, add(v(1), i(1)))],
            },
            ret(v(1)),
        ],
    ));
    for pol in [Policy::Certified, Policy::Legacy] {
        let q = pass(&p, pol);
        let dbg = format!("{:?}", q.funcs[0].body);
        assert!(dbg.contains("While"), "while_true {pol:?}: loop must be retained");
    }
}

#[test]
fn licm_effectful_call_not_hoisted() {
    let side = func(
        "side",
        0,
        0,
        vec![
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::Println,
                args: vec![i(9)],
            }),
            ret(i(10)),
        ],
    );
    let f = func(
        "f",
        2,
        5,
        vec![
            let_(2, i(0)),
            let_(3, i(0)),
            SirStmt::While {
                cond: bin(BinOp::Lt, v(3), v(1)),
                body: vec![
                    SirStmt::If {
                        cond: bin(BinOp::Ne, v(0), i(0)),
                        then_body: vec![ret(v(2))],
                        else_body: vec![],
                    },
                    let_(
                        4,
                        SirExpr::Call {
                            func_name: "side".to_string(),
                            args: vec![],
                        },
                    ),
                    assign(2, add(v(2), v(4))),
                    assign(3, add(v(3), i(1))),
                ],
            },
            ret(v(2)),
        ],
    );
    let p = CompiledProgram {
        funcs: vec![f, side, func("main", 0, 0, vec![ret(i(0))])],
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    };
    let obs = |pp: &CompiledProgram| {
        let rec = reference_eval::evaluate_observed(
            pp,
            "f",
            &[RefValue::Int(1), RefValue::Int(3)],
            &mut 1_000_000,
        );
        (format!("{:?}", rec.outcome), rec.observations.len())
    };
    assert_eq!(obs(&p).1, 0, "original: guard returns before any call");
    for pol in [Policy::Certified, Policy::Legacy] {
        let (outcome, n) = obs(&pass(&p, pol));
        assert_eq!(n, 0, "licm_call {pol:?}: effectful call must not hoist above guard");
        assert_eq!(outcome, "Ok(Int(0))", "licm_call {pol:?}");
    }
}
