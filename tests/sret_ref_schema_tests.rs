#![forbid(unsafe_code)]
//! P1 phase 5: Sret/Ref group schemas enforced by the SIR verifier.
//!
//! Members: `SretBorrow`, `SretStore { field }`, `SharedBorrow`, `SharedRead { kind }`
//! (kinds Int/Bool/Float). Each member gets: arity rejection, operand-kind rejection,
//! a target decision (x86-64 native; AArch64/RISC-V lowered for the Sret pair, explicit
//! E0902 for the Ref pair), and x86-64 execution at -O0..-O3 for source-level programs.

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::{RefKind, StdFn};

/// One instance per schema row (parameterized members listed for every variant).
fn instances() -> Vec<(&'static str, StdFn)> {
    vec![
        ("SretBorrow", StdFn::SretBorrow),
        ("SretStore", StdFn::SretStore { field: 0 }),
        ("SharedBorrow", StdFn::SharedBorrow),
        ("SharedRead.Int", StdFn::SharedRead { kind: RefKind::Int }),
        ("SharedRead.Bool", StdFn::SharedRead { kind: RefKind::Bool }),
        ("SharedRead.Float", StdFn::SharedRead { kind: RefKind::Float }),
    ]
}

fn base() -> CompiledProgram {
    golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0).expect("base program compiles")
}

/// `main` with the given statements in front of `return 0`.
fn with_body(prefix: Vec<SirStmt>, locals: Vec<LocalSlot>) -> CompiledProgram {
    let mut p = base();
    let mut body = prefix;
    body.push(SirStmt::Return(Some(SirExpr::Int(0))));
    p.funcs[0].locals = locals;
    p.funcs[0].body = body;
    p
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// Literal argument of a kind that the verifier must reject for `Sret`/`Ref` positions.
fn literal_for(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Bool => SirExpr::Bool(true),
        _ => SirExpr::Int(1),
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for (name, func) in instances() {
        let schema = func.group_schema().expect("group member");
        for n in [0usize, schema.operands.len() + 1] {
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let p = with_body(vec![SirStmt::Expr(SirExpr::StdCall { func, args })], vec![]);
            let e = verify(&p).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}");
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn sret_store_rejects_non_sret_target() {
    // Operand 0 of SretStore is the nominal output capability (ArgKind::Sret). An integer
    // or a bool must not be accepted as its target.
    let func = StdFn::SretStore { field: 0 };
    for bad in [SirExpr::Int(1), SirExpr::Bool(true)] {
        let p = with_body(vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![bad, SirExpr::Int(2)] })], vec![]);
        let e = verify(&p).expect_err("SretStore target must be an Sret capability");
        assert_eq!(e.code, "E0901", "{}", e.title);
    }
}

#[test]
fn shared_read_rejects_non_reference_operand() {
    // `SharedRead` takes a `Ref` (ArgKind::Ref): an integer or bool literal must be rejected.
    for kind in [RefKind::Int, RefKind::Bool, RefKind::Float] {
        let func = StdFn::SharedRead { kind };
        for bad in [SirExpr::Int(1), SirExpr::Bool(true)] {
            let p = with_body(vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![bad] })], vec![]);
            let e = verify(&p).expect_err(&format!("SharedRead {kind:?} must reject a non-Ref operand"));
            assert_eq!(e.code, "E0901", "{kind:?}: {}", e.title);
        }
    }
}

#[test]
fn shared_borrow_then_read_verifies_for_each_kind() {
    // Well-typed SIR: borrow a scalar local, read it back through the matching kind.
    let cases = [
        (RefKind::Int, Type::Int(Interval::full_i64()), SirExpr::Int(7)),
        (RefKind::Bool, Type::Bool, SirExpr::Bool(true)),
        (RefKind::Float, Type::float(), SirExpr::FloatBits(2.5f64.to_bits())),
    ];
    for (kind, ty, init) in cases {
        let locals = vec![
            LocalSlot { name: "x".into(), ty: ty.clone(), qword_count: 1 },
            // A `Ref` is physical (ptr, 1): two qwords (see Type::Ref in ast.rs).
            LocalSlot { name: "r".into(), ty: Type::Ref(Box::new(ty.clone())), qword_count: 2 },
        ];
        let prefix = vec![
            SirStmt::Let { slot: 0, init },
            SirStmt::Let { slot: 1, init: SirExpr::StdCall { func: StdFn::SharedBorrow, args: vec![SirExpr::Var(0)] } },
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::SharedRead { kind }, args: vec![SirExpr::Var(1)] }),
        ];
        verify(&with_body(prefix, locals)).unwrap_or_else(|e| panic!("{kind:?}: well-typed borrow/read rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn ref_pair_is_explicit_e0902_on_cross_targets() {
    // No AArch64/RISC-V lowering exists for SharedBorrow/SharedRead: the member gate must
    // say so by name (not a silent skip, not a generic page-ABI message).
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for (name, func) in instances() {
            let schema = func.group_schema().expect("group member");
            if schema.cross_target {
                continue;
            }
            let mut p = base();
            p.funcs[0].locals.clear();
            let args: Vec<SirExpr> = schema.operands.iter().map(|&k| literal_for(k)).collect();
            p.funcs[0].body.insert(0, SirStmt::Expr(SirExpr::StdCall { func, args }));
            let e = verify_target(&p, target).expect_err(&format!("{name} on {target:?} must be E0902"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}");
            assert!(e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
        }
    }
}

#[test]
fn sret_pair_passes_the_member_gate_on_cross_targets() {
    // SretBorrow/SretStore have AArch64/RISC-V arms. Whole-function slice/struct programs
    // can still hit the function-level page-ABI gate; that is not this gate's decision.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for func in [StdFn::SretBorrow, StdFn::SretStore { field: 0 }] {
            let mut p = base();
            p.funcs[0].locals.clear();
            let args: Vec<SirExpr> = func.group_schema().expect("member").operands.iter().map(|&k| literal_for(k)).collect();
            p.funcs[0].body.insert(0, SirStmt::Expr(SirExpr::StdCall { func, args }));
            if let Err(e) = verify_target(&p, target) {
                assert!(!e.title.contains("is not implemented"), "{func:?} on {target:?}: {}", e.title);
            }
        }
    }
}

/// Source-level positive cases, executed on x86-64 at every tier. Each returns an exit code.
const EXEC: &[(&str, &str, i32)] = &[
    ("SretBorrow+SretStore", "struct P { a: int, b: int }\nfn main() -> int {\n    let mut p = new P { a: 3, b: 4 }\n    p.a = 9\n    return p.a + p.b\n}\n", 13),
    ("SharedBorrow+SharedRead.Int", "fn main() -> int {\n    let x: int = 5\n    let r: &int = &x\n    return *r\n}\n", 5),
    ("SharedRead.Bool", "fn main() -> int {\n    let b: bool = true\n    let r: &bool = &b\n    if *r { return 1 }\n    return 0\n}\n", 1),
    ("SharedRead.Float", "fn main() -> int {\n    let f: float = 2.5\n    let r: &float = &f\n    if *r > 2.0 { return 1 }\n    return 0\n}\n", 1),
];

#[test]
fn group_members_execute_on_x86_64() {
    let dir = std::env::temp_dir().join(format!("golda_p5_exec_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for &(name, src, want) in EXEC {
        for tier in [OptTier::O0, OptTier::O2, OptTier::O3] {
            let bin = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|e| panic!("{name} at {tier:?} failed to compile: {e:?}"));
            let path = dir.join(format!("{}_{tier:?}.bin", name.replace('+', "_").replace('.', "_")));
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
