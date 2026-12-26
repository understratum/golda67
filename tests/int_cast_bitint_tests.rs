#![forbid(unsafe_code)]
//! R3 (variant 1 follow-up): `@int_cast(int, x)` on 64-bit `BitInt` values must
//! survive the optimizer at O2/O3 and execute with the bit pattern the mask gives.
//!
//! The e-graph identity `x & -1 -> x` is only valid for `int`. For a `BitInt`
//! read it is kept, because the `AND -1` is the normalization the int64-only
//! scalar gate accepts (see `sir_verify::is_bitint_normalizer`).

use golda::ast::{BinOp, Interval, LocalSlot, OptTier, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::span::Span;

fn and_minus_one_over(slot: usize) -> SirExpr {
    SirExpr::Binary {
        op: BinOp::BitAnd,
        lhs: Box::new(SirExpr::Var(slot)),
        rhs: Box::new(SirExpr::Int(-1)),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::exact(-1),
    }
}

fn function_with_local(ty: Type) -> SirFunc {
    // slot 0: the operand (a parameter-like local); slot 1: the normalized result.
    SirFunc {
        name: "int_cast_unit".into(),
        params: vec![],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![
            LocalSlot { name: "x".into(), ty, qword_count: 1 },
            LocalSlot { name: "y".into(), ty: Type::int(), qword_count: 1 },
        ],
        body: vec![
            SirStmt::Let { slot: 1, init: and_minus_one_over(0) },
            SirStmt::Return(Some(SirExpr::Var(1))),
        ],
        span: Span::new(0, 0),
    }
}

fn saturate(mut f: SirFunc) -> SirFunc {
    let cpu = CpuFeatures::baseline();
    let mut report = SuperoptReport::default();
    golda::egraph::saturate_function_egraph(&mut f, &cpu, &mut report);
    f
}

fn let_init(f: &SirFunc) -> &SirExpr {
    match &f.body[0] {
        SirStmt::Let { init, .. } => init,
        other => panic!("expected Let, got {other:?}"),
    }
}

#[test]
fn egraph_keeps_and_minus_one_over_bitint_read() {
    for signed in [false, true] {
        let f = saturate(function_with_local(Type::BitInt { signed, bits: 64 }));
        let init = let_init(&f);
        assert!(
            matches!(init, SirExpr::Binary { op: BinOp::BitAnd, rhs, .. } if matches!(**rhs, SirExpr::Int(-1))),
            "BitInt{{signed={signed}, bits=64}}: `x & -1` must survive, got {init:?}"
        );
    }
}

fn shl_zero_over(slot: usize) -> SirExpr {
    SirExpr::Binary {
        op: BinOp::Shl,
        lhs: Box::new(SirExpr::Var(slot)),
        rhs: Box::new(SirExpr::Int(0)),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::exact(0),
    }
}

#[test]
fn egraph_keeps_shift_zero_over_bitint_read() {
    // The 64-bit `@int_cast(int, x)` normalization is `(x << 0) >> 0` (both signs).
    for signed in [false, true] {
        let mut f = function_with_local(Type::BitInt { signed, bits: 64 });
        f.body = vec![
            SirStmt::Let { slot: 1, init: shl_zero_over(0) },
            SirStmt::Return(Some(SirExpr::Var(1))),
        ];
        let f = saturate(f);
        let init = let_init(&f);
        assert!(
            matches!(init, SirExpr::Binary { op: BinOp::Shl, rhs, .. } if matches!(**rhs, SirExpr::Int(0))),
            "BitInt{{signed={signed}, bits=64}}: `x << 0` must survive, got {init:?}"
        );
    }
}

#[test]
fn egraph_still_drops_shift_zero_over_int() {
    let mut f = function_with_local(Type::int());
    f.body = vec![
        SirStmt::Let { slot: 1, init: shl_zero_over(0) },
        SirStmt::Return(Some(SirExpr::Var(1))),
    ];
    let f = saturate(f);
    assert!(
        !matches!(let_init(&f), SirExpr::Binary { op: BinOp::Shl, .. }),
        "int: `x << 0` should fold, got {:?}",
        let_init(&f)
    );
}

#[test]
fn egraph_still_drops_and_minus_one_over_int() {
    // The identity stays enabled for `int`, so the guard is not a blanket disable.
    let f = saturate(function_with_local(Type::int()));
    let init = let_init(&f);
    assert!(
        !matches!(init, SirExpr::Binary { op: BinOp::BitAnd, .. }),
        "int: `x & -1` should fold to `x`, got {init:?}"
    );
}

// ---------------------------------------------------------------------------
// Runtime: compile at each tier, execute, compare stdout.

fn host_target() -> TargetOs {
    if cfg!(windows) { TargetOs::WindowsX86_64 } else { TargetOs::LinuxX86_64 }
}

fn host_bin_ext() -> &'static str {
    if cfg!(windows) { "exe" } else { "bin" }
}

fn compile_and_run_at(src: &str, tag: &str, tier: OptTier) -> String {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("golda_int_cast_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("golda_int_cast_{tag}_{pid}.{}", host_bin_ext()));
    std::fs::write(&src_path, src).expect("write temp source");
    golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        host_target(),
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|e| panic!("`{tag}` at {tier:?} failed to compile:\n{e}"));
    // ETXTBSY: a concurrent test thread can fork while this binary is still
    // open for writing. Retry briefly; the failure is not a codegen result.
    let out = {
        let mut attempt = 0;
        loop {
            match std::process::Command::new(&bin_path).output() {
                Ok(o) => break o,
                Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => panic!("`{tag}` at {tier:?} failed to run: {e}"),
            }
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    assert!(out.status.success(), "`{tag}` at {tier:?} exited {:?}", out.status.code());
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const U64_PROGRAM: &str = "\
fn g(a: u64) -> int { return @wrap_add(@int_cast(int, a), 1) }
fn main() {
    let a: u64 = @bit_cast(u64, -1)
    println(@int_cast(int, a))
    println(g(a))
    println(g(@bit_cast(u64, 41)))
}
";

const I64_PROGRAM: &str = "\
fn h(b: i64) -> int { return @wrap_mul(@int_cast(int, b), 3) }
fn main() {
    let b: i64 = -7
    println(h(b))
    println(@wrap_add(@int_cast(int, 1), 1))
}
";

#[test]
fn u64_int_cast_executes_with_mask_bit_pattern_at_o0_to_o3() {
    // u64::MAX (> i64::MAX) reinterprets to int -1; wrapping +1 gives 0.
    let expected = "-1\n0\n42\n";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let out = compile_and_run_at(U64_PROGRAM, "u64", tier);
        assert_eq!(out.replace("\r\n", "\n"), expected, "u64 at {tier:?}");
    }
}

#[test]
fn i64_int_cast_executes_at_o0_to_o3() {
    // -7 * 3 = -21 in int; literal path 1 + 1 = 2.
    let expected = "-21\n2\n";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let out = compile_and_run_at(I64_PROGRAM, "i64", tier);
        assert_eq!(out.replace("\r\n", "\n"), expected, "i64 at {tier:?}");
    }
}
