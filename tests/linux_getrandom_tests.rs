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
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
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

    /// Compile `source`, run it under the ptrace injector with `extra`
    /// arguments, and return the JSON report text.
    fn run_injector(source: &str, tier: OptTier, root: &std::path::Path, extra: &[&str]) -> String {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        let report = root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = Command::new("python3");
        command
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_getrandom_eintr_fault.py"));
        for arg in extra {
            command.arg(arg);
        }
        let output = command.arg(&report).arg(&exe).current_dir(root).output().unwrap();
        assert_eq!(
            output.status.code(), Some(0),
            "{tier:?}: stdout={:?} stderr={}",
            output.stdout, String::from_utf8_lossy(&output.stderr));
        std::fs::read_to_string(&report).unwrap()
    }

    /// Deterministic partial result: the injector writes a known prefix
    /// (b[i] = i + 1) into the child's buffer and returns n = 16 for a
    /// 32-byte request, so `Ok(16)` must be published with the first16
    /// bytes replaced and the tail untouched. This covers the facade's
    /// handling of `Ok(n < len)`; it does not reproduce real kernel signal
    /// delivery or a kernel short read, which are documented instead
    /// (a signal during a large flags=0 request and a drained
    /// GRND_RANDOM pool can both produce short reads).
    #[test]
    fn injected_partial_result_is_published_all_tiers() {
        let source = r#"
fn main() -> int {
    let mut out: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut out, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => {
            if n != 16 { return 71; }
            for i in 0..16 { if out[i] != u8(i + 1) { return 72; } }
            for i in 16..32 { if out[i] != u8(170) { return 73; } }
            return 0;
        }
    }
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("partial-{tier:?}"));
            let stats = run_injector(source, tier, &root, &["--poke-bytes=16", "--return-n=16"]);
            assert!(stats.contains("\"calls\": {\"getrandom\": 1}"), "{tier:?}: {stats}");
            assert!(stats.contains("\"injected\": {\"getrandom\": 1}"), "{tier:?}: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Anomalous successful count after a write: the injector writes the
    /// whole32-byte buffer and returns n = 64, so the facade must convert
    /// it to Err(-5). The buffer is deliberately not asserted untouched:
    /// this case exists only under a subverted syscall result, where the
    /// untouched-buffer guarantee is not claimed.
    #[test]
    fn anomalous_success_count_is_rejected() {
        let source = r#"
fn main() -> int {
    let mut out: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut out, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Ok(_) => return 61,
        Result::Err(e) => {
            if e != -5 { return 1000 - e; }
            return 0;
        }
    }
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("anomaly-{tier:?}"));
            let stats = run_injector(source, tier, &root, &["--poke-bytes=32", "--return-n=64"]);
            assert!(stats.contains("\"calls\": {\"getrandom\": 1}"), "{tier:?}: {stats}");
            assert!(stats.contains("\"injected\": {\"getrandom\": 1}"), "{tier:?}: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Local pass-through and kernel capability are separated here. The
    /// `--count-only` assertion (`calls = 2`) proves only that the valid
    /// combinations 3 (NONBLOCK|RANDOM) and 5 (NONBLOCK|INSECURE) pass the
    /// facade's local validation and reach the kernel. The accepted
    /// outcomes are capability-aware: Ok(n) with a sane range, -EAGAIN
    /// when the source is not ready (environment state), and — for
    /// combination 5 only — the documented -EINVAL from kernels without
    /// GRND_INSECURE (Linux older than 5.6, unless backported).
    /// Combination 3 uses only ancient flags, so EINVAL there stays a
    /// failure.
    #[test]
    fn valid_flag_combinations_reach_the_kernel() {
        let source = r#"
fn main() -> int {
    let mut a: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut a, new GetrandomFlags {nonblock:true, random:true, insecure:false}) {
        Result::Ok(n) => { if n < 0 or n > 32 { return 81; } },
        Result::Err(e) => { if e != -11 { return 1000 - e; } },
    }
    let mut b: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut b, new GetrandomFlags {nonblock:true, random:false, insecure:true}) {
        Result::Ok(n) => { if n < 0 or n > 32 { return 82; } },
        Result::Err(e) => { if e != -11 and e != -22 { return 1000 - e; } },
    }
    return 0
}
"#;
        let tier = OptTier::O0;
        let root = temp_root("valid-flags");
        let stats = run_injector(source, tier, &root, &["--count-only"]);
        assert!(stats.contains("\"calls\": {\"getrandom\": 2}"), "{stats}");
        assert!(stats.contains("\"injected\": {\"getrandom\": 0}"), "{stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Deterministic simulation of a kernel without GRND_INSECURE: the
    /// injector makes the first call (flags = 4) return -EINVAL without
    /// executing it, and the facade must publish Err(-22) with the buffer
    /// untouched — EINVAL completes before any copy under the documented
    /// kernel assumptions. The second call (flags = 5) runs against the
    /// real kernel and accepts success, -EAGAIN or the documented -EINVAL,
    /// so the test does not depend on the running kernel's version.
    #[test]
    fn unsupported_insecure_einval_is_propagated() {
        let source = r#"
fn main() -> int {
    let mut a: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut a, new GetrandomFlags {nonblock:false, random:false, insecure:true}) {
        Result::Ok(_) => return 91,
        Result::Err(e) => {
            if e != -22 { return 1000 - e; }
            for i in 0..32 { if a[i] != u8(170) { return 92; } }
        }
    }
    let mut b: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut b, new GetrandomFlags {nonblock:true, random:false, insecure:true}) {
        Result::Ok(n) => { if n < 0 or n > 32 { return 93; } },
        Result::Err(e) => { if e != -11 and e != -22 { return 1000 - e; } },
    }
    return 0
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("old-kernel-{tier:?}"));
            let stats = run_injector(source, tier, &root, &["--return-n=-22"]);
            assert!(stats.contains("\"calls\": {\"getrandom\": 2}"), "{tier:?}: {stats}");
            assert!(stats.contains("\"injected\": {\"getrandom\": 1}"), "{tier:?}: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Kernel-side flag validation is pinned without assuming kernel
    /// capabilities. Unknown or conflicting bits (8, 256, 6, 7) must fail
    /// with EINVAL on every kernel. The valid set is probed
    /// capability-aware: success, EAGAIN for the NONBLOCK members when the
    /// source is not ready, and EINVAL for the GRND_INSECURE members (4, 5)
    /// on kernels without the flag (Linux older than 5.6, unless
    /// backported) are all accepted outcomes; anything else fails, so
    /// unexpected errors are not masked. `flags = 0` is deliberately not
    /// probed: without an initialized CRNG it would block the test
    /// indefinitely — blocking waits are the facade's documented behavior,
    /// not a probe assertion. The structure also stays green under a
    /// test-only seccomp filter that simulates an unsupported
    /// GRND_INSECURE (EINVAL for bit 4).
    #[test]
    fn kernel_rejects_unknown_and_conflicting_grnd_bits() {
        let probe = r#"
import ctypes, ctypes.util, sys
libc = ctypes.CDLL(ctypes.util.find_library('c'), use_errno=True)
libc.syscall.restype = ctypes.c_long
buf = ctypes.create_string_buffer(16)
# Universal rejections: unknown GRND bits and the conflicting pair.
for flags in (8, 256, 6, 7):
    ctypes.set_errno(0)
    r = libc.syscall(318, buf, 16, flags)
    if r != -1 or ctypes.get_errno() != 22:
        sys.stderr.write('invalid flags %d -> %s errno %s\n' % (flags, r, ctypes.get_errno()))
        sys.exit(1)
# Capability-aware valid set: no flags=0 here (it can block forever
# without an initialized CRNG); GRND_NONBLOCK members never block, and
# GRND_INSECURE never waits for the CRNG on kernels that have it.
for flags in (1, 4, 5):
    ctypes.set_errno(0)
    r = libc.syscall(318, buf, 16, flags)
    err = ctypes.get_errno()
    if r == 16:
        continue
    if r == -1 and err == 11 and flags in (1, 5):
        continue  # NONBLOCK: source not ready in this environment
    if r == -1 and err == 22 and flags in (4, 5):
        continue  # GRND_INSECURE unsupported on this kernel (documented)
    sys.stderr.write('unexpected flags %d -> %s errno %s\n' % (flags, r, err))
    sys.exit(2)
sys.exit(0)
"#;
        let output = Command::new("python3").arg("-c").arg(probe).output().unwrap();
        assert_eq!(
            output.status.code(), Some(0),
            "stdout={:?} stderr={}", output.stdout, String::from_utf8_lossy(&output.stderr));
    }

    /// Locally rejected flags never reach the kernel, and the empty slice
    /// returns Ok(0) without a syscall: under `--count-only` the tracer
    /// counts zero getrandom syscalls while the program still observes the
    /// local -EINVAL for both conflicting combinations (6 and 7), which
    /// distinguishes the wrapper's own validation from a kernel rejection.
    /// The oversized-count guard above INT_MAX cannot be forced natively
    /// (zero-length arrays are E0107; a >2 GiB slice is not constructible),
    /// so it is covered by the wrapper code and raw-SIR verification only.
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
        }
    }
    let mut c: [u8;32] = [u8(170);32]
    match std.os.getrandom(&mut c, new GetrandomFlags {nonblock:true, random:true, insecure:true}) {
        Result::Ok(_) => return 65,
        Result::Err(e) => {
            if e != -22 { return 1000 - e; }
            for i in 0..32 { if c[i] != u8(170) { return 66; } }
        }
    }
    let mut z: [u8;4] = [u8(170);4]
    let mut v: &mut [u8] = &mut z
    let mut empty = v.slice(0,0)
    match std.os.getrandom(&mut empty, new GetrandomFlags {nonblock:false, random:false, insecure:false}) {
        Result::Ok(n) => { if n != 0 { return 63; } },
        Result::Err(_) => return 64,
    }
    return 0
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

#[path = "support/spawn.rs"]
mod spawn;
