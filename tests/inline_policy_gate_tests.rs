#![forbid(unsafe_code)]
//! Slice 3 (audit finding 8): the common inline policy gate.
//! All whole-program inlining paths — normal witness-gated
//! expansions, CfgGraph terminators, and the SRET inliner —
//! share `admit_with_policy` semantics: Certified fail-closed,
//! Legacy admit-with-record (deny class recorded, expansion
//! still applied). Previously the SRET inliner and CfgGraph
//! terminators inlined ungated at every policy, and the normal
//! gate hard-denied at every policy.

use golda::ast::{
    BinOp, Interval, LocalSlot, OptTier, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    SuperoptReport, Type,
};
use golda::span::Span;
use golda::trust::{admit_sret_inline_expansion, Policy, StmtWitness};

fn iv() -> Interval {
    Interval::full_i64()
}
fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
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
fn call(n: &str, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::Call {
        func_name: n.to_string(),
        args,
    }
}

/// Normal path (nested arg0 deny shape): the deny is recorded at
/// both policies; Certified rejects the expansion, Legacy
/// admits-with-record.
#[test]
fn normal_path_policy_diverges_on_deny() {
    let src = r#"
        fn noisy(x: int) -> int { println(x); return x }
        fn inc(v: int) -> int { return v + 1 }
        fn add2(a: int, b: int) -> int { return a + b }
        fn main() -> int { let r = add2(inc(noisy(7)), noisy(41)); println(r); return 0 }
    "#;
    let leg = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Legacy).unwrap();
    let cert =
        golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    assert_eq!(leg.report.p7_rejected_dropped_effect, 1);
    assert_eq!(cert.report.p7_rejected_dropped_effect, 1);
    assert_eq!(leg.report.whole_prog_inlined, 2);
    assert_eq!(cert.report.whole_prog_inlined, 0);
}

/// CfgGraph Branch terminator with genuine expansions: previously
/// inlined ungated with events counted and discarded (no
/// admission counters moved). Now gated — Accept increments
/// `p7_admitted` at both policies.
#[test]
fn cfgraph_terminator_events_are_gated_accept() {
    for pol in [Policy::Legacy, Policy::Certified] {
        let base_src = "fn noisy(v: int) -> int { return v + 1 }\nfn inc(v: int) -> int { return v + 1 }\nfn add2(a: int, b: int) -> int { return a + b }\nfn main() -> int { return add2(inc(noisy(7)), 41) }";
        let mut p = golda::compile_to_sir_with_tier(base_src, OptTier::O0).unwrap();
        let main = p.funcs.iter_mut().find(|f| f.name == "main").unwrap();
        main.locals.push(LocalSlot {
            name: "x".to_string(),
            ty: Type::int(),
            qword_count: 1,
        });
        let cond = bin(
            BinOp::Eq,
            call(
                "add2",
                vec![call("inc", vec![call("noisy", vec![int(7)])]), int(41)],
            ),
            int(50),
        );
        main.body = vec![SirStmt::CfgGraph {
            entry: 0,
            blocks: vec![
                SirCfgBlock {
                    id: 0,
                    stmts: vec![],
                    term: SirCfgTerm::Branch {
                        cond,
                        then_bb: 1,
                        else_bb: 2,
                    },
                },
                SirCfgBlock {
                    id: 1,
                    stmts: vec![SirStmt::Assign {
                        slot: 0,
                        val: int(5),
                    }],
                    term: SirCfgTerm::Jump(3),
                },
                SirCfgBlock {
                    id: 2,
                    stmts: vec![],
                    term: SirCfgTerm::Jump(3),
                },
                SirCfgBlock {
                    id: 3,
                    stmts: vec![],
                    term: SirCfgTerm::Return(Some(var(0))),
                },
            ],
        }];
        let mut rep = SuperoptReport::default();
        rep.p7_policy = pol;
        golda::whole_prog::run_whole_program_opt(&mut p, &mut rep);
        assert_eq!(rep.p7_admitted, 3, "{pol:?}");
        assert_eq!(rep.whole_prog_inlined, 3, "{pol:?}");
        assert_eq!(rep.p7_rejected_dropped_effect, 0, "{pol:?}");
    }
}

/// CfgGraph Branch terminator with the deny shape: Certified
/// keeps the calls (inl=0) and records the deny; Legacy
/// admits-with-record.
#[test]
fn cfgraph_terminator_deny_policy() {
    let base_src = "fn noisy(x: int) -> int { println(x); return x }\nfn inc(v: int) -> int { return v + 1 }\nfn add2(a: int, b: int) -> int { return a + b }\nfn main() -> int { return add2(inc(noisy(7)), 41) }";
    let run = |pol: Policy| {
        let mut p = golda::compile_to_sir_with_tier(base_src, OptTier::O0).unwrap();
        let main = p.funcs.iter_mut().find(|f| f.name == "main").unwrap();
        main.locals.push(LocalSlot {
            name: "x".to_string(),
            ty: Type::int(),
            qword_count: 1,
        });
        let cond = bin(
            BinOp::Eq,
            call(
                "add2",
                vec![call("inc", vec![call("noisy", vec![int(7)])]), int(41)],
            ),
            int(50),
        );
        main.body = vec![SirStmt::CfgGraph {
            entry: 0,
            blocks: vec![
                SirCfgBlock {
                    id: 0,
                    stmts: vec![],
                    term: SirCfgTerm::Branch {
                        cond,
                        then_bb: 1,
                        else_bb: 2,
                    },
                },
                SirCfgBlock {
                    id: 1,
                    stmts: vec![SirStmt::Assign {
                        slot: 0,
                        val: int(5),
                    }],
                    term: SirCfgTerm::Jump(3),
                },
                SirCfgBlock {
                    id: 2,
                    stmts: vec![],
                    term: SirCfgTerm::Jump(3),
                },
                SirCfgBlock {
                    id: 3,
                    stmts: vec![],
                    term: SirCfgTerm::Return(Some(var(0))),
                },
            ],
        }];
        let mut rep = SuperoptReport::default();
        rep.p7_policy = pol;
        golda::whole_prog::run_whole_program_opt(&mut p, &mut rep);
        rep
    };
    let cert = run(Policy::Certified);
    assert_eq!(cert.whole_prog_inlined, 0);
    assert_eq!(cert.p7_rejected_dropped_effect, 1);
    let leg = run(Policy::Legacy);
    assert_eq!(leg.p7_rejected_dropped_effect, 1);
    assert_eq!(leg.whole_prog_inlined, 2);
}

/// SRET genuine expansion: checker-Accept at both policies (the
/// site's segment is exactly the re-derived remap), so the
/// inliner still fires — now through the gate, with the
/// admission counted.
#[test]
fn sret_genuine_expansion_admitted_both_policies() {
    let src = r#"
        struct Pair { value: int }
        fn mk(x: int) -> Pair { return new Pair { value: x } }
        fn main() -> int { let p = mk(7); println(p.value); return 0 }
    "#;
    for pol in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, pol).unwrap();
        assert_eq!(p.report.whole_prog_inlined, 1, "{pol:?}");
    }
}

/// SRET with zero regular params: no binding pins the allocation
/// base, so the checker takes it from the caller frame length
/// (the site's allocation). Accept at both policies; a retained
/// SRET call at O2 would fail SIR verification (E0901), so the
/// deny-and-retain direction is not available here.
#[test]
fn sret_zero_param_expansion_admitted_both_policies() {
    let src = r#"
        struct Pair { value: int }
        fn mk0() -> Pair { return new Pair { value: 3 } }
        fn main() -> int { let p = mk0(); println(p.value); return 0 }
    "#;
    for pol in [Policy::Legacy, Policy::Certified] {
        let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, pol).unwrap();
        assert_eq!(p.report.whole_prog_inlined, 1, "{pol:?}");
    }
}

/// Checker-level SRET gate semantics: a witness the checker
/// denies (here: no call statement at all) is rejected under
/// Certified and admitted-with-record under Legacy; the deny
/// class is recorded either way and no admission is counted.
#[test]
fn sret_gate_policy_semantics_on_deny() {
    let func = SirFunc {
        name: "main".to_string(),
        params: Vec::new(),
        ret_ty: Type::Void,
        is_pure: false,
        is_async: false,
        locals: Vec::new(),
        body: Vec::new(),
        span: Span::default(),
    };
    let w = StmtWitness {
        rule: "sret_inline_expansion".to_string(),
        before: Vec::new(),
        after: Vec::new(),
        callee: None,
    };
    let mut rep = SuperoptReport::default();
    rep.p7_policy = Policy::Certified;
    assert!(!admit_sret_inline_expansion(&w, &func, &mut rep));
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 0);

    let mut rep = SuperoptReport::default();
    rep.p7_policy = Policy::Legacy;
    assert!(admit_sret_inline_expansion(&w, &func, &mut rep));
    assert_eq!(rep.p7_rejected_pattern_mismatch, 1);
    assert_eq!(rep.p7_admitted, 0);
}
