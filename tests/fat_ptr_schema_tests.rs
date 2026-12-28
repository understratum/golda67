#![forbid(unsafe_code)]
//! P1 Fat slice: `FatPtrRawPtr`, `FatPtrRawLen` (FatPtr -> Int) and `FatPtrMake`
//! (Int, Int -> Fat) get explicit group schemas (`group_schema`). The verifier
//! behaviour does not change: the schema operands/result equal `signature()`, and
//! both members are cross-target and x86-native. These tests pin that contract:
//! arity, operand kinds, cross-target admission, and x86-64 execution.

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::stdlib::StdFn;

const FAT: [(&str, StdFn); 3] = [
    ("FatPtrRawPtr", StdFn::FatPtrRawPtr),
    ("FatPtrRawLen", StdFn::FatPtrRawLen),
    ("FatPtrMake", StdFn::FatPtrMake),
];

fn base() -> CompiledProgram {
    golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0).expect("base program compiles")
}

/// `main` with the given locals and statements in front of `return 0`.
fn with_body(prefix: Vec<SirStmt>, locals: Vec<LocalSlot>) -> CompiledProgram {
    let mut p = base();
    let mut body = prefix;
    body.push(SirStmt::Return(Some(SirExpr::Int(0))));
    p.funcs[0].locals = locals;
    p.funcs[0].body = body;
    p
}

fn int_local() -> LocalSlot {
    LocalSlot { name: "i".into(), ty: Type::Int(Interval::full_i64()), qword_count: 1 }
}

fn slice_local() -> LocalSlot {
    LocalSlot {
        name: "s".into(),
        ty: Type::Slice { elem: Box::new(Type::Int(Interval::full_i64())), mutable: false },
        qword_count: 2,
    }
}

fn str_local() -> LocalSlot {
    LocalSlot { name: "t".into(), ty: Type::Str, qword_count: 2 }
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

/// A well-typed call of `func`: a fat word for FatPtr operands, ints for Int operands.
fn good_call(func: StdFn) -> SirStmt {
    let args = match func {
        StdFn::FatPtrMake => vec![SirExpr::Int(1), SirExpr::Int(2)],
        _ => vec![SirExpr::Var(0)],
    };
    SirStmt::Expr(SirExpr::StdCall { func, args })
}

fn good_locals(func: StdFn) -> Vec<LocalSlot> {
    match func {
        StdFn::FatPtrMake => vec![],
        _ => vec![slice_local()],
    }
}

#[test]
fn well_typed_calls_verify_for_every_member() {
    for (name, func) in FAT {
        let p = with_body(vec![good_call(func)], good_locals(func));
        verify(&p).unwrap_or_else(|e| panic!("{name}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn both_fat_word_readers_accept_str_and_slice_operands() {
    for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
        for local in [slice_local(), str_local()] {
            let p = with_body(
                vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![SirExpr::Var(0)] })],
                vec![local.clone()],
            );
            verify(&p).unwrap_or_else(|e| panic!("{func:?} on {:?}: {} ({})", local.ty, e.title, e.code));
        }
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for (name, func) in FAT {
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
fn fat_word_readers_reject_non_fat_operands() {
    for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
        // int literal, bool literal, and an int local: none is a str/slice/ref word.
        let cases: Vec<(&str, Vec<SirStmt>, Vec<LocalSlot>)> = vec![
            ("int literal", vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![SirExpr::Int(1)] })], vec![]),
            ("bool literal", vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![SirExpr::Bool(true)] })], vec![]),
            (
                "int local",
                vec![SirStmt::Expr(SirExpr::StdCall { func, args: vec![SirExpr::Var(0)] })],
                vec![int_local()],
            ),
        ];
        for (what, prefix, locals) in cases {
            let e = verify(&with_body(prefix, locals))
                .expect_err(&format!("{func:?} on {what} must be rejected"));
            assert_eq!(e.code, "E0901", "{func:?} on {what}: {}", e.title);
        }
    }
}

#[test]
fn fat_ptr_make_rejects_non_int_operands() {
    let cases: Vec<(&str, Vec<SirExpr>, Vec<LocalSlot>)> = vec![
        ("bool first word", vec![SirExpr::Bool(true), SirExpr::Int(2)], vec![]),
        ("str local as length", vec![SirExpr::Int(1), SirExpr::Var(0)], vec![str_local()]),
    ];
    for (what, args, locals) in cases {
        let p = with_body(vec![SirStmt::Expr(SirExpr::StdCall { func: StdFn::FatPtrMake, args })], locals);
        let e = verify(&p).expect_err(&format!("FatPtrMake with {what} must be rejected"));
        assert_eq!(e.code, "E0901", "{what}: {}", e.title);
    }
}

#[test]
fn fat_members_are_not_cross_target_gaps() {
    // Both targets have lowering arms for all three members: the member gate must not
    // report the named "is not implemented" E0902. A page-ABI gate elsewhere is separate.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for (name, func) in FAT {
            let p = with_body(vec![good_call(func)], good_locals(func));
            if let Err(e) = golda::sir_verify::verify_target(&p, target) {
                assert!(!e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
            }
        }
    }
}

// Source programs that build and read fat pointers (slices and strings), with exit codes.
const EXEC: &[(&str, &str, i32)] = &[
    ("SliceLen", "fn main() -> int { let a = [1, 2, 3, 4]\n let s: &[int] = (&a).slice(0, 4)\n return s.len() }", 4),
    ("SliceGet", "fn main() -> int { let a = [5, 6, 7]\n let s: &[int] = (&a).slice(0, 3)\n return s[1] }", 6),
    ("StrTrim", "fn main() -> int { let s = \"  ab  \"\n return std.str.trim(s).len() }", 2),
];

#[test]
fn fat_pointer_programs_execute_on_x86_64() {
    let dir = std::env::temp_dir().join(format!("golda_fat_exec_{}", std::process::id()));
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
