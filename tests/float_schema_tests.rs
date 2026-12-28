#![forbid(unsafe_code)]
//! P1 Float slice: the float group schemas (`group_schema`). Members: unary float ops
//! (Fabs, Ffloor, Fceil, Ftrunc, Fround, Fsqrt, RsqrtFast), binary (Fmin, Fmax, Copysign),
//! ternary (Fma), conversions (FloatToBits, FloatToInt: Float->Int; BitsToFloat, IntToFloat:
//! Int->Float). The verifier's behaviour does not change: operands and result equal
//! `signature()`, the cross-target flag is false (no member is in `page_sir_supported`), and
//! x86-native comes from the existing table.
//!
//! Negatives pin the operand-kind / arity diagnostic (`argument N: expected ..`), not a
//! lifetime or initialization pass.

use golda::ast::{CompiledProgram, OptTier, SirExpr, SirStmt, TargetOs};
use golda::cpu::CpuFeatures;
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

/// (name, member) for every float-group member.
const MEMBERS: &[(&str, StdFn)] = &[
    ("Fabs", StdFn::Fabs),
    ("Ffloor", StdFn::Ffloor),
    ("Fceil", StdFn::Fceil),
    ("Ftrunc", StdFn::Ftrunc),
    ("Fround", StdFn::Fround),
    ("Fsqrt", StdFn::Fsqrt),
    ("RsqrtFast", StdFn::RsqrtFast),
    ("Fmin", StdFn::Fmin),
    ("Fmax", StdFn::Fmax),
    ("Copysign", StdFn::Copysign),
    ("Fma", StdFn::Fma),
    ("FloatToBits", StdFn::FloatToBits),
    ("FloatToInt", StdFn::FloatToInt),
    ("BitsToFloat", StdFn::BitsToFloat),
    ("IntToFloat", StdFn::IntToFloat),
];

/// A `main` whose body is one call `func(args)` followed by `return 0`.
fn call(func: StdFn, args: Vec<SirExpr>) -> CompiledProgram {
    let mut p = golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles");
    p.funcs[0].body = vec![SirStmt::Expr(SirExpr::StdCall { func, args }), SirStmt::Return(Some(SirExpr::Int(0)))];
    p
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// A well-typed literal of the kind the verifier expects at this position.
fn right(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Float => SirExpr::FloatBits(2.5f64.to_bits()),
        _ => SirExpr::Int(1),
    }
}

/// A literal of the wrong kind for this position.
fn wrong(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Float => SirExpr::Int(1),
        _ => SirExpr::FloatBits(2.5f64.to_bits()),
    }
}

#[test]
fn well_typed_calls_verify_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let args: Vec<SirExpr> = schema.operands.iter().map(|&k| right(k)).collect();
        verify(&call(func, args)).unwrap_or_else(|e| panic!("{name}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        for n in [0usize, schema.operands.len() + 1] {
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let e = verify(&call(func, args)).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}");
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn wrong_operand_kind_is_rejected_at_every_position() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        for pos in 0..schema.operands.len() {
            let args: Vec<SirExpr> = schema
                .operands
                .iter()
                .enumerate()
                .map(|(i, &k)| if i == pos { wrong(k) } else { right(k) })
                .collect();
            let e = verify(&call(func, args)).expect_err(&format!("{name}: wrong kind at operand {}", pos + 1));
            assert_eq!(e.code, "E0901", "{name}/{}: {}", pos + 1, e.title);
            assert!(e.title.contains("argument") && e.title.contains("expected"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("resource lifetime"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("definite initialization"), "{name}/{}: {}", pos + 1, e.title);
        }
    }
}

#[test]
fn cross_target_members_are_rejected_by_name() {
    // No member is in `page_sir_supported`. The member gate reports each one by name; the
    // literal arguments need no fat-typed or page-typed locals, so no earlier gate fires.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for &(name, func) in MEMBERS {
            let schema = func.group_schema().expect("group member");
            let args: Vec<SirExpr> = schema.operands.iter().map(|&k| right(k)).collect();
            let e = verify_target(&call(func, args), target).expect_err(&format!("{name} on {target:?} must be E0902"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
        }
    }
}

#[test]
fn x86_accepts_every_member_except_fma() {
    // `Fma` is not in `x86_runtime_supported` (pre-existing); its StdCall form is rejected on
    // x86-64 with E0902. Every other member verifies on x86-64.
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let args: Vec<SirExpr> = schema.operands.iter().map(|&k| right(k)).collect();
        let r = verify_target(&call(func, args), TargetOs::LinuxX86_64);
        if func == StdFn::Fma {
            assert_eq!(r.expect_err("Fma StdCall is not x86-runtime-supported").code, "E0902");
        } else {
            r.unwrap_or_else(|e| panic!("{name} on x86-64: {} ({})", e.title, e.code));
        }
    }
}

// Source programs, x86-64 exit codes at every tier. Each member except `Fma` appears once.
const EXEC: &[(&str, &str, i32)] = &[
    ("Fabs", "fn main() -> int { return float_to_int(fabs(-3.0)) }", 3),
    ("Ffloor", "fn main() -> int { return float_to_int(ffloor(2.7)) }", 2),
    ("Fceil", "fn main() -> int { return float_to_int(fceil(2.1)) }", 3),
    ("Ftrunc", "fn main() -> int { return float_to_int(ftrunc(-2.7)) + 10 }", 8),
    ("Fround", "fn main() -> int { return float_to_int(fround(2.7)) }", 3),
    ("Fsqrt", "fn main() -> int { return float_to_int(fsqrt(81.0)) }", 9),
    ("RsqrtFast", "fn main() -> int { let r = rsqrt_fast(16.0)\n if r > 0.2 { if r < 0.3 { return 1 } }\n return 0 }", 1),
    ("Fmin", "fn main() -> int { return float_to_int(fmin(4.5, 2.5)) }", 2),
    ("Fmax", "fn main() -> int { return float_to_int(fmax(4.5, 2.5)) }", 4),
    ("Copysign", "fn main() -> int { return float_to_int(copysign(3.0, -1.0)) + 10 }", 7),
    ("FloatToBits", "fn main() -> int { if float_to_bits(1.0) == 4607182418800017408 { return 1 }\n return 0 }", 1),
    ("FloatToInt", "fn main() -> int { return float_to_int(2.0) }", 2),
    ("BitsToFloat", "fn main() -> int { return float_to_int(bits_to_float(4607182418800017408)) + 5 }", 6),
    ("IntToFloat", "fn main() -> int { return float_to_int(int_to_float(12) + 0.5) }", 12),
];

#[test]
fn float_programs_execute_on_x86_64() {
    let dir = std::env::temp_dir().join(format!("golda_float_exec_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for &(name, src, want) in EXEC {
        for tier in [OptTier::O0, OptTier::O2, OptTier::O3] {
            let bin = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|e| panic!("{name} at {tier:?} failed to compile: {e:?}"));
            let path = dir.join(format!("{name}_{tier:?}.bin"));
            std::fs::write(&path, &bin.bytes).unwrap();
            make_executable(&path);
            let code = run_with_retry(&path);
            assert_eq!(code, want, "{name} at {tier:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// ETXTBSY: a concurrent test thread can fork while this binary is still open for
/// writing. Retry briefly; a failure to spawn is not a codegen result.
fn run_with_retry(path: &std::path::Path) -> i32 {
    for attempt in 0..50 {
        match std::process::Command::new(path).status() {
            Ok(s) => return s.code().expect("terminated by signal"),
            Err(e) if e.raw_os_error() == Some(26) && attempt < 49 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("spawn {path:?}: {e}"),
        }
    }
    unreachable!()
}
