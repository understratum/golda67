#![forbid(unsafe_code)]
//! S15 / design §C7: `inline_expansion` stmt-witness gating for
//! pure-call inlining. Obligations are structural: callee form
//! re-derived from the snapshot, argument
//! materialization evaluated exactly once (seg Let visible in the
//! window), position analysis (strict = root operand only;
//! nested call arguments are non-strict and require droppable
//! prelude lets), freshness (callee lets never target param-alias
//! slots or the statement target), substitution equality against
//! an independent complete remap/subst.

use golda::ast::{
    BinOp, Interval, LocalSlot, OptTier, SirExpr, SirFunc, SirStmt, TargetOs, Type,
};
use golda::span::Span;
use golda::trust::{check_stmt_witness, Policy, StmtWitness, WitnessDeny, WitnessVerdict};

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
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: iv_full(),
        rhs_iv: iv_full(),
    }
}
fn add(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Add, l, r)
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

fn snap(name: &str, body: Vec<SirStmt>, nlocals: usize, pure: bool) -> SirFunc {
    let locals = (0..nlocals)
        .map(|i| LocalSlot {
            name: format!("l{i}"),
            ty: Type::Int(iv_full()),
            qword_count: 1,
        })
        .collect();
    SirFunc {
        name: name.to_string(),
        params: vec![("v".to_string(), Type::Int(iv_full()), 0)],
        ret_ty: Type::Int(iv_full()),
        is_pure: pure,
        is_async: false,
        locals,
        body,
        span: Span::default(),
    }
}

/// `fn f(v) { return v + 1 }` — the minimal kernel.
fn inc_snap() -> SirFunc {
    snap("f", vec![SirStmt::Return(Some(add(var(0), int(1))))], 1, true)
}

fn witness(before: SirStmt, seg: Vec<SirStmt>, after: SirStmt, callee: SirFunc) -> StmtWitness {
    let mut after_all = seg;
    after_all.push(after);
    StmtWitness {
        rule: "inline_expansion".to_string(),
        before: vec![before],
        after: after_all,
        callee: Some(Box::new(callee)),
    }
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

const WD_T: WitnessDeny = WitnessDeny::DroppedTrap;
const WD_E: WitnessDeny = WitnessDeny::DroppedEffect;
const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;

/// Trap arg (division) under a Select arm: hoisting its materialization
/// out of the lazy arm would trap spuriously => DroppedTrap deny.
#[test]
fn trap_arg_in_select_arm_denied() {
    let div = bin(BinOp::Div, int(10), var(9));
    let before = assign(
        0,
        SirExpr::Select {
            cond: Box::new(var(1)),
            then_val: Box::new(call("f", vec![div.clone()])),
            else_val: Box::new(int(0)),
        },
    );
    let after = assign(
        0,
        SirExpr::Select {
            cond: Box::new(var(1)),
            then_val: Box::new(add(var(5), int(1))),
            else_val: Box::new(int(0)),
        },
    );
    let w = witness(before, vec![let_(5, div)], after, inc_snap());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_T));
}

/// Effectful arg (nested Call) under `&&` RHS: non-strict => deny.
#[test]
fn effectful_arg_in_and_rhs_denied() {
    let g = call("g", vec![int(7)]);
    let before = assign(0, bin(BinOp::And, var(1), call("f", vec![g.clone()])));
    let after = assign(0, bin(BinOp::And, var(1), add(var(5), int(1))));
    let w = witness(before, vec![let_(5, g)], after, inc_snap());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// The same trapping arg at a strict position (root Call, and
/// direct root-operand) admits: the statement evaluates it exactly
/// once unconditionally either way.
#[test]
fn same_args_at_strict_position_admitted() {
    let div = bin(BinOp::Div, int(10), var(9));
    let w1 = witness(
        assign(0, call("f", vec![div.clone()])),
        vec![let_(5, div.clone())],
        assign(0, add(var(5), int(1))),
        inc_snap(),
    );
    assert_eq!(verdict(&w1), WitnessVerdict::Accept);
    let w2 = witness(
        assign(0, add(int(1), call("f", vec![div.clone()]))),
        vec![let_(5, div)],
        assign(0, add(int(1), add(var(5), int(1)))),
        inc_snap(),
    );
    assert_eq!(verdict(&w2), WitnessVerdict::Accept);
}

/// Forged prefix: the materialization Let is missing (arg would be
/// evaluated zero times / left dangling) => deny.
#[test]
fn forged_prefix_missing_let_denied() {
    let arg = bin(BinOp::Mul, var(9), int(2));
    let before = assign(0, call("f", vec![arg]));
    let after = assign(0, add(var(7), int(1)));
    let w = witness(before, Vec::new(), after, inc_snap());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Forged prefix: the arg is evaluated twice (duplicated Let) =>
/// segmentation fails, deny.
#[test]
fn forged_prefix_double_evaluation_denied() {
    let arg = bin(BinOp::Mul, var(9), int(2));
    let before = assign(0, call("f", vec![arg.clone()]));
    let after = assign(0, add(var(5), int(1)));
    let w = witness(before, vec![let_(5, arg.clone()), let_(6, arg)], after, inc_snap());
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Callee form forgeries: >8 stmts, impure flag, non-Let stmt kind.
#[test]
fn callee_form_forgeries_denied() {
    // (a) 9-stmt body (8 lets + return): exceeds every registry bound.
    let mut body: Vec<SirStmt> = (1..=8).map(|s| let_(s, int(1))).collect();
    body.push(SirStmt::Return(Some(var(8))));
    let big = snap("f", body, 9, true);
    let seg: Vec<SirStmt> = (10..18).map(|s| let_(s, int(1))).collect();
    let w = witness(
        assign(0, call("f", vec![var(3)])),
        seg,
        assign(0, var(17)),
        big,
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // (b) snapshot flags every site rejects: impure (superopt
    // kernel condition) AND async (whole_prog registry condition),
    // otherwise valid strict expansion.
    let mut imp = inc_snap();
    imp.is_pure = false;
    imp.is_async = true;
    let div = bin(BinOp::Div, int(10), var(9));
    let w = witness(
        assign(0, call("f", vec![div.clone()])),
        vec![let_(5, div)],
        assign(0, add(var(5), int(1))),
        imp,
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));

    // (c) body with a non-Let stmt kind.
    let bad = snap(
        "f",
        vec![assign(1, int(1)), SirStmt::Return(Some(var(1)))],
        2,
        true,
    );
    let w = witness(
        assign(0, call("f", vec![var(3)])),
        vec![let_(5, var(3))],
        assign(0, var(5)),
        bad,
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Var-arg alias path: a callee let targeting the aliased caller
/// (param) slot would clobber the caller's variable => deny.
#[test]
fn var_alias_param_slot_clobber_denied() {
    let callee = snap(
        "f",
        vec![let_(1, var(0)), SirStmt::Return(Some(add(var(1), int(1))))],
        2,
        true,
    );
    let seg = vec![let_(3, var(3))]; // body-let target == alias slot 3
    let w = witness(
        assign(0, call("f", vec![var(3)])),
        seg,
        assign(0, add(var(3), int(1))),
        callee,
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// block-registry shape at checker level: valid sequential
/// substitution accepts; a forged body-let initializer denies.
#[test]
fn wp_block_shape_accept_and_forge() {
    let callee = snap(
        "blk",
        vec![
            let_(1, add(var(0), int(1))),
            let_(2, add(var(1), int(1))),
            SirStmt::Return(Some(var(2))),
        ],
        3,
        true,
    );
    let arg = bin(BinOp::Mul, var(9), int(2));
    let good = witness(
        assign(0, call("blk", vec![arg.clone()])),
        vec![
            let_(5, arg.clone()),
            let_(6, add(var(5), int(1))),
            let_(7, add(var(6), int(1))),
        ],
        assign(0, var(7)),
        callee.clone(),
    );
    assert_eq!(verdict(&good), WitnessVerdict::Accept);

    let forged = witness(
        assign(0, call("blk", vec![arg.clone()])),
        vec![
            let_(5, arg),
            let_(6, add(var(5), int(1))),
            let_(7, add(var(5), int(1))), // should read var(6)
        ],
        assign(0, var(7)),
        callee,
    );
    assert_eq!(verdict(&forged), WitnessVerdict::Deny(WD_P));
}

/// Subst-incompleteness pin (coordinator-confirmed safe direction):
/// the site remap clones FloatBin verbatim (callee Var left behind);
/// the checker's complete remap produces the caller slot, so the
/// site-shaped witness denies while the correctly substituted
/// witness accepts.
#[test]
fn subst_incompleteness_denies_site_shape() {
    let fb = |v: usize| SirExpr::FloatBin {
        op: BinOp::Add,
        lhs: Box::new(var(v)),
        rhs: Box::new(SirExpr::FloatBits(0x3FF0_0000_0000_0000)),
        fast_math: false,
    };
    let callee = snap("f", vec![SirStmt::Return(Some(fb(0)))], 1, true);
    let accept = witness(
        assign(0, call("f", vec![var(3)])),
        Vec::new(),
        assign(0, fb(3)),
        callee.clone(),
    );
    assert_eq!(verdict(&accept), WitnessVerdict::Accept);
    let site_shape = witness(
        assign(0, call("f", vec![var(3)])),
        Vec::new(),
        assign(0, fb(0)), // callee slot 0 leaked into caller (site clone)
        callee,
    );
    assert_eq!(verdict(&site_shape), WitnessVerdict::Deny(WD_P));
}

fn run_src(src: &str, tag: &str) -> (String, usize, usize) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_inl_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_inl_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let inl = art.program.report.whole_prog_inlined;
    let rej_de = art.program.report.p7_rejected_dropped_effect;
    let out = crate::spawn::try_output_command(
        crate::spawn::executable_command(std::path::Path::new(&bp)),
        std::path::Path::new(&bp),
    ).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (stdout, inl, rej_de)
}

/// Acceptance reproducer (site level, whole_prog expr registry):
/// baseline after #229 is source L→R order: 7,41,49. Deny order is
/// no longer visible because hoisting would produce the same output;
/// the inl counter (under Certified) proves the nested inc expansion was denied.
#[test]
fn site_reproducer_arg0_denied() {
    let src = r#"
        fn noisy(x: int) -> int {
            println(x)
            return x
        }
        fn inc(v: int) -> int {
            return v + 1
        }
        fn add2(a: int, b: int) -> int {
            return a + b
        }
        fn main() -> int {
            let r = add2(inc(noisy(7)), noisy(41))
            println(r)
            return 0
        }
    "#;
    // Slice 3: the checker still denies (recorded), but the
    // common gate admits-with-record under the default Legacy
    // policy; Certified rejects fail-closed (inl=0). Output is
    // identical either way.
    let (out, inl, rej_de) = run_src(src, "arg0");
    assert_eq!(rej_de, 1, "checker deny must be recorded");
    assert!(inl >= 1, "Legacy admits-with-record, inl={inl}");
    assert_eq!(out, "7\n41\n49\n");
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    assert_eq!(cert.report.whole_prog_inlined, 0);
    assert_eq!(cert.report.p7_rejected_dropped_effect, 1);
}

/// Site level, block registry: blk's expansion nested in another
/// call's first argument must also be denied. Baseline after #229 is
/// source L→R order: 7,41,50; deny order is not visible because
/// hoisting would produce the same output.
#[test]
fn site_block_registry_nested_denied() {
    let src = r#"
        fn noisy(x: int) -> int {
            println(x)
            return x
        }
        fn blk(v: int) -> int {
            let a = v + 1
            let b = a + 1
            return b
        }
        fn add2(a: int, b: int) -> int {
            return a + b
        }
        fn main() -> int {
            let r = add2(blk(noisy(7)), noisy(41))
            println(r)
            return 0
        }
    "#;
    let (out, inl, rej_de) = run_src(src, "blk");
    assert_eq!(rej_de, 1, "checker deny must be recorded");
    assert!(inl >= 1, "Legacy admits-with-record, inl={inl}");
    assert_eq!(out, "7\n41\n50\n");
    let cert = golda::compile_to_sir_with_tier_policy(src, OptTier::O2, Policy::Certified).unwrap();
    assert_eq!(cert.report.whole_prog_inlined, 0);
    assert_eq!(cert.report.p7_rejected_dropped_effect, 1);
}

/// Strict-position inlining still fires end-to-end (root call):
/// the effectful arg materializes in the prelude, result identical,
/// and the inliner counter moves.
#[test]
fn site_strict_root_still_inlines() {
    let src = r#"
        fn noisy(x: int) -> int {
            println(x)
            return x
        }
        fn inc(v: int) -> int {
            return v + 1
        }
        fn main() -> int {
            let r = inc(noisy(7))
            println(r)
            return 0
        }
    "#;
    let (out, inl, _rej_de) = run_src(src, "strict");
    assert_eq!(out, "7\n8\n");
    assert!(inl >= 1, "strict expansion must be admitted and counted, inl={inl}");
}
