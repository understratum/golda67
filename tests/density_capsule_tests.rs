//! S13 density-admission pins (design §C5): per-segment structural
//! contract + region-capsule gating of density replacements.
//! Structural violations (live-out coverage, appended-temp freshness,
//! candidate forms outside the pure-int frame, smuggled reads) are
//! hard denies under every policy with no counter movement; sampled
//! divergence follows the capsule policy algebra (Certified refuses,
//! Legacy admits-with-record) on the p7_capsule_* counters.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type};
use golda::span::Span;
use golda::trust::Policy;

fn bx(e: SirExpr) -> Box<SirExpr> { Box::new(e) }
fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
fn i(x: i64) -> SirExpr { SirExpr::Int(x) }
fn bin(op: BinOp, a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: bx(a),
        rhs: bx(b),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn let_(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn counters(report: &SuperoptReport) -> (usize, usize) {
    (report.p7_capsule_rejected, report.p7_capsule_admitted)
}
fn admit(before: &[SirStmt], cand: &[SirStmt], base: usize, cand_locals: usize, policy: Policy) -> (bool, (usize, usize)) {
    let mut report = SuperoptReport::default();
    let ok = golda::superopt::admit_density_segment(before, cand, base, cand_locals, policy, &mut report);
    (ok, counters(&report))
}

#[test]
fn shift_drift_denied_under_certified_recorded_under_legacy() {
    // SIR shift semantics mask the amount (&63): x << 64 == x.
    // A drifted engine model (unmasked shift annihilates) emits 0.
    // The capsule must catch it: Certified refuses, Legacy records.
    let before = vec![let_(1, bin(BinOp::Shl, v(0), i(64)))];
    let drifted = vec![let_(1, i(0))];
    let (ok, c) = admit(&before, &drifted, 2, 2, Policy::Certified);
    assert!(!ok, "shift-drift candidate must be refused under Certified");
    assert_eq!(c, (1, 0));
    let (ok, c) = admit(&before, &drifted, 2, 2, Policy::Legacy);
    assert!(ok, "Legacy admits-with-record (pre-S13 behavior)");
    assert_eq!(c, (1, 1));

    // Control: the SIR-true equivalent (x itself) accepts everywhere.
    let equivalent = vec![let_(1, v(0))];
    let (ok, c) = admit(&before, &equivalent, 2, 2, Policy::Certified);
    assert!(ok);
    assert_eq!(c, (0, 1));
}

#[test]
fn live_out_violation_hard_denies_any_policy() {
    // Before defines slots {1, 2}; slot 2 reads slot 1's new value.
    // A candidate dropping either def breaks the live-out contract
    // (a later read outside the segment would go stale): hard deny
    // under every policy, no counters.
    let before = vec![let_(1, v(0)), SirStmt::Assign { slot: 2, val: v(1) }];
    for cand in [
        vec![let_(2, v(0))],              // drops def of 1
        vec![let_(1, v(0))],              // drops def of 2
        vec![let_(1, v(0)), let_(1, v(0))], // drops def of 2 (dup write)
    ] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let (ok, c) = admit(&before, &cand, 3, 3, policy);
            assert!(!ok, "live-out violation must hard-deny under {policy:?}");
            assert_eq!(c, (0, 0), "structural deny moves no capsule counters");
        }
    }
}

#[test]
fn appended_temp_collision_hard_denies_and_fresh_temp_accepts() {
    let before = vec![let_(1, v(0))];
    // Write to frame slot 0 (not a before-def, not fresh): collision.
    let collision = vec![let_(1, v(0)), let_(0, v(1))];
    for policy in [Policy::Legacy, Policy::Certified] {
        let (ok, c) = admit(&before, &collision, 2, 2, policy);
        assert!(!ok, "frame-slot collision must hard-deny under {policy:?}");
        assert_eq!(c, (0, 0));
    }
    // Write beyond the appended locals actually provided: also a collision.
    let oob_temp = vec![let_(5, v(0)), let_(1, v(5))];
    let (ok, c) = admit(&before, &oob_temp, 2, 3, Policy::Legacy);
    assert!(!ok);
    assert_eq!(c, (0, 0));

    // Fresh temp in [base_local, candidate_locals) is accepted and the
    // capsule confirms equivalence through it.
    let fresh = vec![let_(2, v(0)), let_(1, v(2))];
    let (ok, c) = admit(&before, &fresh, 2, 3, Policy::Certified);
    assert!(ok, "fresh appended temp must be admitted");
    assert_eq!(c, (0, 1));
}

#[test]
fn candidate_forms_outside_frame_deny_structurally() {
    let before = vec![let_(1, v(0))];
    // Call / Index / FloatBin in the candidate: outside the pure-int
    // frame the density gate promises — structural deny, never a panic.
    let call = vec![let_(1, SirExpr::Call { func_name: "f".into(), args: vec![v(0)] })];
    let index = vec![let_(1, SirExpr::Index { base_slot: 0, idx: bx(i(0)), elem_size: 8 })];
    let float = vec![let_(1, SirExpr::FloatBin { op: BinOp::Add, lhs: bx(v(0)), rhs: bx(v(0)), fast_math: false })];
    for cand in [&call, &index, &float] {
        for policy in [Policy::Legacy, Policy::Certified] {
            let (ok, c) = admit(&before, cand, 2, 2, policy);
            assert!(!ok, "out-of-frame candidate form must deny under {policy:?}");
            assert_eq!(c, (0, 0));
        }
    }
    // Smuggled read: candidate reads frame slot 7 which the before
    // segment never reads (not a live-in) — hard deny.
    let smuggled = vec![let_(1, v(7))];
    let (ok, c) = admit(&before, &smuggled, 8, 8, Policy::Legacy);
    assert!(!ok);
    assert_eq!(c, (0, 0));
}

#[test]
fn live_ins_are_order_aware() {
    // Slot 2 is read by stmt 1 BEFORE its def in stmt 2: live-in = {2}.
    // An order-blind free-slot scan (all defs subtracted upfront)
    // would miss it; the verifier's definite-init check would then
    // reject the witness and Certified would refuse. The equivalent
    // reordered candidate must accept under Certified.
    let before = vec![let_(1, bin(BinOp::Add, v(2), i(1))), SirStmt::Assign { slot: 2, val: v(1) }];
    let candidate = vec![let_(2, bin(BinOp::Add, v(2), i(1))), let_(1, v(2))];
    let (ok, c) = admit(&before, &candidate, 3, 3, Policy::Certified);
    assert!(ok, "order-aware live-in {{2}} must admit the equivalent candidate");
    assert_eq!(c, (0, 1));
}

#[test]
fn site_level_density_replacement_is_capsule_admitted() {
    // a = b = c = x*2 shared subcomputation: density materializes the
    // shared product as a temp (the compiler_tests density shape).
    let locals: Vec<LocalSlot> = (0..2)
        .map(|k| LocalSlot { name: format!("s{k}"), ty: Type::int(), qword_count: 1 })
        .collect();
    // (x+1) shared twice inside one output: a cheaper derivation
    // exists (3 instr -> 2), so density must fire and the capsule
    // must admit the replacement.
    let body = vec![
        let_(1, bin(BinOp::Add, bin(BinOp::Add, v(0), i(1)), bin(BinOp::Add, v(0), i(1)))),
        SirStmt::Return(Some(v(1))),
    ];
    let mk = || SirFunc {
        name: "main".into(),
        params: vec![("x".into(), Type::int(), 0)],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: locals.clone(),
        body: body.clone(),
        span: Span::new(0, 0),
    };

    let mut fun = mk();
    let mut report = SuperoptReport::default();
    golda::superopt::superoptimize_function(&mut fun, &[], &mut report);
    assert!(report.density_superoptimized_blocks >= 1, "density must fire under Legacy");
    assert!(report.p7_capsule_admitted >= 1, "capsule must have admitted the replacement(s)");
    // (Appended-temp freshness is pinned at admission level above;
    // whether this shape materializes a temp is engine-internal.)

    // Certified twin: the replacement is a true equivalence over the
    // pure-int op set, so the region capsule accepts and density fires.
    let mut fun = mk();
    let mut report = SuperoptReport::default();
    report.p7_policy = Policy::Certified;
    golda::superopt::superoptimize_function(&mut fun, &[], &mut report);
    assert!(report.density_superoptimized_blocks >= 1, "density must fire under Certified on a true equivalence");
    assert!(report.p7_capsule_admitted >= 1);
    assert_eq!(report.p7_capsule_rejected, 0);
}
