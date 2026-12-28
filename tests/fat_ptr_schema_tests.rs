#![forbid(unsafe_code)]
//! P1 Fat slice: `FatPtrRawPtr`, `FatPtrRawLen` (FatPtr -> Int) and `FatPtrMake`
//! (Int, Int -> Fat) get explicit group schemas (`group_schema`). The verifier
//! behaviour does not change: schema operands/result equal `signature()`, and the
//! members are cross-target and x86-native. These tests pin that contract: arity,
//! operand kinds, cross-target admission, and x86-64 execution.
//!
//! Fat operands are passed as function parameters (initialized on entry), the same
//! way `str_slice_array_schema_tests.rs` does it. A bare uninitialized local would be
//! rejected by the definite-initialization check first and prove nothing about kinds.

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirFunc, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::stdlib::StdFn;

const FAT: [(&str, StdFn); 3] = [
    ("FatPtrRawPtr", StdFn::FatPtrRawPtr),
    ("FatPtrRawLen", StdFn::FatPtrRawLen),
    ("FatPtrMake", StdFn::FatPtrMake),
];

fn int_ty() -> Type {
    Type::Int(Interval::full_i64())
}

fn slice_ty() -> Type {
    Type::Slice { elem: Box::new(int_ty()), mutable: false }
}

fn str_ty() -> Type {
    Type::Str
}

/// `main` whose parameters are `params` (parameter `i` is `Var(i)`), with one call
/// `func(args)` followed by `return 0`.
fn program(params: Vec<Type>, func: StdFn, args: Vec<SirExpr>) -> CompiledProgram {
    let mut base = golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles");
    let mut locals = Vec::new();
    let mut ps = Vec::new();
    for (i, ty) in params.into_iter().enumerate() {
        let qword_count = match ty {
            Type::Slice { .. } | Type::Str => 2,
            _ => 1,
        };
        locals.push(LocalSlot { name: format!("p{i}"), ty: ty.clone(), qword_count });
        ps.push((format!("p{i}"), ty, i));
    }
    base.funcs = vec![SirFunc {
        name: "main".into(),
        params: ps,
        ret_ty: int_ty(),
        is_pure: false,
        is_async: false,
        locals,
        body: vec![
            SirStmt::Expr(SirExpr::StdCall { func, args }),
            SirStmt::Return(Some(SirExpr::Int(0))),
        ],
        span: Default::default(),
    }];
    base
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

/// The rejection must come from the operand-kind check (`<fn> argument N: expected ..`),
/// not from a later lifetime or initialization pass that would also yield E0901.
fn assert_kind_rejection(e: &golda::diag::Diagnostic, what: &str, func: StdFn) {
    assert!(e.title.contains("argument") && e.title.contains("expected"), "{func:?} on {what}: {}", e.title);
    assert!(!e.title.contains("resource lifetime"), "{func:?} on {what}: {}", e.title);
    assert!(!e.title.contains("definite initialization"), "{func:?} on {what}: {}", e.title);
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// A well-typed call of a reader: a slice parameter (initialized on entry).
fn good_reader(func: StdFn) -> CompiledProgram {
    program(vec![slice_ty()], func, vec![SirExpr::Var(0)])
}

#[test]
fn well_typed_readers_verify() {
    // `FatPtrMake` is not in this list on purpose: its first operand must carry a resolved
    // object descriptor (sir_lifetime: "fat-pointer packing lacks a resolved object
    // descriptor"). Int literals never have one, so a schema-level positive for it is not
    // expressible. Its positive coverage is the source-level execution test below.
    for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
        let p = good_reader(func);
        verify(&p).unwrap_or_else(|e| panic!("{func:?}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn both_fat_word_readers_accept_str_and_slice_operands() {
    for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
        for ty in [slice_ty(), str_ty()] {
            let p = program(vec![ty.clone()], func, vec![SirExpr::Var(0)]);
            verify(&p).unwrap_or_else(|e| panic!("{func:?} on {ty:?}: {} ({})", e.title, e.code));
        }
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for (name, func) in FAT {
        let schema = func.group_schema().expect("group member");
        for n in [0usize, schema.operands.len() + 1] {
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let e = verify(&program(vec![], func, args)).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}");
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn fat_word_readers_reject_non_fat_operands() {
    for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
        // An int literal, a bool literal, and an initialized int parameter: none is a
        // str/slice/ref word.
        let cases: Vec<(&str, CompiledProgram)> = vec![
            ("int literal", program(vec![], func, vec![SirExpr::Int(1)])),
            ("bool literal", program(vec![], func, vec![SirExpr::Bool(true)])),
            ("int parameter", program(vec![int_ty()], func, vec![SirExpr::Var(0)])),
        ];
        for (what, p) in cases {
            let e = verify(&p).expect_err(&format!("{func:?} on {what} must be rejected"));
            assert_eq!(e.code, "E0901", "{func:?} on {what}: {}", e.title);
            assert_kind_rejection(&e, what, func);
        }
    }
}

#[test]
fn fat_ptr_make_rejects_non_int_operands() {
    let cases: Vec<(&str, CompiledProgram)> = vec![
        ("bool first word", program(vec![], StdFn::FatPtrMake, vec![SirExpr::Bool(true), SirExpr::Int(2)])),
        ("str parameter as length", program(vec![str_ty()], StdFn::FatPtrMake, vec![SirExpr::Int(1), SirExpr::Var(0)])),
    ];
    for (what, p) in cases {
        let e = verify(&p).expect_err(&format!("FatPtrMake with {what} must be rejected"));
        assert_eq!(e.code, "E0901", "{what}: {}", e.title);
        assert_kind_rejection(&e, what, StdFn::FatPtrMake);
    }
}

#[test]
fn fat_members_are_rejected_on_cross_targets() {
    // Not in the verifier's `page_sir_supported` admission list: AArch64 and RISC-V reject
    // every Fat member with E0902 (the codegen arms are unreachable). FatPtrMake takes int
    // literals and has no fat-typed locals, so the member gate reports it by name. The
    // readers take a slice parameter, which the page-subset gate may report first, so their
    // pin is the code E0902 only.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let e = verify_target(&program(vec![], StdFn::FatPtrMake, vec![SirExpr::Int(1), SirExpr::Int(2)]), target)
            .expect_err(&format!("FatPtrMake must be rejected on {target:?}"));
        assert_eq!(e.code, "E0902", "{target:?}: {}", e.title);
        assert!(e.title.contains("is not implemented"), "{target:?}: {}", e.title);
        for func in [StdFn::FatPtrRawPtr, StdFn::FatPtrRawLen] {
            let e = verify_target(&good_reader(func), target)
                .expect_err(&format!("{func:?} must be rejected on {target:?}"));
            assert_eq!(e.code, "E0902", "{func:?} on {target:?}: {}", e.title);
        }
    }
}

// Source programs whose slices and strings are fat pointers, with expected exit codes.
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
