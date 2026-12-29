#![forbid(unsafe_code)]
//! S16 / design §C14 + §F4: `single_use_forward` stmt-witness gating
//! for single-use let forwarding. The checker recounts the window
//! itself (read count incl. nested bodies and implicit slot reads,
//! writes of the forwarded slot), re-derives init deps and checks
//! them against F4-lite interference over the between-window and
//! pre-read interference inside the use stmt (execution order), and
//! substitutes init itself, comparing structurally with the site
//! stmt. Deterministic obligations hard-deny at any policy.

use golda::ast::{BinOp, Interval, SirExpr, SirFunc, SirStmt, TargetOs, Type};
use golda::span::Span;
use golda::trust::{check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict};

#[path = "support/spawn.rs"]
mod spawn;

fn iv_full() -> Interval {
    Interval::full_i64()
}
fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: iv_full(), rhs_iv: iv_full() }
}
fn add(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Add, l, r)
}
fn mul(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Mul, l, r)
}
fn index(base_slot: usize, idx: SirExpr) -> SirExpr {
    SirExpr::Index { base_slot, idx: Box::new(idx), elem_size: 8 }
}
fn call(name: &str, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::Call { func_name: name.to_string(), args }
}
fn let_(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn expr(e: SirExpr) -> SirStmt {
    SirStmt::Expr(e)
}
fn ret(e: SirExpr) -> SirStmt {
    SirStmt::Return(Some(e))
}
fn if_(cond: SirExpr, then_body: Vec<SirStmt>, else_body: Vec<SirStmt>) -> SirStmt {
    SirStmt::If { cond, then_body, else_body }
}
fn while_(body: Vec<SirStmt>) -> SirStmt {
    SirStmt::While { cond: SirExpr::Bool(true), body }
}
fn index_assign(base_slot: usize, idx: SirExpr, val: SirExpr) -> SirStmt {
    SirStmt::IndexAssign { base_slot, idx, val }
}

fn verdict(w: &StmtWitness) -> WitnessVerdict {
    let f = SirFunc {
        name: "caller".to_string(),
        params: Vec::new(),
        ret_ty: Type::Int(iv_full()),
        is_pure: true,
        is_async: false,
        locals: Vec::new(),
        body: Vec::new(),
        span: Span::default(),
    };
    check_stmt_witness(w, &f)
}

fn witness(before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    StmtWitness {
        rule: "single_use_forward".to_string(),
        before,
        after,
        callee: None,
    }
}

const WD_E: WitnessDeny = WitnessDeny::DroppedEffect;
const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;

#[test]
fn accept_simple_forward() {
    let init = add(var(1), int(1));
    let w = witness(
        vec![let_(5, init.clone()), assign(3, mul(var(5), int(2)))],
        vec![assign(3, mul(init, int(2)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn accept_with_clean_between() {
    let w = witness(
        vec![let_(5, var(1)), assign(2, int(3)), assign(3, var(5))],
        vec![assign(2, int(3)), assign(3, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn deny_dep_write_between() {
    let init = add(var(1), int(1));
    let w = witness(
        vec![let_(5, init.clone()), assign(1, int(9)), assign(3, var(5))],
        vec![assign(1, int(9)), assign(3, init)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// §C14 adversarial: hidden write into the init's load base via
/// IndexAssign in the between window — the F4-lite mem-base scan
/// must catch it (DroppedEffect, evaluated before eligibility).
#[test]
fn deny_mem_base_write_to_load_base() {
    let w = witness(
        vec![
            let_(5, index(7, var(1))),
            index_assign(7, var(2), int(0)),
            assign(3, var(5)),
        ],
        vec![index_assign(7, var(2), int(0)), assign(3, index(7, var(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// §C14 adversarial: intervening Call mutating the heap the init
/// loads from — Call kill rule (init contains loads).
#[test]
fn deny_call_kill_when_init_loads() {
    let w = witness(
        vec![
            let_(5, index(7, var(1))),
            expr(call("mutate", vec![var(7)])),
            assign(3, var(5)),
        ],
        vec![expr(call("mutate", vec![var(7)])), assign(3, index(7, var(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// Load-carrying init with a clean window still denies: the
/// checker mirrors the site's pure-scalar eligibility.
#[test]
fn deny_load_init_clean_window_eligibility() {
    let w = witness(
        vec![let_(5, index(7, var(1))), assign(3, var(5))],
        vec![assign(3, index(7, var(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// §C14 pinned semantics: a use under a loop latch denies (the
/// site's nonloop substitution refuses loopish shapes at every
/// level; forwarding there would need a loop-invariance proof
/// the site never attempts).
#[test]
fn deny_use_inside_loop_pinned() {
    let top = witness(
        vec![let_(5, var(1)), while_(vec![assign(3, var(5))])],
        vec![while_(vec![assign(3, var(1))])],
    );
    assert_eq!(verdict(&top), WitnessVerdict::Deny(WD_P));

    let nested = witness(
        vec![
            let_(5, var(1)),
            if_(var(9), vec![while_(vec![assign(3, var(5))])], Vec::new()),
        ],
        vec![if_(var(9), vec![while_(vec![assign(3, var(1))])], Vec::new())],
    );
    assert_eq!(verdict(&nested), WitnessVerdict::Deny(WD_P));
}

/// §C14 adversarial: recount must see nested reads — a read inside
/// an If branch or While body in the between window makes the
/// total two, denying the window.
#[test]
fn deny_recount_nested_reads() {
    let if_between = witness(
        vec![
            let_(5, var(1)),
            if_(var(9), vec![expr(var(5))], Vec::new()),
            assign(3, var(5)),
        ],
        vec![
            if_(var(9), vec![expr(var(5))], Vec::new()),
            assign(3, var(1)),
        ],
    );
    assert_eq!(verdict(&if_between), WitnessVerdict::Deny(WD_P));

    let while_between = witness(
        vec![
            let_(5, var(1)),
            while_(vec![expr(var(5))]),
            assign(3, var(5)),
        ],
        vec![while_(vec![expr(var(5))]), assign(3, var(1))],
    );
    assert_eq!(verdict(&while_between), WitnessVerdict::Deny(WD_P));
}

/// Positive nested case: the single read sits inside an If branch
/// of the use stmt with no preceding dep write — substitution
/// recursion admits it.
#[test]
fn accept_read_inside_if_branch_of_use() {
    let w = witness(
        vec![let_(5, var(1)), if_(var(9), vec![assign(3, var(5))], Vec::new())],
        vec![if_(var(9), vec![assign(3, var(1))], Vec::new())],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Pre-read interference inside the use stmt: a dep write earlier
/// in the same If branch than the read must deny (execution-order
/// prefix scan) — the site's between-window scan cannot see it.
#[test]
fn deny_if_branch_prefix_write() {
    let init = add(var(1), int(1));
    let w = witness(
        vec![
            let_(5, init.clone()),
            if_(var(9), vec![assign(1, int(5)), expr(var(5))], Vec::new()),
        ],
        vec![if_(var(9), vec![assign(1, int(5)), expr(init)], Vec::new())],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// Read in the If cond evaluates before any branch write: a dep
/// write in the then-branch is harmless and admits.
#[test]
fn accept_read_in_cond_branch_writes_dep() {
    let init = add(var(1), int(1));
    let cond_before = bin(BinOp::Eq, var(5), int(0));
    let w = witness(
        vec![
            let_(5, init.clone()),
            if_(cond_before, vec![assign(1, int(5))], Vec::new()),
        ],
        vec![if_(
            bin(BinOp::Eq, init, int(0)),
            vec![assign(1, int(5))],
            Vec::new(),
        )],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Writes in the other If branch never precede the read.
#[test]
fn accept_read_in_else_write_in_then() {
    let init = add(var(1), int(1));
    let w = witness(
        vec![
            let_(5, init.clone()),
            if_(var(9), vec![assign(1, int(5))], vec![expr(var(5))]),
        ],
        vec![if_(var(9), vec![assign(1, int(5))], vec![expr(init)])],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn deny_s_rewritten_in_window() {
    let w = witness(
        vec![let_(5, var(1)), assign(5, int(0)), assign(3, var(5))],
        vec![assign(5, int(0)), assign(3, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn deny_init_reads_s() {
    let init = add(var(5), int(1));
    let w = witness(
        vec![let_(5, init.clone()), assign(3, var(5))],
        vec![assign(3, init)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn deny_double_read_in_use() {
    let w = witness(
        vec![let_(5, var(1)), assign(3, add(var(5), var(5)))],
        vec![assign(3, add(var(1), var(1)))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// §4 forged witnesses: the site stmt must equal the checker's own
/// substitution — unsubstituted, wrong-init, and tampered-between
/// variants all deny.
#[test]
fn deny_forged_after_shapes() {
    let unsubstituted = witness(
        vec![let_(5, var(1)), assign(3, var(5))],
        vec![assign(3, var(5))],
    );
    assert_eq!(verdict(&unsubstituted), WitnessVerdict::Deny(WD_P));

    let wrong_init = witness(
        vec![let_(5, var(1)), assign(3, var(5))],
        vec![assign(3, var(2))],
    );
    assert_eq!(verdict(&wrong_init), WitnessVerdict::Deny(WD_P));

    let tampered_between = witness(
        vec![let_(5, var(1)), assign(2, int(3)), assign(3, var(5))],
        vec![assign(2, int(4)), assign(3, var(1))],
    );
    assert_eq!(verdict(&tampered_between), WitnessVerdict::Deny(WD_P));
}

/// IndexAssign base is an implicit read of s but cannot be
/// substituted by an expression rewrite — deny.
#[test]
fn deny_indexassign_base_is_s() {
    let use_stmt = index_assign(5, var(1), int(0));
    let w = witness(vec![let_(5, var(1)), use_stmt.clone()], vec![use_stmt]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

fn run_src(src: &str, tag: &str) -> (String, golda::ast::SuperoptReport) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_suf_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_suf_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let report = art.program.report.clone();
    let out = crate::spawn::try_output_command(
        crate::spawn::executable_command(std::path::Path::new(&bp)),
        std::path::Path::new(&bp),
    ).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (stdout, report)
}

/// Site level: a clean single-use forward still fires end-to-end
/// (dce counter moves post-admission; result correct).
#[test]
fn site_clean_forward_still_fires() {
    let src = r#"
        fn probe(x: int) -> int {
            let t = x * 2 + 1
            println(t)
            return 0
        }
        fn main() -> int {
            return probe(4)
        }
    "#;
    let (out, report) = run_src(src, "clean");
    assert_eq!(out, "9\n");
    assert!(report.dce_eliminations >= 1, "expected a forwarded let, report: {report:?}");
    assert!(report.p7_admitted >= 1, "expected gate admissions, report: {report:?}");
}

/// Site level, the If-branch hazard shape: `s` must keep its
/// pre-branch value (dep + 1 with dep = 10); forwarding it into
/// the branch after `dep = 5` would read the NEW dep (11 total
/// instead of 16). End-to-end semantics pin: earlier SSA passes
/// may neutralize this source shape before the forwarding site
/// (versioned copy propagation is sound there); the gate-level
/// prefix deny itself is pinned checker-side by
/// deny_if_branch_prefix_write.
#[test]
fn site_if_branch_hazard_not_forwarded() {
    let src = r#"
        fn probe(dep0: int, c: bool) -> int {
            let mut dep = dep0
            let s = dep + 1
            if c {
                dep = 5
                return dep + s
            }
            return dep
        }
        fn main() -> int {
            println(probe(10, true))
            println(probe(10, false))
            return 0
        }
    "#;
    let (out, _report) = run_src(src, "hazard");
    assert_eq!(out, "16\n10\n");
}

/// Slice-2 checker alignment (audit finding 6): forwarding a
/// trapping init is a hard deny -- the C14 gate has no policy
/// parameter, so this denies under Legacy and Certified alike.
/// `1/d` forwarded past the effect call would run the effect
/// before the trap; forwarded adjacently it still denies (the
/// droppable obligation is unconditional, so paths that bypass
/// the use can never skip the trap either).
#[test]
fn deny_trapping_div_init() {
    let init = bin(BinOp::Div, int(1), var(2));
    let w = witness(
        vec![let_(5, init.clone()), expr(call("effect", vec![])), ret(var(5))],
        vec![expr(call("effect", vec![])), ret(init.clone())],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "Div moved across an effect");
    let w = witness(vec![let_(5, init.clone()), ret(var(5))], vec![ret(init)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "Div init never forwards");
}

/// A trapping branch makes the whole Select non-droppable even
/// though the other arm is clean (lazy Select: the trapping arm
/// is the evaluated one on some path, and forwarding would drop
/// or move that evaluation).
#[test]
fn deny_select_with_trapping_branch_init() {
    let init = SirExpr::Select {
        cond: Box::new(SirExpr::Bool(true)),
        then_val: Box::new(bin(BinOp::Div, int(1), var(2))),
        else_val: Box::new(int(7)),
    };
    let w = witness(vec![let_(5, init.clone()), ret(var(5))], vec![ret(init)]);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
}

/// Float division can error (NaN result rejected by the
/// reference evaluator's fp_result): forwarding it across an
/// early return would skip the error on the returned path.
/// droppable denies FloatBin wholesale, so this hard-denies.
#[test]
fn deny_float_div_init_across_early_return() {
    let init = SirExpr::FloatBin {
        op: BinOp::Div,
        lhs: Box::new(var(1)),
        rhs: Box::new(var(2)),
        fast_math: false,
    };
    let early = if_(SirExpr::Bool(true), vec![ret(SirExpr::FloatBits(1.0f64.to_bits()))], vec![]);
    let w = witness(
        vec![let_(5, init.clone()), early.clone(), ret(var(5))],
        vec![early, ret(init)],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// Total forms still forward: SafeDiv cannot trap (slice 1:
/// 0 on both division edges), so moving it across an effect is
/// unobservable and the droppable obligation passes it.
#[test]
fn accept_total_safediv_init() {
    let init = bin(BinOp::SafeDiv, var(1), var(2));
    let w = witness(
        vec![let_(5, init.clone()), expr(call("effect", vec![])), ret(var(5))],
        vec![expr(call("effect", vec![])), ret(init.clone())],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept, "SafeDiv across an effect");
    let w = witness(vec![let_(5, init.clone()), ret(var(5))], vec![ret(init)]);
    assert_eq!(verdict(&w), WitnessVerdict::Accept, "SafeDiv adjacent");
}
