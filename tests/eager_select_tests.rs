#![forbid(unsafe_code)]
//! Residuals package T1 (audit finding 2 residual): trapping
//! operands must not be evaluated eagerly. Two layers:
//!
//! 1. Behavioural (x86 native): a Select whose untaken arm traps
//!    (`10 / d` with d = 0) executes cleanly -- the untaken arm
//!    is not evaluated. Covered for the asymmetric shape (only
//!    the untaken arm divides) and the symmetric mul/div shape
//!    (both arms contain mul/div), raw and after the scalar
//!    LICM/DCE pipeline. (A taken-trapping-arm native pin is not
//!    possible here: emit-time range verification rejects a
//!    live Div whose divisor is not proved nonzero, E0901.)
//! 2. Predicate: `superopt::is_side_effect_free` now excludes
//!    trapping forms per the slice-2 `droppable` classification.

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport,
    TargetOs, Type,
};
use golda::span::Span;
use golda::stdlib::StdFn;
use std::os::unix::process::ExitStatusExt;

#[path = "support/spawn.rs"]
mod spawn;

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
fn rem(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Rem, a, b)
}
fn mul(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Mul, a, b)
}
fn add(a: SirExpr, b: SirExpr) -> SirExpr {
    bin(BinOp::Add, a, b)
}

fn main_prog(sel: SirExpr) -> CompiledProgram {
    let f = SirFunc {
        name: "main".to_string(),
        params: Vec::new(),
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![LocalSlot {
            name: "d".to_string(),
            ty: Type::int(),
            qword_count: 1,
        }],
        body: vec![
            SirStmt::Let { slot: 0, init: i(0) },
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::Exit,
                args: vec![sel],
            }),
        ],
        span: Span::default(),
    };
    CompiledProgram {
        funcs: vec![f],
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    }
}

fn run_native(p: &CompiledProgram, tag: &str) -> (Option<i32>, Option<i32>) {
    use std::os::unix::fs::PermissionsExt;
    let bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary(p, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("{tag}: emit failed: {e:?}"));
    let bp = std::env::temp_dir().join(format!("golda_t1_{tag}_{}", std::process::id()));
    std::fs::write(&bp, &bytes).unwrap();
    std::fs::set_permissions(&bp, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = crate::spawn::try_output_command(
        crate::spawn::executable_command(std::path::Path::new(&bp)),
        std::path::Path::new(&bp),
    )
    .unwrap();
    let _ = std::fs::remove_file(&bp);
    (out.status.code(), out.status.signal())
}

fn ssa_passed(p: &CompiledProgram) -> CompiledProgram {
    let mut q = p.clone();
    for f in &mut q.funcs {
        let mut rep = SuperoptReport::default();
        golda::ssa_opt::run_ssa_mem_licm_dce(f, &mut rep);
        golda::ssa_opt::finalize_scalar_codegen_prep(f, &mut rep);
    }
    q
}

#[test]
fn untaken_trapping_arm_not_executed_native() {
    // Symmetric mul/div shape: both arms contain mul/div; the
    // untaken else arm divides by d = 0.
    let sel_sym = SirExpr::Select {
        cond: Box::new(SirExpr::Bool(true)),
        then_val: Box::new(add(div(i(10), i(2)), mul(v(0), i(0)))),
        else_val: Box::new(add(div(i(10), v(0)), mul(i(1), i(1)))),
    };
    // Asymmetric shape: only the untaken arm divides.
    let sel_asym = SirExpr::Select {
        cond: Box::new(SirExpr::Bool(true)),
        then_val: Box::new(i(5)),
        else_val: Box::new(div(i(10), v(0))),
    };
    for (tag, sel) in [("sym", sel_sym), ("asym", sel_asym)] {
        let p = main_prog(sel);
        let (code, sig) = run_native(&p, tag);
        assert_eq!(code, Some(5), "{tag} raw: exit code");
        assert_eq!(sig, None, "{tag} raw: no trap signal");
        let (code, sig) = run_native(&ssa_passed(&p), &format!("{tag}opt"));
        assert_eq!(code, Some(5), "{tag} ssa-passed: exit code");
        assert_eq!(sig, None, "{tag} ssa-passed: no trap signal");
    }
}

#[test]
fn side_effect_free_predicate_excludes_trapping_forms() {
    use golda::superopt::is_side_effect_free as sef;
    // Trapping forms: excluded even with pure operands (was:
    // Binary recursed on operands for every op; Index recursed
    // on idx; FieldLoad unconditional true).
    assert!(!sef(&div(i(10), v(0))), "Div");
    assert!(!sef(&rem(i(10), v(0))), "Rem");
    assert!(!sef(&add(div(i(10), v(0)), i(1))), "nested Div");
    assert!(!sef(&SirExpr::Index {
        base_slot: 0,
        idx: Box::new(i(0)),
        elem_size: 8,
    }), "Index");
    assert!(!sef(&SirExpr::FieldLoad {
        base_slot: 0,
        offset_slots: 0,
    }), "FieldLoad");
    assert!(!sef(&SirExpr::Select {
        cond: Box::new(SirExpr::Bool(true)),
        then_val: Box::new(i(1)),
        else_val: Box::new(div(i(10), v(0))),
    }), "Select with trapping arm");
    // Interval-proven Div/Rem have droppable provenance: divisor
    // range excludes 0 and the MIN/-1 pair is impossible.
    let proven = SirExpr::Binary {
        op: BinOp::Div,
        lhs: Box::new(i(10)),
        rhs: Box::new(v(0)),
        lhs_iv: iv(),
        rhs_iv: Interval { lo: 1, hi: 100, non_zero: true },
    };
    assert!(sef(&proven), "Div with proven-nonzero divisor");
    let overflow_pair = SirExpr::Binary {
        op: BinOp::Div,
        lhs: Box::new(v(0)),
        rhs: Box::new(v(1)),
        lhs_iv: Interval { lo: i64::MIN as i128, hi: 0, non_zero: false },
        rhs_iv: Interval { lo: -1, hi: 100, non_zero: false },
    };
    assert!(!sef(&overflow_pair), "Div with possible MIN/-1 pair");
    // Total forms stay eligible (slice-2 droppable alignment):
    // SafeDiv is total; plain arithmetic on pure operands is fine.
    assert!(sef(&bin(BinOp::SafeDiv, i(10), v(0))), "SafeDiv total");
    assert!(sef(&add(mul(v(0), i(2)), i(1))), "plain arithmetic");
    assert!(sef(&i(42)), "literal");
    assert!(sef(&v(0)), "var");
    // StdCall DivOr: unchanged catch-all exclusion (conservative;
    // droppable in trust accepts arity-3 DivOr, the site
    // predicate stays narrower -- see PR body).
    assert!(!sef(&SirExpr::StdCall {
        func: StdFn::DivOr,
        args: vec![i(10), i(2), i(0)],
    }), "DivOr stdcall excluded");
}
