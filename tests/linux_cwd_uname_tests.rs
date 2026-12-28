#![forbid(unsafe_code)]
//! Bounded typed Linux x86-64 process-context queries: `std.os.getcwd_bytes`
//! (working directory) and `std.os.uname_bytes` with typed `UtsField`
//! observers (sysname/nodename/release/version/machine/domainname).
//!
//! Coverage: target gate (Linux x86-64 only), source-level type/arity
//! rejection, raw-SIR intrinsic contracts (arity, types, target, lifetime),
//! native O0-O3 runs checking exact getcwd paths, buffer bounds with
//! untouched sentinels, the fixed 390-byte utsname record and field layout,
//! and injected EINTR policy (both queries retry) plus a ptrace count-only
//! run proving locally rejected buffers issue no syscall at all.
//!
//! Two ptrace-injected error-path regressions run unconditionally (no
//! userns needed): partial write + EFAULT, the "(unreachable)/" marker,
//! an anomalous getcwd count > capacity and malformed path formats all
//! surface the documented Err with the caller buffer untouched. The real
//! namespace+chroot reproduction is capability-gated: it skips with a
//! loud report when unshare/chroot is forbidden by policy (recognized
//! capability errnos only - unexpected errors are always failures) and
//! is mandatory under GOLDA_FORCE_UNREACHABLE_TEST, which the CI job
//! `.github/workflows/unreachable-cwd.yml` sets on every push/PR. The
//! gate matrix, the harness classifier self-test and the structured
//! skip/error reports are all checked automatically by tests here.

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

/// Byte literal helper: every fixture byte is emitted as `u8(n),...`.
fn literal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("u8({b})")).collect::<Vec<_>>().join(",")
}

#[test]
fn process_context_is_linux_x86_64_only() {
    // Each wrapper carries both the facade guard and the Linux host intrinsic
    // gate, so every non-Linux-x86-64 target fails with E0902.
    for expression in [
        "std.os.getcwd_bytes(&mut out)",
        "std.os.uname_bytes(&mut out)",
        "std.os.uname_field_len(&out, UtsField::Sysname)",
        "std.os.uname_field_equals(&out, UtsField::Machine, &p)",
    ] {
        let source = format!(
            "fn main()->int {{ let p:[u8;5]=[u8(76),u8(105),u8(110),u8(117),u8(120)]\nlet mut out:[u8;390]=[u8(0);390]\nlet result={expression}\nreturn 0 }}");
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{expression}: {e:?}"));
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = compile(&source, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted {expression}"));
            assert_eq!(error.code, "E0902", "{target:?} {expression}: {error:?}");
        }
    }
}

#[test]
fn process_context_rejects_wrong_types_and_arity() {
    // Wrong argument types surface as E0100 while the argument is typed,
    // wrong arity slips as E0113 from parse_std_call, and a bare enum
    // variant is E0012 — all before any code is emitted.
    for (expression, needle) in [
        ("std.os.getcwd_bytes(out)", "E0100"),
        ("std.os.getcwd_bytes()", "E0113"),
        ("std.os.getcwd_bytes(&mut out, &mut out)", "E0113"),
        ("std.os.uname_bytes(out)", "E0100"),
        ("std.os.uname_bytes()", "E0113"),
        ("std.os.uname_field_len(&out)", "E0113"),
        ("std.os.uname_field_len(&out, 0)", "E0100"),
        ("std.os.uname_field_len(&out, Sysname)", "E0012"),
        ("std.os.uname_field_equals(&out, UtsField::Sysname)", "E0113"),
        ("std.os.uname_field_equals(&out, UtsField::Sysname, &p, &p)", "E0113"),
        ("std.os.uname_field_equals(&out, 0, &p)", "E0100"),
    ] {
        let source = format!(
            "fn main()->int {{ let p:[u8;5]=[u8(76),u8(105),u8(110),u8(117),u8(120)]\nlet mut out:[u8;390]=[u8(0);390]\nlet result={expression}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_process_context_and_types() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in ["getcwd_bytes", "uname_bytes", "uname_field_len", "uname_field_equals"] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}");
        // The contract document is regression-tested by
        // tests/linux_safe_wrapper_tests.rs for every exported function.
    }
    assert!(os.exported_types.contains(&"UtsField"), "missing std.os.UtsField");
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
    fn str() -> SirExpr { SirExpr::StrId(0) }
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
            strings: vec!["field".into()], structs: vec![], enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostGetcwd, vec![]),
            (StdFn::HostGetcwd, vec![i(0), i(0)]),
            (StdFn::HostUname, vec![]),
            (StdFn::HostUname, vec![i(0), i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn argument_types_are_checked() {
        // Both intrinsics want exactly one checked mutable u8 slice: an int
        // or a str buffer is rejected before any descriptor work.
        for func in [StdFn::HostGetcwd, StdFn::HostUname] {
            for bad in [i(0), str()] {
                let program = p(vec![], vec![e(c(func, vec![bad.clone()])), ret()]);
                let error = verify_program(&program).expect_err("bad buffer accepted");
                assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            }
        }
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // The slice arrives as a caller parameter, so the verified program is
        // structurally valid and only the target gate can reject it.
        let mut program = p(vec![u8_slice()], vec![
            e(c(StdFn::HostGetcwd, vec![v(0)])), ret()]);
        program.funcs[0].params.push(("s".into(), u8_slice(), 0));
        verify_program(&program).expect("linux program must verify");
        verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64] {
            let error = verify_target(&program, target).expect_err("non-linux host accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        // AArch64/RISC-V64 stay experimental: the process-context intrinsics
        // are Linux x86-64 only and rejected through the same gate.
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = verify_target(&program, target).expect_err("experimental abi accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        // The uname intrinsic carries the same gate.
        let mut program = p(vec![u8_slice()], vec![
            e(c(StdFn::HostUname, vec![v(0)])), ret()]);
        program.funcs[0].params.push(("s".into(), u8_slice(), 0));
        verify_program(&program).expect("linux program must verify");
        for target in [TargetOs::WindowsX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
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
        for func in [StdFn::HostGetcwd, StdFn::HostUname] {
            let program = p(vec![Type::OwnedBuf, slice()], vec![
                bind(0, alloc()),
                bind(1, view(0)),
                free(0),
                e(c(func, vec![v(1)])),
                ret(),
            ]);
            let error = verify_program(&program).expect_err("freed buffer accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("lifetime") || error.title.contains("ownership"), "{func:?}: {error:?}");
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{compile, literal, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-cwd-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        root
    }

    fn run(source: &str, tier: OptTier, root: &std::path::Path) {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
        assert_eq!(
            output.status.code(), Some(0),
            "{tier:?}: exit={:?} stdout={:?} stderr={:?}",
            output.status.code(), output.stdout, output.stderr);
    }

    /// getcwd roundtrip: the published bytes are exactly the canonical
    /// absolute path of the fixture root plus one trailing NUL, and the
    /// returned count matches.
    #[test]
    fn getcwd_roundtrip_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("round-{tier:?}"));
            let expect = std::fs::canonicalize(&root).unwrap();
            let bytes = expect.as_os_str().as_bytes();
            let source = format!(r#"
fn main() -> int {{
    let expect: [u8;{n}] = [{lit}]
    let mut gbuf: [u8;4096] = [u8(0);4096]
    match std.os.getcwd_bytes(&mut gbuf) {{
        Err(e) => return 10 + (-e),
        Ok(n) => {{
            if n != {n} + 1 {{ return 11 }}
            if gbuf[n - 1] != u8(0) {{ return 12 }}
            for i in 0..{n} {{ if gbuf[i] != expect[i] {{ return 13 }} }}
        }},
    }}
    return 0
}}
"#,
                n = bytes.len(),
                lit = literal(bytes),
            );
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// getcwd buffer policy: [u8;1] and a path that cannot fit are local or
    /// kernel -ERANGE, oversized buffers are local -ENAMETOOLONG, and every
    /// rejected call leaves the sentinel-filled buffer untouched.
    #[test]
    fn getcwd_buffer_bounds_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("bounds-{tier:?}"));
            let source = r#"
fn main() -> int {
    // capacity1 cannot hold any path plus its NUL: local -ERANGE
    let mut tiny: [u8;1] = [u8(170);1]
    match std.os.getcwd_bytes(&mut tiny) {
        Err(e) => { if e != -34 { return 10 } },
        Ok(_) => return 11,
    }
    if tiny[0] != u8(170) { return 12 }
    // above PATH_MAX: local -ENAMETOOLONG, never reaches the kernel
    let mut huge: [u8;4097] = [u8(170);4097]
    match std.os.getcwd_bytes(&mut huge) {
        Err(e) => { if e != -36 { return 13 } },
        Ok(_) => return 14,
    }
    if huge[0] != u8(170) { return 15 }
    // capacity2 only fits "/" + NUL; the fixture root is longer, so the
    // kernel itself reports ERANGE (no silent truncation)
    let mut min: [u8;2] = [u8(170);2]
    match std.os.getcwd_bytes(&mut min) {
        Err(e) => { if e != -34 { return 16 } },
        Ok(_) => return 17,
    }
    if min[0] != u8(170) { return 18 }
    // a full PATH_MAX buffer succeeds and is large enough for the root
    let mut full: [u8;4096] = [u8(0);4096]
    match std.os.getcwd_bytes(&mut full) {
        Err(e) => return 20 + (-e),
        Ok(n) => { if n < 2 || n > 4096 { return 21 } if full[n - 1] != u8(0) { return 22 } },
    }
    return 0
}
"#;
            run(source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// uname roundtrip: Ok(390) with the typed field observers reading the
    /// fixed Linux x86-64 utsname layout (six65-byte slots).
    #[test]
    fn uname_roundtrip_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("uname-{tier:?}"));
            let source = r#"
fn main() -> int {
    let linux: [u8;5] = [u8(76),u8(105),u8(110),u8(117),u8(120)]
    let mach: [u8;6] = [u8(120),u8(56),u8(54),u8(95),u8(54),u8(52)]
    let mut ubuf: [u8;390] = [u8(0);390]
    match std.os.uname_bytes(&mut ubuf) {
        Err(e) => return 20 + (-e),
        Ok(n) => { if n != 390 { return 21 } },
    }
    if std.os.uname_field_equals(&ubuf, UtsField::Sysname, &linux) != 1 { return 22 }
    if std.os.uname_field_equals(&ubuf, UtsField::Machine, &mach) != 1 { return 23 }
    // wrong expected bytes or a wrong field must not match
    if std.os.uname_field_equals(&ubuf, UtsField::Sysname, &mach) != 0 { return 24 }
    if std.os.uname_field_equals(&ubuf, UtsField::Machine, &linux) != 0 { return 25 }
    // every slot is NUL-terminated within its65 bytes
    if std.os.uname_field_len(&ubuf, UtsField::Sysname) < 0 { return 26 }
    if std.os.uname_field_len(&ubuf, UtsField::Nodename) < 0 { return 27 }
    if std.os.uname_field_len(&ubuf, UtsField::Release) <= 0 { return 28 }
    if std.os.uname_field_len(&ubuf, UtsField::Version) <= 0 { return 29 }
    if std.os.uname_field_len(&ubuf, UtsField::Machine) <= 0 { return 30 }
    if std.os.uname_field_len(&ubuf, UtsField::Domainname) < 0 { return 31 }
    // sysname and machine are stable on this target
    if std.os.uname_field_len(&ubuf, UtsField::Sysname) != 5 { return 32 }
    if std.os.uname_field_len(&ubuf, UtsField::Machine) != 6 { return 33 }
    return 0
}
"#;
            run(source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// uname buffer bounds: records below390 bytes are rejected locally
    /// with -EINVAL and untouched; larger buffers publish exactly390 bytes
    /// and keep their sentinel tail.
    #[test]
    fn uname_buffer_bounds_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("ubounds-{tier:?}"));
            let source = r#"
fn main() -> int {
    let mut tiny: [u8;389] = [u8(170);389]
    match std.os.uname_bytes(&mut tiny) {
        Err(e) => { if e != -22 { return 10 } },
        Ok(_) => return 11,
    }
    if tiny[0] != u8(170) { return 12 }
    let mut big: [u8;500] = [u8(170);500]
    match std.os.uname_bytes(&mut big) {
        Err(e) => return 20 + (-e),
        Ok(n) => { if n != 390 { return 21 } },
    }
    for i in 390..500 { if big[i] != u8(170) { return 22 } }
    if std.os.uname_field_len(&big, UtsField::Sysname) <= 0 { return 23 }
    return 0
}
"#;
            run(source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Field observers are pure layout readers: a slot that does not fit
    /// the buffer is -1, a short buffer never matches, and an empty slot
    /// reports length0 without reading past it.
    #[test]
    fn uname_field_observer_bounds_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("ufield-{tier:?}"));
            let source = r#"
fn main() -> int {
    let linux: [u8;5] = [u8(76),u8(105),u8(110),u8(117),u8(120)]
    //64 bytes cannot hold even slot0 (65 bytes): -1 for every field
    let mut tiny: [u8;64] = [u8(65);64]
    if std.os.uname_field_len(&tiny, UtsField::Sysname) != -1 { return 10 }
    if std.os.uname_field_len(&tiny, UtsField::Domainname) != -1 { return 11 }
    if std.os.uname_field_equals(&tiny, UtsField::Sysname, &linux) != 0 { return 12 }
    // a valid slot0 with an immediate NUL reports length0
    let mut slot: [u8;65] = [u8(0);65]
    if std.os.uname_field_len(&slot, UtsField::Sysname) != 0 { return 13 }
    if std.os.uname_field_equals(&slot, UtsField::Sysname, &linux) != 0 { return 14 }
    // slots beyond the buffer stay rejected even when slot0 fits
    let mut half: [u8;130] = [u8(0);130]
    if std.os.uname_field_len(&half, UtsField::Sysname) != 0 { return 15 }
    if std.os.uname_field_len(&half, UtsField::Nodename) != 0 { return 16 }
    if std.os.uname_field_len(&half, UtsField::Release) != -1 { return 17 }
    return 0
}
"#;
            run(source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Injected EINTR: both getcwd and uname are read-only queries, so the
    /// host helpers retry until the real call succeeds; the child exits0
    /// and the report shows two calls (one injected + one real) per syscall.
    #[test]
    fn injected_eintr_queries_retry_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("eintr-{tier:?}"));
            let source = r#"
fn main() -> int {
    let mut gbuf: [u8;4096] = [u8(0);4096]
    match std.os.getcwd_bytes(&mut gbuf) {
        Err(e) => return 10 + (-e),
        Ok(n) => { if n < 2 { return 11 } if n > 4096 { return 13 } if gbuf[n - 1] != u8(0) { return 12 } },
    }
    let mut ubuf: [u8;390] = [u8(0);390]
    match std.os.uname_bytes(&mut ubuf) {
        Err(e) => return 20 + (-e),
        Ok(n) => { if n != 390 { return 21 } },
    }
    return 0
}
"#;
            let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_cwd_uname_fault.py"))
                .arg(&report).arg(&exe)
                .current_dir(&root)
                .output().unwrap();
            assert_eq!(
                output.status.code(), Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout, String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert!(
                stats.contains("\"getcwd\": 2") && stats.contains("\"uname\": 2"),
                "{tier:?}: both queries must retry once: {stats}");
            assert!(
                stats.contains("\"injected\": {\"getcwd\": 1, \"uname\": 1}")
                    || (stats.contains("\"getcwd\": 1") && stats.contains("\"uname\": 1")),
                "{tier:?}: exactly one injection per syscall: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Ptrace count-only mode: locally rejected buffers (capacity1,
    /// capacity389) never issue getcwd/uname at all.
    #[test]
    fn local_rejects_issue_no_syscall_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("nosys-{tier:?}"));
            let source = r#"
fn main() -> int {
    let mut tiny: [u8;1] = [u8(0);1]
    match std.os.getcwd_bytes(&mut tiny) {
        Err(e) => { if e != -34 { return 10 } },
        Ok(_) => return 11,
    }
    let mut small: [u8;389] = [u8(0);389]
    match std.os.uname_bytes(&mut small) {
        Err(e) => { if e != -22 { return 12 } },
        Ok(_) => return 13,
    }
    return 0
}
"#;
            let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_cwd_uname_fault.py"))
                .arg(&report).arg(&exe).arg("--count-only")
                .current_dir(&root)
                .output().unwrap();
            assert_eq!(
                output.status.code(), Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout, String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert!(
                stats.contains("\"getcwd\": 0") && stats.contains("\"uname\": 0"),
                "{tier:?}: rejected buffers must issue no syscall: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// What one run of the capability-gated harness should do.
    #[derive(Debug, PartialEq, Eq)]
    enum UnreachableGate {
        Run,
        Skip,
        Fail,
    }

    /// Pure gate decision for the namespace/chroot test (review remark:
    /// skip only recognized unavailability, never mask real failures).
    /// Exit 0 -> Run; exit 2 (structured unavailability) -> Skip unless
    /// GOLDA_FORCE_UNREACHABLE_TEST is set, which makes it Fail - that
    /// env var is what the mandatory CI job
    /// `.github/workflows/unreachable-cwd.yml` sets; any other exit
    /// (harness internal error, unexpected errno -> exit 1) is always
    /// Fail. Kept as a pure function so the whole matrix is unit-tested.
    fn unreachable_gate(force: bool, code: Option<i32>) -> UnreachableGate {
        match code {
            Some(0) => UnreachableGate::Run,
            Some(2) if !force => UnreachableGate::Skip,
            _ => UnreachableGate::Fail,
        }
    }

    /// Automatic check of the skip/force/unexpected matrix (review
    /// remark: no manual-only verification).
    #[test]
    fn unreachable_gate_classifies_skip_force_and_unexpected() {
        // structured unavailability without force -> loud skip
        assert_eq!(unreachable_gate(false, Some(2)), UnreachableGate::Skip);
        // structured unavailability under the mandatory env var -> fail
        assert_eq!(unreachable_gate(true, Some(2)), UnreachableGate::Fail);
        // capable environment -> run (force changes nothing here)
        assert_eq!(unreachable_gate(false, Some(0)), UnreachableGate::Run);
        assert_eq!(unreachable_gate(true, Some(0)), UnreachableGate::Run);
        // unexpected exits always fail, force or not: internal error,
        // missing report, child crash - never a skip
        for code in [None, Some(1), Some(3), Some(113)] {
            assert_eq!(unreachable_gate(false, code), UnreachableGate::Fail, "{code:?}");
            assert_eq!(unreachable_gate(true, code), UnreachableGate::Fail, "{code:?}");
        }
    }

    /// Real user+mount namespace + chroot (PR #139 review scenario):
    /// after chroot the kernel getcwd reports the fs/d_path.c marker
    /// "(unreachable)/...", which is not an absolute path. The wrapper
    /// keeps its absolute-path guarantee by rejecting the marker with
    /// -ENOENT, and the caller's buffer must stay untouched (bytes are
    /// staged and published only after every check passes).
    ///
    /// Capability-dependent: the namespace+chroot dance needs kernel,
    /// container and seccomp policy that ordinary restricted Linux
    /// environments may forbid (the review reproduced exactly that with
    /// a seccomp filter returning EPERM for unshare). The harness then
    /// reports availability explicitly (exit 2 + structured reason, no
    /// map files written for an unready child; only recognized
    /// capability errnos - EPERM/ENOSYS/EAGAIN - reach the skip, while
    /// unexpected errnos, EOF and internal errors exit 1 as failures)
    /// and this test SKIPS with a loud message instead of failing -
    /// unless GOLDA_FORCE_UNREACHABLE_TEST is set, which the mandatory
    /// CI job `.github/workflows/unreachable-cwd.yml` does on every
    /// push/PR. When the environment IS capable, failures are never
    /// masked. The
    /// deterministic marker/untouched regressions that must run in
    /// every supported environment live in
    /// injected_error_paths_leave_buffer_untouched_all_tiers (ptrace
    /// substitution, no userns required).
    #[test]
    fn unreachable_cwd_rejected_with_untouched_buffer_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("unreach-{tier:?}"));
            let source = r#"
fn main() -> int {
    let mut gbuf: [u8;4096] = [u8(170);4096]
    match std.os.getcwd_bytes(&mut gbuf) {
        Ok(_) => return 20,
        Err(e) => { if e != -2 { return 21 } },
    }
    let mut i = 0
    while i < 4096 {
        if i < 0 { return 23 }
        if gbuf[i] != u8(170) { return 22 }
        i = i + 1
    }
    return 0
}
"#;
            let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_cwd_unreachable.py"))
                .arg("--exe").arg(&exe)
                .arg("--report").arg(&report)
                .current_dir(&root)
                .output()
                .unwrap();
            let code = output.status.code();
            let text = std::fs::read_to_string(&report).unwrap_or_else(|_| {
                format!("stdout={:?} stderr={}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr))
            });
            let force = std::env::var_os("GOLDA_FORCE_UNREACHABLE_TEST").is_some();
            match unreachable_gate(force, code) {
                UnreachableGate::Fail => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    let msg = if force && code == Some(2) {
                        format!(
                            "unreachable-cwd execution is mandatory here but the \
                             environment is unavailable: {text} stderr={stderr}")
                    } else {
                        format!(
                            "{tier:?}: unreachable harness failure (code={code:?}) \
                             stdout={:?} stderr={stderr} report={text}",
                            output.stdout)
                    };
                    std::fs::remove_dir_all(&root).unwrap();
                    panic!("{msg}");
                }
                UnreachableGate::Skip => {
                    println!(
                        "SKIPPED {tier:?} (capability-dependent userns/chroot): {text}");
                    std::fs::remove_dir_all(&root).unwrap();
                    return;
                }
                UnreachableGate::Run => {}
            }
            assert!(
                text.contains("\"marker_ok\": true"),
                "{tier:?}: environment must yield the disconnected marker: {text}");
            assert!(
                text.contains("\"exit\": 0"),
                "{tier:?}: wrapper must reject with -ENOENT and an untouched buffer: {text}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Substituted syscall results (ptrace; mandatory, no userns): the
    /// injector writes bytes into the wrapper's private staging buffer
    /// and returns a chosen count/errno without executing the kernel
    /// call. Scenarios at O0-O3: partial write + non-restartable EFAULT
    /// for both queries, the "(unreachable)/" marker with a success
    /// count, an anomalous getcwd count > capacity, and malformed
    /// formats (path not starting with '/', missing trailing NUL). Every
    /// case must surface the documented Err and leave the caller buffer
    /// byte-for-byte untouched (a touched buffer exits 60).
    ///
    /// Proof boundary: ptrace proves how the wrapper behaves GIVEN a
    /// substituted result - staging, validation and untouched-buffer
    /// guarantees on error paths, including under optimization. It does
    /// NOT prove that the Linux kernel ever produces such results; real
    /// kernel semantics are covered by the roundtrip tests and by the
    /// capability-gated namespace/chroot test above.
    #[test]
    fn injected_error_paths_leave_buffer_untouched_all_tiers() {
        // Program exit = -Err errno (14/2/34/22);40 = unexpected Ok;
        // 60 = caller buffer was modified;61/62 = fixture defects.
        let getcwd_source = r#"
fn main() -> int {
    let mut gbuf: [u8;4096] = [u8(170);4096]
    match std.os.getcwd_bytes(&mut gbuf) {
        Ok(_) => return 40,
        Err(e) => {
            let mut i = 0
            while i < 4096 {
                if i < 0 { return 61 }
                if gbuf[i] != u8(170) { return 60 }
                i = i + 1
            }
            if e > 0 { return 62 }
            return 0 - e
        }
    }
}
"#;
        let uname_source = r#"
fn main() -> int {
    let mut ubuf: [u8;390] = [u8(170);390]
    match std.os.uname_bytes(&mut ubuf) {
        Ok(_) => return 40,
        Err(e) => {
            let mut i = 0
            while i < 390 {
                if i < 0 { return 61 }
                if ubuf[i] != u8(170) { return 60 }
                i = i + 1
            }
            if e > 0 { return 62 }
            return 0 - e
        }
    }
}
"#;
        // (case name, --inject poke:<hex>:<rax>, expected exit = -errno).
        // The hex bytes are written at rdi (the staging buffer the host
        // helper passes to the syscall) and rax becomes the result.
        let getcwd_cases: [(&str, &str, i32); 5] = [
            // partial write + non-restartable EFAULT (-14)
            ("partial-e fault", "poke:7061727469616c:-14", 14),
            // marker + success count 15 -> -ENOENT (-2)
            ("marker-unreachable", "poke:28756e726561636861626c65292f00:15", 2),
            // anomalous count 4097 > capacity 4096 -> -ERANGE (-34)
            ("count-over-cap", "poke:5a5a5a5a5a5a5a5a:4097", 34),
            // "relative/x\0" does not start with '/' -> -EINVAL (-22)
            ("not-absolute", "poke:72656c61746976652f7800:11", 22),
            // "/no-nul-here" without trailing NUL -> -EINVAL (-22)
            ("missing-nul", "poke:2f6e6f2d6e756c2d68657265:12", 22),
        ];
        let uname_cases: [(&str, &str, i32); 1] = [
            // partial write + non-restartable EFAULT (-14)
            ("partial-e fault", "poke:55555555555555555555555555555555:-14", 14),
        ];
        for tier in TIERS {
            let root = temp_root(&format!("inj-{tier:?}"));
            for (label, source, cases) in [
                ("getcwd", getcwd_source, &getcwd_cases[..]),
                ("uname", uname_source, &uname_cases[..]),
            ] {
                let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                    .unwrap_or_else(|e| panic!("{tier:?} {label}: {e:?}"));
                let exe = root.join(format!("exe-{tier:?}-{label}"));
                std::fs::write(&exe, artifact.bytes).unwrap();
                std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
                for (name, spec, want) in cases {
                    let report =
                        root.join(format!("report-{tier:?}-{label}-{name}.json"));
                    let output = Command::new("python3")
                        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_cwd_uname_fault.py"))
                        .arg("--inject").arg(spec)
                        .arg(&report).arg(&exe)
                        .current_dir(&root)
                        .output()
                        .unwrap();
                    let text = std::fs::read_to_string(&report).unwrap_or_default();
                    assert_eq!(
                        output.status.code(), Some(*want),
                        "{tier:?} {label}/{name}: stdout={:?} stderr={} report={text}",
                        output.stdout, String::from_utf8_lossy(&output.stderr));
                    assert!(
                        text.contains(&format!("\"exit\": {want}")),
                        "{tier:?} {label}/{name}: report={text}");
                    assert!(
                        text.contains("\"mode\": \"poke\""),
                        "{tier:?} {label}/{name}: injection must be recorded: {text}");
                    assert!(
                        text.contains(&format!("\"{label}\": 1")),
                        "{tier:?} {label}/{name}: exactly one call must be substituted: {text}");
                }
            }
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Automatic harness gate checks (review remark): the classifier
    /// self-test (recognized capability errnos -> skip, unexpected
    /// errnos/EOF -> failure), the structured unavailability report that
    /// feeds the skip path, and the unexpected-internal-error path that
    /// must exit 1 and never masquerade as a skip.
    #[test]
    fn unreachable_harness_gate_paths_are_checked_automatically() {
        let harness =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_cwd_unreachable.py");

        //1. classification self-test inside the harness itself. The
        // sub-checks below are driven by this test and must not depend
        // on ambient gate environment (e.g. a CI-side
        // GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE used by the negative
        // wiring check), so the knob is explicitly removed unless a
        // case sets it itself.
        let out = Command::new("python3")
            .arg(harness)
            .arg("--self-test")
            .env_remove("GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(), Some(0),
            "harness self-test failed: stdout={:?} stderr={:?}",
            out.stdout, out.stderr);

        //2. simulated unavailability -> structured exit 2 (skip input)
        let root = temp_root("harness-sim");
        let report = root.join("sim.json");
        let out = Command::new("python3")
            .arg(harness)
            .arg("--exe").arg("/bin/true")
            .arg("--report").arg(&report)
            .env("GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE", "1")
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(), Some(2),
            "simulate must be a structured skip: stdout={:?} stderr={:?}",
            out.stdout, String::from_utf8_lossy(&out.stderr));
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(
            text.contains("\"available\": false") && text.contains("simulated"),
            "simulate report must carry availability + reason: {text}");
        assert_eq!(unreachable_gate(false, out.status.code()), UnreachableGate::Skip);
        assert_eq!(unreachable_gate(true, out.status.code()), UnreachableGate::Fail);
        std::fs::remove_dir_all(&root).unwrap();

        //3. unexpected internal error -> exit 1 with diagnostics, never a skip
        let root = temp_root("harness-broken");
        let report = root.join("broken.json");
        let out = Command::new("python3")
            .arg(harness)
            .arg("--exe").arg("/nonexistent/golda-broken-exe")
            .arg("--report").arg(&report)
            .env_remove("GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE")
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(), Some(1),
            "internal error must be exit 1: stdout={:?} stderr={:?}",
            out.stdout, String::from_utf8_lossy(&out.stderr));
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(
            text.contains("\"error\""),
            "internal error must carry diagnostics: {text}");
        assert_eq!(unreachable_gate(false, out.status.code()), UnreachableGate::Fail);
        assert_eq!(unreachable_gate(true, out.status.code()), UnreachableGate::Fail);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[path = "support/spawn.rs"]
mod spawn;
