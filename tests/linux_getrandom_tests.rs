#![forbid(unsafe_code)]
//! Typed entropy query: `std.os.getrandom` (typed `GetrandomFlags` with a
//! partial-result contract, no retry, no restart).
//!
//! Coverage: catalog exports, target gate (Linux x86-64 only), source-level
//! type/arity rejection, raw-SIR intrinsic contracts (arity, types, target,
//! lifetime), native O0-O3 buffer contracts (fill, partial-result shape,
//! locally rejected flag combinations, raw intrinsic path) and injected
//! EINTR policy (the blocking entropy wait is never restarted).

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

/// The facade guard and the Linux host intrinsic gate reject every
/// non-Linux-x86-64 target with E0902 before any code is emitted.
#[test]
fn getrandom_is_linux_x86_64_only() {
    let source = "fn main()->int { let mut out:[u8;4]=[u8(0);4]\nlet r=std.os.getrandom(&mut out, new GetrandomFlags {nonblock:false,random:false,insecure:false})\nreturn 0 }";
    compile(source, OptTier::O0, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("linux host must accept: {e:?}"));
    for target in [
        TargetOs::WindowsX86_64,
        TargetOs::BareMetalX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        let error = compile(source, OptTier::O0, target)
            .err()
            .unwrap_or_else(|| panic!("{target:?} accepted getrandom"));
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
}

/// Facade-level rejections: type mismatches surface as E0100 while the
/// argument is typed, arity slips as E0113 from parse_std_call, and the
/// qualified struct literal without `new` is an unknown std item (E0012).
#[test]
fn getrandom_facade_type_and_arity_rejections() {
    for (expression, needle) in [
        ("std.os.getrandom(out, new GetrandomFlags {nonblock:false,random:false,insecure:false})", "E0100"),
        ("std.os.getrandom(&mut out,0)", "E0100"),
        ("std.os.getrandom(&mut out)", "E0113"),
        ("std.os.getrandom(&mut out,new GetrandomFlags {nonblock:false,random:false,insecure:false},new GetrandomFlags {nonblock:false,random:false,insecure:false})", "E0113"),
        ("std.os.getrandom(&mut out,std.os.GetrandomFlags {nonblock:false,random:false,insecure:false})", "E0012"),
    ] {
        let source = format!(
            "fn main()->int {{ let mut out:[u8;4]=[u8(0);4]\nlet result={expression}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_getrandom_and_flags_type() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    assert!(os.exported_fns.contains(&"getrandom"), "missing std.os.getrandom");
    assert!(
        golda::std_catalog::catalog_mangled_fn("os", "getrandom").is_some(),
        "missing resolver for std.os.getrandom");
    assert!(os.exported_types.contains(&"GetrandomFlags"), "missing std.os type GetrandomFlags");
}

/// Raw-SIR negative tests: the intrinsic contracts are enforced by
/// verify_program (E0901) and the target gate by verify_target (E0902).
mod raw_sir {
    use golda::{ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn};

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn e(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
    fn bind(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }
    fn ret() -> SirStmt { SirStmt::Return(Some(i(0))) }
    fn u8_slice() -> Type {
        Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
    }

    fn p(types: Vec<Type>, body: Vec<SirStmt>) -> CompiledProgram {
        let locals = types.into_iter().enumerate().map(|(slot, ty)| {
            let size = ty.byte_size(&[]);
            LocalSlot { name: format!("v{slot}"), ty, qword_count: size.div_ceil(8).max(1) }
        }).collect();
        CompiledProgram {
            funcs: vec![SirFunc {
                name: "main".into(), params: vec![], ret_ty: Type::int(),
                is_pure: false, is_async: false, locals, body, span: Span::new(0, 0),
            }],
            strings: vec![],
            structs: vec![], enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostGetrandom, vec![i(0)]),
            (StdFn::HostGetrandom, vec![i(0), i(0), i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn argument_types_are_checked() {
        // getrandom wants (int flags, &mut [u8] out): an int buffer is rejected.
        let program = p(vec![], vec![e(c(StdFn::HostGetrandom, vec![i(0), i(0)])), ret()]);
        let error = verify_program(&program).expect_err("int buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // The flag word must be an int, not a slice.
        let program = p(vec![u8_slice()], vec![e(c(StdFn::HostGetrandom, vec![v(0), v(0)])), ret()]);
        let error = verify_program(&program).expect_err("slice flags accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // The slice arrives as a caller parameter, so the verified program is
        // structurally valid and only the target gate can reject it.
        let mut program = p(vec![u8_slice()], vec![
            e(c(StdFn::HostGetrandom, vec![i(0), v(0)])), ret()]);
        program.funcs[0].params.push(("s".into(), u8_slice(), 0));
        verify_program(&program).expect("linux program must verify");
        verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64] {
            let error = verify_target(&program, target).expect_err("non-linux host accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = verify_target(&program, target).expect_err("experimental abi accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
    }

    #[test]
    fn writing_through_a_freed_owner_is_a_lifetime_error() {
        fn slice() -> Type {
            Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
        }
        fn view(slot: usize) -> SirExpr { c(StdFn::SliceFromBuf, vec![v(slot), i(8)]) }
        fn alloc() -> SirExpr { c(StdFn::AllocBuf, vec![i(8)]) }
        fn free(slot: usize) -> SirStmt { e(c(StdFn::FreeBuf, vec![v(slot)])) }
        let mut program = p(vec![Type::OwnedBuf, slice()], vec![
            bind(0, alloc()),
            bind(1, view(0)),
            free(0),
            e(c(StdFn::HostGetrandom, vec![i(0), v(1)])),
            ret(),
        ]);
        let error = verify_program(&program).expect_err("freed buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        assert!(error.title.contains("lifetime") || error.title.contains("ownership"), "{error:?}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{compile, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        os::unix::fs::PermissionsExt,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-getrandom-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        root
    }

    fn build_and_run(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new(&exe).current_dir(root).output().unwrap();
        output.status.code().unwrap_or_else(|| panic!("{tier:?}: signal {:?}", output.status))
    }

    /// Buffer contract at every tier: a default-flags request fills the
    /// caller's buffer (Ok(n) with n == len) and never leaves it untouched;
    /// the locally rejected RANDOM|INSECURE combination returns -EINVAL with
    /// the buffer unmodified; the raw intrinsic shares the same path.
    #[test]
    fn buffer_contract_all_tiers() {
        let source = r#"
fn main() -> int {
    let mut out: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut out, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => {
            if n != 32 { return 71; }
            let mut same: bool = true;
            for i in 0..32 { if out[i] != u8(170) { same = false; } }
            if same { return 70; }
        }
    }
    let mut b: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut b, new GetrandomFlags {nonblock:false, random:true, insecure:true}) {
        Result::Ok(_) => return 61,
        Result::Err(e) => {
            if e != -22 { return 1000 - e; }
            for i in 0..32 { if b[i] != u8(170) { return 62; } }
        }
    }
    let mut c: [u8;32] = [u8(170);32]
    let n: int = linux_host_getrandom(0, &mut c)
    if n != 32 { return 63; }
    let mut same2: bool = true;
    for i in 0..32 { if c[i] != u8(170) { same2 = false; } }
    if same2 { return 64; }
    return 0
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("buf-{tier:?}"));
            let code = build_and_run(source, tier, &root);
            assert_eq!(code, 0, "{tier:?}: exit={code}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Injected EINTR: the first getrandom attempt returns -EINTR without a
    /// restart (the buffer stays untouched), and the next request completes.
    #[test]
    fn injected_eintr_is_surfaced_without_restart_all_tiers() {
        let source = r#"
fn main() -> int {
    let mut a: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut a, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Ok(_) => return 41,
        Result::Err(e) => { if e != -4 { return 42; } }
    }
    for i in 0..32 { if a[i] != u8(170) { return 46; } }
    let mut b: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut b, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Ok(n) => {
            if n != 32 { return 43; }
            let mut same: bool = true;
            for i in 0..32 { if b[i] != u8(170) { same = false; } }
            if same { return 44; }
            return 0;
        }
        Result::Err(_) => return 45,
    }
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("eintr-{tier:?}"));
            let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_getrandom_eintr_fault.py"))
                .arg(&report).arg(&exe)
                .current_dir(&root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(), Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout, String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert!(
                stats.contains("\"calls\": {\"getrandom\": 2}"),
                "{tier:?}: {stats}");
            assert!(
                stats.contains("\"injected\": {\"getrandom\": 1}"),
                "{tier:?}: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Locally rejected flags never reach the kernel: under `--count-only`
    /// the tracer counts zero getrandom syscalls while the program still
    /// observes the local -EINVAL, which distinguishes the wrapper's own
    /// validation from a kernel rejection.
    #[test]
    fn locally_rejected_flags_issue_no_syscall() {
        let source = r#"
fn main() -> int {
    let mut b: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut b, new GetrandomFlags {nonblock:false, random:true, insecure:true}) {
        Result::Ok(_) => return 61,
        Result::Err(e) => {
            if e != -22 { return 1000 - e; }
            for i in 0..32 { if b[i] != u8(170) { return 62; } }
            return 0;
        }
    }
}
"#;
        let tier = OptTier::O0;
        let root = temp_root("local-reject");
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        let report = root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_getrandom_eintr_fault.py"))
            .arg("--count-only")
            .arg(&report).arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(), Some(0),
            "stdout={:?} stderr={}", output.stdout, String::from_utf8_lossy(&output.stderr));
        let stats = std::fs::read_to_string(&report).unwrap();
        assert!(stats.contains("\"calls\": {\"getrandom\": 0}"), "{stats}");
        assert!(stats.contains("\"injected\": {\"getrandom\": 0}"), "{stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
