#![forbid(unsafe_code)]
//! Stage 10: bounded Linux x86-64 file allocation, cache advice,
//! writeback control, advisory locking, descriptor-to-descriptor
//! transfer, clock resolution/relative sleep and nanosecond epoll wait
//! (`std.os.fallocate`, `fadvise64`, `sync_file_range`, `syncfs`,
//! `flock`, `sendfile`, `copy_file_range`, `clock_getres`,
//! `clock_nanosleep`, `epoll_pwait2`).
//!
//! Coverage: target gate (Linux x86-64 only), source-level type/arity
//! rejection, raw-SIR intrinsic contracts (arity, slice types/mutability,
//! target), native O0-O3 roundtrips for every operation including
//! short-count progress, local-reject precedence, and deterministic
//! ptrace injections of EINTR, short counts and ENOSYS. The
//! `epoll_pwait2` roundtrip accepts both outcomes of a version-dependent
//! syscall without requiring a specific kernel: a full pass (exit 0) or
//! the documented ENOSYS absence (exit 77); the injected run proves the
//! Err(-38) surfacing path on any kernel. No sleep polling is used:
//! `clock_nanosleep` is measured once against `clock_gettime`.

use golda::ast::{OptTier, TargetOs};
use std::os::unix::fs::PermissionsExt;

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering;
    let root = std::env::temp_dir().join(format!(
        "golda-stage10-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    root
}

/// Compile and run `source`, returning the process exit code.
fn run_code(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
    let artifact = compile(source, tier, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
    let exe = root.join(format!("exe-{tier:?}"));
    std::fs::write(&exe, artifact.bytes).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
    output.status.code().unwrap_or_else(|| {
        panic!("{tier:?}: killed by signal stdout={:?} stderr={:?}", output.stdout, output.stderr)
    })
}

fn run_expect(source: &str, tier: OptTier, root: &std::path::Path, expect: i32) {
    let code = run_code(source, tier, root);
    assert_eq!(code, expect, "{tier:?}: unexpected exit (stdout/stderr in program asserts)");
}

// ---------------------------------------------------------------------------
// Compile-time gates: target, types, arity.
// ---------------------------------------------------------------------------

/// Common declarations for the gate/arity/type sources.
fn preamble() -> String {
    r#"
let fd:int = 0
let flags = new FallocateFlags {keep_size:false,punch_hole:false,collapse_range:false,zero_range:false,insert_range:false}
let sfr = new SyncFileRangeFlags {wait_before:false,write:true,wait_after:false}
let fm = new FlockMode {shared:true,exclusive:false,unlock:false,nonblocking:false}
let h = new Epoll {value:0}
let mut out:[u8;12]=[u8(0);12]
let blocked:[Signal;1]=[Signal::Interrupt]
"#
    .to_string()
}

/// Every stage-10 wrapper carries both the facade guard and the Linux
/// host intrinsic gate, so every non-Linux-x86-64 target fails E0902.
#[test]
fn stage10_is_linux_x86_64_only() {
    let expressions = [
        "std.os.fallocate(fd, flags, 0, 4096)",
        "std.os.fadvise64(fd, 0, 4096, Fadvise::Normal)",
        "std.os.sync_file_range(fd, 0, 4096, sfr)",
        "std.os.syncfs(fd)",
        "std.os.flock(fd, fm)",
        "std.os.sendfile(fd, fd, 0, 4096)",
        "std.os.copy_file_range(fd, 0, fd, 0, 4096)",
        "std.os.clock_getres(Clock::Monotonic)",
        "std.os.clock_nanosleep(Clock::Monotonic, 1000)",
        "std.os.epoll_pwait2(h, &mut out, 0, &blocked)",
    ];
    for expression in expressions {
        let source = format!(
            "fn main()->int {{ {}\nlet result={expression}\nreturn 0 }}",
            preamble()
        );
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{expression}: {e:?}"));
        for target in [
            TargetOs::WindowsX86_64,
            TargetOs::BareMetalX86_64,
            TargetOs::LinuxAarch64,
            TargetOs::LinuxRiscv64,
        ] {
            let error = compile(&source, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted {expression}"));
            assert_eq!(error.code, "E0902", "{target:?} {expression}: {error:?}");
        }
    }
}

/// Wrong argument types surface as E0100, wrong arity as E0113 and a bare
/// enum variant as E0012 — all before any code is emitted.
#[test]
fn stage10_rejects_wrong_types_and_arity() {
    let cases = [
        ("std.os.fallocate(fd, 0, 0, 4096)", "E0100"),
        ("std.os.fallocate(fd, flags, 0)", "E0113"),
        ("std.os.fallocate(fd, flags, 0, 4096, 1)", "E0113"),
        ("std.os.fadvise64(fd, 0, 4096, Normal)", "E0012"),
        ("std.os.fadvise64(fd, 0, 4096)", "E0113"),
        ("std.os.sync_file_range(fd, 0, 4096)", "E0113"),
        ("std.os.sync_file_range(fd, 0, 4096, 3)", "E0100"),
        ("std.os.syncfs()", "E0113"),
        ("std.os.syncfs(fd, fd)", "E0113"),
        ("std.os.flock(fd)", "E0113"),
        ("std.os.flock(fd, 1)", "E0100"),
        ("std.os.sendfile(fd, fd, 0)", "E0113"),
        ("std.os.sendfile(fd, fd, 0, 4096, 1)", "E0113"),
        ("std.os.copy_file_range(fd, 0, fd, 0)", "E0113"),
        ("std.os.copy_file_range(fd, 0, fd, 0, 4096, 1)", "E0113"),
        ("std.os.clock_getres()", "E0113"),
        ("std.os.clock_getres(0)", "E0100"),
        ("std.os.clock_nanosleep(Clock::Monotonic)", "E0113"),
        ("std.os.clock_nanosleep(0, 1000)", "E0100"),
        ("std.os.epoll_pwait2(h, &mut out, 0)", "E0113"),
        ("std.os.epoll_pwait2(h, out, 0, &blocked)", "E0100"),
    ];
    for (expression, needle) in cases {
        let source = format!(
            "fn main()->int {{ {}\nlet result={expression}\nreturn 0 }}",
            preamble()
        );
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_stage10_and_types() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in [
        "fallocate",
        "fadvise64",
        "sync_file_range",
        "syncfs",
        "flock",
        "sendfile",
        "copy_file_range",
        "clock_getres",
        "clock_nanosleep",
        "epoll_pwait2",
    ] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}");
    }
    for ty in ["FallocateFlags", "Fadvise", "SyncFileRangeFlags", "FlockMode"] {
        assert!(os.exported_types.contains(&ty), "missing std.os.{ty}");
    }
    // Existing foundation stays exported.
    for name in ["getcwd_bytes", "uname_bytes", "getrandom", "clock_gettime"] {
        assert!(os.exported_fns.contains(&name), "lost std.os.{name}");
    }
}

/// Raw-SIR negative tests: arity and slice contracts are enforced by
/// verify_program (E0901), the target gate by verify_target (E0902).
mod raw_sir {
    use golda::{
        ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn,
    };

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn e(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
    fn ret() -> SirStmt { SirStmt::Return(Some(i(0))) }
    fn bind(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }

    fn p(types: Vec<Type>, body: Vec<SirStmt>) -> CompiledProgram {
        let locals = types
            .into_iter()
            .enumerate()
            .map(|(slot, ty)| {
                let size = ty.byte_size(&[]);
                LocalSlot {
                    name: format!("v{slot}"),
                    ty,
                    qword_count: size.div_ceil(8).max(1),
                }
            })
            .collect();
        CompiledProgram {
            funcs: vec![SirFunc {
                name: "main".into(),
                params: vec![],
                ret_ty: Type::int(),
                is_pure: false,
                is_async: false,
                locals,
                body,
                span: Span::new(0, 0),
            }],
            strings: vec!["s".into()],
            structs: vec![],
            enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    fn u8_slice(mutable: bool) -> Type {
        Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostFallocate, vec![i(0), i(0), i(0)]),
            (StdFn::HostFallocate, vec![i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::HostCopyFileRange, vec![i(0), i(0), i(0), i(0)]),
            (StdFn::HostEpollPwait2, vec![i(0), i(0), i(0)]),
            (StdFn::HostClockSleep, vec![i(0)]),
            (StdFn::HostSyncfs, vec![]),
            (StdFn::HostSyncfs, vec![i(0), i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn slice_arguments_require_checked_mutable_u8_buffers() {
        // clock_getres and epoll_pwait2 publish kernel output into their
        // buffer: an int, a str or an immutable slice is rejected.
        for func in [StdFn::HostClockRes, StdFn::HostEpollPwait2] {
            let tail: Vec<SirExpr> = match func {
                StdFn::HostClockRes => vec![],
                _ => vec![i(0), i(0)],
            };
            for bad in [i(0), SirExpr::StrId(0)] {
                let mut args = vec![i(0), bad.clone()];
                args.extend(tail.clone());
                let program = p(vec![], vec![e(c(func, args)), ret()]);
                let error = verify_program(&program).expect_err("bad buffer accepted");
                assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            }
            let mut program = p(vec![u8_slice(false)], vec![e(c(func, vec![i(0), v(0)])), ret()]);
            program.funcs[0].params.push(("s".into(), u8_slice(false), 0));
            let error = verify_program(&program).expect_err("immutable slice accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
        }
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        let mut program = p(vec![], vec![e(c(StdFn::HostFlock, vec![i(0), i(0)])), ret()]);
        verify_program(&program).expect("linux program must verify");
        verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
        for target in [
            TargetOs::WindowsX86_64,
            TargetOs::BareMetalX86_64,
            TargetOs::LinuxAarch64,
            TargetOs::LinuxRiscv64,
        ] {
            let error = verify_target(&program, target).expect_err("non-linux host accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        program = p(vec![], vec![e(c(StdFn::HostClockSleep, vec![i(0), i(0)])), ret()]);
        verify_program(&program).expect("linux program must verify");
        for target in [TargetOs::WindowsX86_64, TargetOs::LinuxAarch64] {
            let error = verify_target(&program, target).expect_err("experimental abi accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
    }
// Raw-SIR lifetime/alias/frozen wiring for the Stage-10 host calls whose
// buffers receive kernel output: a buffer whose object is frozen by a live
// shared view is rejected, and the fresh-slice controls must still verify.
fn array_u8_local(name: &str) -> LocalSlot {
    LocalSlot {
        name: name.into(),
        ty: Type::Array(Box::new(Type::BitInt { signed: false, bits: 8 }), 16),
        qword_count: 2,
    }
}

fn frozen_clock_res_program(keep_alive: bool) -> CompiledProgram {
    let mut body = vec![
        bind(0, SirExpr::ArrayRepeat { slot: 0, val: Box::new(i(0)), len: 16 }),
        bind(1, c(StdFn::SliceFromArray, vec![v(0), i(16)])),
    ];
    if keep_alive {
        body.push(bind(2, c(StdFn::BytesAsStr, vec![v(1)])));
    }
    body.push(e(c(StdFn::HostClockRes, vec![i(1), v(1)])));
    if keep_alive {
        // The str view stays live across the call, freezing the object.
        body.push(e(c(StdFn::BlackBox, vec![v(2)])));
    }
    body.push(ret());
    let mut program = p(vec![], body);
    program.funcs[0].locals = vec![
        array_u8_local("backing"),
        LocalSlot { name: "view".into(), ty: u8_slice(true), qword_count: 2 },
    ];
    if keep_alive {
        program.funcs[0].locals.push(LocalSlot { name: "frozen_view".into(), ty: Type::Str, qword_count: 2 });
    }
    program
}

fn frozen_pwait2_program(keep_alive: bool) -> CompiledProgram {
    let mut body = vec![
        bind(0, SirExpr::ArrayRepeat { slot: 0, val: Box::new(i(0)), len: 16 }),
        bind(1, c(StdFn::SliceFromArray, vec![v(0), i(16)])),
    ];
    if keep_alive {
        body.push(bind(2, c(StdFn::BytesAsStr, vec![v(1)])));
    }
    // The signal mask is an input the kernel only reads; it may share the
    // frozen object. The output buffer at args[1] may not.
    body.push(e(c(StdFn::HostEpollPwait2, vec![i(0), v(1), i(0), v(1)])));
    if keep_alive {
        body.push(e(c(StdFn::BlackBox, vec![v(2)])));
    }
    body.push(ret());
    let mut program = p(vec![], body);
    program.funcs[0].locals = vec![
        array_u8_local("backing"),
        LocalSlot { name: "view".into(), ty: u8_slice(true), qword_count: 2 },
    ];
    if keep_alive {
        program.funcs[0].locals.push(LocalSlot { name: "frozen_view".into(), ty: Type::Str, qword_count: 2 });
    }
    program
}

#[test]
fn host_clock_res_rejects_a_buffer_frozen_by_a_live_shared_view() {
    let good = frozen_clock_res_program(false);
    verify_program(&good).expect("fresh buffer must verify");
    let bad = frozen_clock_res_program(true);
    let error = verify_program(&bad).expect_err("frozen buffer accepted");
    assert_eq!(error.code, "E0901", "{error:?}");
    assert!(format!("{error:?}").contains("frozen"), "{error:?}");
}

#[test]
fn host_epoll_pwait2_rejects_a_buffer_frozen_by_a_live_shared_view() {
    let good = frozen_pwait2_program(false);
    verify_program(&good).expect("fresh pwait2 buffer must verify");
    let bad = frozen_pwait2_program(true);
    let error = verify_program(&bad).expect_err("frozen pwait2 buffer accepted");
    assert_eq!(error.code, "E0901", "{error:?}");
    assert!(format!("{error:?}").contains("frozen"), "{error:?}");
}
}

// ---------------------------------------------------------------------------
// Native roundtrips (O0-O3).
// ---------------------------------------------------------------------------

/// memfd allocation suite: default growth, KEEP_SIZE, punch-hole reads
/// back zeros (local rejection cases live in the count-only test).
#[test]
fn fallocate_suite_all_tiers() {
    let source = r#"
fn main() -> int {
    let name:[u8;3]=[u8(97),u8(108),u8(108)]
    let m = std.os.memfd_open(&name).unwrap_or(new MemFile {value:-1})
    if m.value < 0 { return 10 }
    let mut data:[u8;4096]=[u8(170);4096]
    match std.os.memfd_write(m, &data, 0, 4096) { Err(e)=>return 11, Ok(n)=>{ if n != 4096 { return 12 } } }
    let plain = new FallocateFlags {keep_size:false,punch_hole:false,collapse_range:false,zero_range:false,insert_range:false}
    match std.os.fallocate(m.value, plain, 8192, 4096) { Err(e)=>return 13, Ok(n)=>{ if n != 0 { return 14 } } }
    let size = std.os.seek(m.value, 0, SeekOrigin::End).unwrap_or(-1)
    if size != 12288 { return 15 }
    let punch = new FallocateFlags {keep_size:true,punch_hole:true,collapse_range:false,zero_range:false,insert_range:false}
    match std.os.fallocate(m.value, punch, 0, 4096) { Err(e)=>return 16, Ok(_)=>{} }
    std.os.seek(m.value, 0, SeekOrigin::Start).unwrap_or(-1)
    let mut got:[u8;4]=[u8(9);4]
    match std.os.memfd_read(m, &mut got, 0, 4) { Err(e)=>return 17, Ok(n)=>{ if n != 4 { return 18 } } }
    if got[0] != 0 or got[1] != 0 or got[2] != 0 or got[3] != 0 { return 19 }
    let keep = new FallocateFlags {keep_size:true,punch_hole:false,collapse_range:false,zero_range:false,insert_range:false}
    match std.os.fallocate(m.value, keep, 16384, 1024) { Err(e)=>return 20, Ok(_)=>{} }
    let size2 = std.os.seek(m.value, 0, SeekOrigin::End).unwrap_or(-1)
    if size2 != 12288 { return 21 }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("falloc-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Regular-file suite: fadvise (all six closed advices), sync_file_range,
/// syncfs, flock conflict/nonblocking/local-mode rules, sendfile and
/// copy_file_range full/short progress with content verification.
#[test]
fn locking_transfer_and_sync_all_tiers() {
    let sources = [r#"
fn main() -> int {
    let sp:[u8;7]=[u8(115),u8(114),u8(99),u8(46),u8(100),u8(97),u8(116)]
    let sfd = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if sfd < 0 { return 10 }
    // fadvise: all six closed advices succeed on a regular file.
    match std.os.fadvise64(sfd, 0, 256, Fadvise::Normal) { Err(e)=>return 13, Ok(n)=>{ if n != 0 { return 14 } } }
    match std.os.fadvise64(sfd, 0, 256, Fadvise::Random) { Err(e)=>return 15, Ok(_)=>{} }
    match std.os.fadvise64(sfd, 0, 256, Fadvise::Sequential) { Err(e)=>return 16, Ok(_)=>{} }
    match std.os.fadvise64(sfd, 0, 256, Fadvise::WillNeed) { Err(e)=>return 17, Ok(_)=>{} }
    match std.os.fadvise64(sfd, 0, 256, Fadvise::DontNeed) { Err(e)=>return 18, Ok(_)=>{} }
    match std.os.fadvise64(sfd, 0, 256, Fadvise::NoReuse) { Err(e)=>return 19, Ok(_)=>{} }
    match std.os.fadvise64(sfd, -1, 256, Fadvise::Normal) { Err(e)=>{ if e != -22 { return 20 } }, Ok(_)=>return 21 }
    // sync_file_range and syncfs need a writable descriptor.
    let sw = new SyncFileRangeFlags {wait_before:true,write:true,wait_after:true}
    match std.os.sync_file_range(sfd, 0, 256, sw) { Err(e)=>return 22, Ok(n)=>{ if n != 0 { return 23 } } }
    let none = new SyncFileRangeFlags {wait_before:false,write:false,wait_after:false}
    match std.os.sync_file_range(sfd, 0, 256, none) { Err(e)=>{ if e != -22 { return 24 } }, Ok(_)=>return 25 }
    match std.os.sync_file_range(sfd, -1, 256, sw) { Err(e)=>{ if e != -22 { return 26 } }, Ok(_)=>return 27 }
    match std.os.syncfs(sfd) { Err(e)=>return 28, Ok(n)=>{ if n != 0 { return 29 } } }
    match std.os.syncfs(-1) { Err(e)=>{ if e != -9 { return 30 } }, Ok(_)=>return 31 }
    return 0
}
"#, r#"fn main() -> int {
    let sp:[u8;7]=[u8(115),u8(114),u8(99),u8(46),u8(100),u8(97),u8(116)]
    let sfd = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if sfd < 0 { return 10 }
    let o1 = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    let o2 = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if o1 < 0 or o2 < 0 { return 32 }
    let exnb = new FlockMode {shared:false,exclusive:true,unlock:false,nonblocking:true}
    let un = new FlockMode {shared:false,exclusive:false,unlock:true,nonblocking:true}
    match std.os.flock(o1, exnb) { Err(e)=>return 33, Ok(_)=>{} }
    match std.os.flock(o2, exnb) { Err(e)=>{ if e != -11 { return 34 } }, Ok(_)=>return 35 }
    match std.os.flock(o1, un) { Err(e)=>return 36, Ok(_)=>{} }
    match std.os.flock(o2, exnb) { Err(e)=>return 37, Ok(_)=>{} }
    match std.os.flock(o1, exnb) { Err(e)=>{ if e != -11 { return 38 } }, Ok(_)=>return 39 }
    match std.os.flock(o2, un) { Err(e)=>return 40, Ok(_)=>{} }
    let empty = new FlockMode {shared:false,exclusive:false,unlock:false,nonblocking:false}
    match std.os.flock(o1, empty) { Err(e)=>{ if e != -22 { return 41 } }, Ok(_)=>return 42 }
    let both = new FlockMode {shared:true,exclusive:true,unlock:false,nonblocking:false}
    match std.os.flock(o1, both) { Err(e)=>{ if e != -22 { return 43 } }, Ok(_)=>return 44 }
    match std.os.flock(-1, exnb) { Err(e)=>{ if e != -9 { return 45 } }, Ok(_)=>return 46 }
    return 0
}
"#, r#"
fn check256(got: &[u8], want: &[u8]) -> int {
    let mut i = 0
    while i < 256 {
        if got[i & 255] != want[i & 255] { return 1 }
        i = i + 1
    }
    return 0
}
fn main() -> int {
    let sp:[u8;7]=[u8(115),u8(114),u8(99),u8(46),u8(100),u8(97),u8(116)]
    let sfd = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if sfd < 0 { return 10 }
    let mut pat:[u8;256]=[u8(0);256]
    let mut i = 0
    while i < 256 { pat[i & 255] = u8(i); i = i + 1 }
    match std.os.write_some(sfd, &pat, 0, 256) { Err(e)=>return 11, Ok(n)=>{ if n != 256 { return 12 } } }
    // Read side for transfers.
    let rfd = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if rfd < 0 { return 47 }
    // sendfile: full copy, then a short copy from an offset past EOF.
    let sndp:[u8;7]=[u8(115),u8(110),u8(100),u8(46),u8(100),u8(97),u8(116)]
    let snd = std.os.create_new_bytes(&sndp).unwrap_or(-1)
    if snd < 0 { return 48 }
    match std.os.sendfile(snd, rfd, 0, 256) { Err(e)=>return 49, Ok(n)=>{ if n != 256 { return 50 } } }
    match std.os.close(snd) { Err(e)=>return 51, Ok(_)=>{} }
    let sndr = std.os.open_bytes(&sndp, OpenMode::ReadOnly).unwrap_or(-1)
    if sndr < 0 { return 52 }
    let mut got:[u8;256]=[u8(0);256]
    match std.os.read_some(sndr, &mut got, 0, 256) { Err(e)=>return 53, Ok(n)=>{ if n != 256 { return 54 } } }
    if check256(&got, &pat) != 0 { return 55 }
    match std.os.close(sndr) { Err(e)=>return 56, Ok(_)=>{} }
    let snd2p:[u8;8]=[u8(115),u8(110),u8(100),u8(50),u8(46),u8(100),u8(97),u8(116)]
    let sn2 = std.os.create_new_bytes(&snd2p).unwrap_or(-1)
    if sn2 < 0 { return 57 }
    match std.os.sendfile(sn2, rfd, 1000, 50) { Err(e)=>return 58, Ok(n)=>{ if n != 0 { return 59 } } }
    match std.os.sendfile(sn2, rfd, -1, 50) { Err(e)=>{ if e != -22 { return 60 } }, Ok(_)=>return 61 }
    match std.os.sendfile(-1, rfd, 0, 50) { Err(e)=>{ if e != -9 { return 62 } }, Ok(_)=>return 63 }
    match std.os.close(sn2) { Err(e)=>return 64, Ok(_)=>{} }
    return 0
}
"#, r#"fn check256(got: &[u8], want: &[u8]) -> int {
    let mut i = 0
    while i < 256 {
        if got[i & 255] != want[i & 255] { return 1 }
        i = i + 1
    }
    return 0
}
fn main() -> int {
    let sp:[u8;7]=[u8(115),u8(114),u8(99),u8(46),u8(100),u8(97),u8(116)]
    let sfd = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if sfd < 0 { return 10 }
    let mut pat:[u8;256]=[u8(0);256]
    let mut i = 0
    while i < 256 { pat[i & 255] = u8(i); i = i + 1 }
    match std.os.write_some(sfd, &pat, 0, 256) { Err(e)=>return 11, Ok(n)=>{ if n != 256 { return 12 } } }
    let rfd = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if rfd < 0 { return 47 }
    // copy_file_range: full copy, short copy when count exceeds the rest
    // of the source, local rejects.
    let cpyp:[u8;7]=[u8(99),u8(112),u8(121),u8(46),u8(100),u8(97),u8(116)]
    let cpy = std.os.create_new_bytes(&cpyp).unwrap_or(-1)
    if cpy < 0 { return 65 }
    match std.os.copy_file_range(rfd, 0, cpy, 0, 256) { Err(e)=>return 66, Ok(n)=>{ if n != 256 { return 67 } } }
    match std.os.copy_file_range(rfd, 0, cpy, 0, 1000) { Err(e)=>return 68, Ok(n)=>{ if n != 256 { return 69 } } }
    match std.os.copy_file_range(rfd, -1, cpy, 0, 10) { Err(e)=>{ if e != -22 { return 70 } }, Ok(_)=>return 71 }
    match std.os.copy_file_range(-1, 0, cpy, 0, 10) { Err(e)=>{ if e != -9 { return 72 } }, Ok(_)=>return 73 }
    match std.os.close(cpy) { Err(e)=>return 74, Ok(_)=>{} }
    let cypr = std.os.open_bytes(&cpyp, OpenMode::ReadOnly).unwrap_or(-1)
    if cypr < 0 { return 75 }
    let mut got2:[u8;256]=[u8(0);256]
    match std.os.read_some(cypr, &mut got2, 0, 256) { Err(e)=>return 76, Ok(n)=>{ if n != 256 { return 77 } } }
    if check256(&got2, &pat) != 0 { return 78 }
    return 0
}
"#];
    for tier in TIERS {
        for (idx, source) in sources.iter().enumerate() {
            let root = temp_root(&format!("lock-{tier:?}-{idx}"));
            run_expect(source, tier, &root, 0);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

}

/// clock_getres reports a sub-second positive resolution for the closed
/// clock set; clock_nanosleep sleeps a relative interval once (measured
/// against clock_gettime, no polling) and rejects negative durations.
#[test]
fn clock_queries_and_sleep_all_tiers() {
    let source = r#"
fn main() -> int {
    match std.os.clock_getres(Clock::Monotonic) { Err(e)=>return 10, Ok(r)=>{
        if r.seconds != 0 { return 11 }
        if r.nanoseconds < 1 or r.nanoseconds >= 1000000000 { return 12 }
    } }
    match std.os.clock_getres(Clock::Realtime) { Err(e)=>return 13, Ok(r)=>{
        if r.seconds != 0 { return 14 }
        if r.nanoseconds < 1 or r.nanoseconds >= 1000000000 { return 15 }
    } }
    match std.os.clock_getres(Clock::Boottime) { Err(e)=>return 16, Ok(r)=>{
        if r.seconds != 0 { return 17 }
        if r.nanoseconds < 1 or r.nanoseconds >= 1000000000 { return 18 }
    } }
    let before = std.os.clock_gettime(Clock::Monotonic).unwrap_or(new Timespec {seconds:-1,nanoseconds:-1})
    match std.os.clock_nanosleep(Clock::Monotonic, 2000000) { Err(e)=>return 19, Ok(n)=>{ if n != 0 { return 20 } } }
    let after = std.os.clock_gettime(Clock::Monotonic).unwrap_or(new Timespec {seconds:-1,nanoseconds:-1})
    let elapsed = (after.seconds - before.seconds) * 1000000000 + (after.nanoseconds - before.nanoseconds)
    if elapsed < 1500000 { return 21 }
    match std.os.clock_nanosleep(Clock::Monotonic, -1) { Err(e)=>{ if e != -22 { return 22 } }, Ok(_)=>return 23 }
    match std.os.clock_nanosleep(Clock::Monotonic, 0) { Err(e)=>return 24, Ok(n)=>{ if n != 0 { return 25 } } }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("clock-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// sendfile position semantics (O0-O3): with a non-null private input
/// offset the input position never moves, while the seekable output
/// position advances by the number of bytes written (kernel behavior,
/// not wrapper bookkeeping). Content is checked against the private
/// offset, not the file position.
#[test]
fn sendfile_position_semantics_all_tiers() {
    let source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(112),u8(111),u8(115),u8(105),u8(46),u8(100),u8(97),u8(116)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let mut pat:[u8;16]=[u8(0);16]
    let mut i = 0
    while i < 16 { pat[i & 15] = u8(65 + i); i = i + 1 }
    match std.os.write_some(inf, &pat, 0, 16) { Err(e)=>return 11, Ok(n)=>{ if n != 16 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    // create_new_bytes opens write-only; transfers need a read handle.
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    let op:[u8;8]=[u8(112),u8(111),u8(115),u8(111),u8(46),u8(100),u8(97),u8(116)]
    let outf = std.os.create_new_bytes(&op).unwrap_or(-1)
    if outf < 0 { return 15 }
    // sendfile from private offset 4, count 8: writes at outf's position.
    match std.os.sendfile(outf, inr, 4, 8) { Err(e)=>return 16, Ok(n)=>{ if n != 8 { return 17 } } }
    // Input position untouched; output position advanced by n.
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 18, Ok(p)=>{ if p != 0 { return 19 } } }
    match std.os.seek(outf, 0, SeekOrigin::Current) { Err(e)=>return 20, Ok(p)=>{ if p != 8 { return 21 } } }
    match std.os.close(outf) { Err(e)=>return 22, Ok(_)=>{} }
    let opr = std.os.open_bytes(&op, OpenMode::ReadOnly).unwrap_or(-1)
    if opr < 0 { return 23 }
    let mut got:[u8;16]=[u8(0);16]
    match std.os.read_some(opr, &mut got, 0, 16) { Err(e)=>return 24, Ok(n)=>{ if n != 8 { return 25 } } }
    let mut j = 0
    while j < 8 { if got[j & 15] != pat[(j + 4) & 15] { return 26 } j = j + 1 }
    match std.os.close(opr) { Err(e)=>return 27, Ok(_)=>{} }
    match std.os.close(inr) { Err(e)=>return 28, Ok(_)=>{} }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("sndpos-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// copy_file_range position semantics (O0-O3): both offsets are private
/// non-null values, so neither file position moves — even when the
/// positions were deliberately advanced before the call. Content follows
/// the private offsets, not the positions.
#[test]
fn copy_file_range_position_semantics_all_tiers() {
    let source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(105),u8(110),u8(112),u8(50),u8(46),u8(100),u8(97),u8(116)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let pat:[u8;8]=[u8(70),u8(71),u8(72),u8(73),u8(74),u8(75),u8(76),u8(77)]
    match std.os.write_some(inf, &pat, 0, 8) { Err(e)=>return 11, Ok(n)=>{ if n != 8 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    match std.os.seek(inr, 4, SeekOrigin::Start) { Err(e)=>return 15, Ok(p)=>{ if p != 4 { return 16 } } }
    let cp:[u8;8]=[u8(99),u8(112),u8(121),u8(50),u8(46),u8(100),u8(97),u8(116)]
    let cpf = std.os.create_new_bytes(&cp).unwrap_or(-1)
    if cpf < 0 { return 17 }
    match std.os.seek(cpf, 3, SeekOrigin::Start) { Err(e)=>return 18, Ok(p)=>{ if p != 3 { return 19 } } }
    match std.os.copy_file_range(inr, 0, cpf, 0, 8) { Err(e)=>return 20, Ok(n)=>{ if n != 8 { return 21 } } }
    // Private offsets were consumed; both file positions stay put.
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 22, Ok(p)=>{ if p != 4 { return 23 } } }
    match std.os.seek(cpf, 0, SeekOrigin::Current) { Err(e)=>return 24, Ok(p)=>{ if p != 3 { return 25 } } }
    match std.os.close(cpf) { Err(e)=>return 26, Ok(_)=>{} }
    let cpr = std.os.open_bytes(&cp, OpenMode::ReadOnly).unwrap_or(-1)
    if cpr < 0 { return 27 }
    let mut got:[u8;8]=[u8(0);8]
    match std.os.read_some(cpr, &mut got, 0, 8) { Err(e)=>return 28, Ok(n)=>{ if n != 8 { return 29 } } }
    let mut k = 0
    while k < 8 { if got[k & 7] != pat[k & 7] { return 30 } k = k + 1 }
    match std.os.close(cpr) { Err(e)=>return 31, Ok(_)=>{} }
    match std.os.close(inr) { Err(e)=>return 32, Ok(_)=>{} }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("cpypos-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// sendfile SIGPIPE contract (O0-O3): sendfile has no MSG_NOSIGNAL-style
/// per-call option, so a write into a closed pipe follows the *child's*
/// SIGPIPE disposition. The disposition is arranged in the spawned image
/// (POSIX sh `trap`) so the test runner's own process-global signals are
/// never touched:
/// - default disposition: the child is terminated by SIGPIPE (13) before
///   any error can be returned;
/// - SIGPIPE ignored: the wrapper surfaces -EPIPE (exit 0 here).
fn sigpipe_transfer_source() -> &'static str {
    r#"
fn main() -> int {
    let sp:[u8;8]=[u8(115),u8(103),u8(112),u8(105),u8(46),u8(100),u8(97),u8(116)]
    let fd = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if fd < 0 { return 10 }
    let mut pat:[u8;8]=[u8(65);8]
    match std.os.write_some(fd, &pat, 0, 8) { Err(e)=>return 11, Ok(n)=>{ if n != 8 { return 12 } } }
    match std.os.close(fd) { Err(e)=>return 13, Ok(_)=>{} }
    let src = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if src < 0 { return 14 }
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.read_end < 0 or p.write_end < 0 { return 15 }
    // Closing the read end leaves a broken pipe as the sendfile output.
    match std.os.close(p.read_end) { Err(e)=>return 16, Ok(_)=>{} }
    match std.os.sendfile(p.write_end, src, 0, 8) {
        Err(e)=>{ if e == -32 { return 0 } return 20 },
        Ok(n)=>return 21,
    }
}
"#}

#[test]
fn sendfile_sigpipe_disposition_all_tiers() {
    let source = sigpipe_transfer_source();
    fn run_status(source: &str, tier: OptTier, root: &std::path::Path, ignore_sigpipe: bool) -> std::process::ExitStatus {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        // The Rust test runner inherits an ignored SIGPIPE, so both child
        // dispositions are set explicitly in the image that execs the exe:
        // `trap - PIPE` restores the default, `trap "" PIPE` ignores it.
        // Ignored signals survive exec; the runner's own disposition is
        // never modified.
        let script = if ignore_sigpipe {
            r#"trap "" PIPE; exec "$1""#
        } else {
            r#"trap - PIPE; exec "$1""#
        };
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(&exe)
            .current_dir(root)
            .output()
            .unwrap()
            .status
    }
    use std::os::unix::process::ExitStatusExt;
    for tier in TIERS {
        let root = temp_root(&format!("sigpipe-dfl-{tier:?}"));
        let status = run_status(source, tier, &root, false);
        assert_eq!(
            status.signal(),
            Some(13),
            "{tier:?}: default disposition must die of SIGPIPE (13), status={status:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
        let root = temp_root(&format!("sigpipe-ign-{tier:?}"));
        let status = run_status(source, tier, &root, true);
        assert!(
            status.success(),
            "{tier:?}: ignored SIGPIPE must surface -EPIPE as exit 0, status={status:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Blocked-then-unblocked SIGPIPE (O0-O3, wrapper level): SIGPIPE is
/// blocked in the tracee before exec (mask survives exec), sendfile runs
/// for real and returns -EPIPE while SIGPIPE stays *pending*; the moment
/// the mask is cleared the pending signal is delivered under SIG_DFL and
/// the process dies with signal 13. Blocking is per-thread and not final.
/// The runner's own disposition/mask is never touched — everything
/// happens inside the traced child via PTRACE_SETSIGMASK.
#[test]
fn sendfile_sigpipe_blocked_then_unblocked_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("sigpipe-blk-{tier:?}"));
        let artifact = compile(sigpipe_transfer_source(), tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let report = root.join(format!("report-{tier:?}.json"));
        let output = std::process::Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--sigpipe-block-unblock-after")
            .arg("40")
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        let stats = std::fs::read_to_string(&report).unwrap();
        // sendfile really ran and really returned -EPIPE ...
        assert!(stats.contains("\"saw_epipe\": true"), "{tier:?}: {stats}");
        assert!(stats.contains("\"unblocked\": true"), "{tier:?}: {stats}");
        // ... and the still-pending SIGPIPE killed the tracee once the
        // mask was cleared (waitstatus_to_exitcode encodes signal N as -N).
        assert!(stats.contains("\"exit\": -13"), "{tier:?}: {stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Caught-style SIGPIPE delivery (O0-O3, wrapper level): at the
/// signal-delivery stop the harness suppresses SIGPIPE exactly as a
/// caught handler that returns would (the tracee's disposition is never
/// modified), so sendfile's -EPIPE reaches the wrapper and the process
/// survives with exit 0. The real-handler kernel semantics are pinned
/// separately by `sendfile_sigpipe_caught_handler_returns`.
#[test]
fn sendfile_sigpipe_caught_delivery_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("sigpipe-catch-{tier:?}"));
        let artifact = compile(sigpipe_transfer_source(), tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let report = root.join(format!("report-{tier:?}.json"));
        let output = std::process::Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--watch")
            .arg("40")
            .arg("--count-only")
            .arg("--suppress-signal")
            .arg("13")
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        let stats = std::fs::read_to_string(&report).unwrap();
        assert!(stats.contains("\"suppressed\": 1"), "{tier:?}: {stats}");
        assert!(stats.contains("\"exit\": 0"), "{tier:?}: {stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Caught SIGPIPE whose handler returns — real kernel semantics in an
/// isolated forked child (own disposition; the runner's is untouched):
/// the handler for signal 13 runs and sendfile then surfaces errno 32.
/// Tier-independent on purpose: the caught case cannot involve a Golda
/// binary (static ET_EXEC without a loader, and the closed facade has no
/// disposition API), so the wrapper-level caught contract is covered by
/// `sendfile_sigpipe_caught_delivery_all_tiers` above.
#[test]
fn sendfile_sigpipe_caught_handler_returns() {
    let root = temp_root("sigpipe-caught-sem");
    let src = root.join("src.dat");
    std::fs::write(&src, b"abcdefgh").unwrap();
    let marker = root.join("caught.marker");
    let output = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_sendfile_sigpipe_caught.py"))
        .arg(&marker)
        .arg(&src)
        .current_dir(&root)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={:?} stderr={}",
        output.stdout,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "caught-13");
    std::fs::remove_dir_all(&root).unwrap();
}

/// External-write freshness (O0-O3): host calls publish kernel output into
/// buffers the optimizer must not treat as unchanged. clock_getres results
/// must be fresh kernel values (a stale zeroed buffer fails the >=1ns
/// bound), and epoll_pwait2 must expose the kernel's event write in the
/// caller's own buffer (a cached pre-call load would miss the new fd).
#[test]
fn host_external_writes_are_observed_fresh_all_tiers() {
    let source = r#"
fn main() -> int {
    match std.os.clock_getres(Clock::Monotonic) { Err(e)=>return 10, Ok(r)=>{ if r.seconds != 0 or r.nanoseconds < 1 { return 11 } } }
    match std.os.clock_getres(Clock::Realtime) { Err(e)=>return 12, Ok(r)=>{ if r.seconds != 0 or r.nanoseconds < 1 { return 13 } } }
    match std.os.clock_getres(Clock::Monotonic) { Err(e)=>return 14, Ok(r)=>{ if r.seconds != 0 or r.nanoseconds < 1 { return 15 } } }
    let ep = std.os.epoll_open().unwrap_or(new Epoll {value:-1})
    if ep.value < 0 { return 16 }
    let mut out:[u8;12]=[u8(0);12]
    let blocked:[Signal;1]=[Signal::Interrupt]
    match std.os.epoll_pwait2(ep, &mut out, 0, &blocked) {
        Err(e)=>{ if e == -38 { return 77 } return 0 - e },
        Ok(n)=>{ if n != 0 { return 17 } }
    }
    // Pre-call load of the event data field: still the zeroed buffer.
    let pre = std.os.epoll_event_at(&out, 1, 0).unwrap_or(new EpollEvent {fd:-1,mask:0})
    if pre.fd != 0 { return 18 }
    let ef = std.os.eventfd_open(EventFdMode::Counter, u32(0)).unwrap_or(new EventFd {value:-1})
    if ef.value < 0 { return 19 }
    let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
    match std.os.epoll_add(ep, ef.value, interest) { Err(e)=>return 0 - e, Ok(_)=>{} }
    match std.os.eventfd_write(ef, u64(1)) { Err(e)=>return 0 - e, Ok(_)=>{} }
    match std.os.epoll_pwait2(ep, &mut out, -1, &blocked) {
        Err(e)=>{ if e == -38 { return 77 } return 0 - e },
        Ok(n)=>{ if n != 1 { return 20 } }
    }
    // The post-call read must observe the kernel's write: fd == ef.value.
    // A stale pre-call value (0) fails here.
    let post = std.os.epoll_event_at(&out, 1, 0).unwrap_or(new EpollEvent {fd:-1,mask:0})
    if post.fd != ef.value { return 21 }
    match std.os.eventfd_read(ef) { Err(e)=>return 0 - e, Ok(n)=>{ if n != u64(1) { return 22 } } }
    match std.os.eventfd_close(ef) { Err(e)=>return 0 - e, Ok(_)=>{} }
    match std.os.epoll_close(ep) { Err(e)=>return 0 - e, Ok(_)=>{} }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("extwr-{tier:?}"));
        let code = run_code(source, tier, &root);
        assert!(code == 0 || code == 77, "{tier:?}: exit={code} (0=full pass, 77=ENOSYS absence)");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// epoll_pwait2 natural-kernel run: exit 0 means the kernel supports the
/// syscall and every assertion passed; exit 77 means the kernel returned
/// ENOSYS on the first call (documented version absence — accepted
/// without requiring any specific kernel version). Any other error is a
/// failure.
#[test]
fn epoll_pwait2_version_and_readiness_all_tiers() {
    let source = r#"
fn main() -> int {
    let ep = std.os.epoll_open().unwrap_or(new Epoll {value:-1})
    if ep.value < 0 { return 10 }
    let mut out:[u8;12]=[u8(0);12]
    let blocked:[Signal;1]=[Signal::Interrupt]
    match std.os.epoll_pwait2(ep, &mut out, 1000000, &blocked) {
        Err(e)=>{ if e == -38 { return 77 } return 0 - e },
        Ok(n)=>{ if n != 0 { return 20 } }
    }
    match std.os.epoll_pwait2(ep, &mut out, 0, &blocked) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 0 { return 21 } } }
    let ef = std.os.eventfd_open(EventFdMode::Counter, u32(0)).unwrap_or(new EventFd {value:-1})
    if ef.value < 0 { return 22 }
    match std.os.eventfd_write(ef, u64(1)) { Err(e)=>return 0 - e, Ok(_)=>{} }
    let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
    match std.os.epoll_add(ep, ef.value, interest) { Err(e)=>return 0 - e, Ok(_)=>{} }
    match std.os.epoll_pwait2(ep, &mut out, -1, &blocked) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 1 { return 23 } } }
    match std.os.epoll_pwait2(ep, &mut out, -2, &blocked) { Err(e)=>{ if e != -22 { return 24 } }, Ok(_)=>return 25 }
    let mut tiny:[u8;4]=[u8(0);4]
    match std.os.epoll_pwait2(ep, &mut tiny, 0, &blocked) { Err(e)=>{ if e != -22 { return 26 } }, Ok(_)=>return 27 }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("epoll2-{tier:?}"));
        let code = run_code(source, tier, &root);
        assert!(
            code == 0 || code == 77,
            "{tier:?}: exit={code} (0=full pass, 77=ENOSYS absence, anything else fails)");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Deterministic ptrace injections: EINTR, short counts, ENOSYS.
// ---------------------------------------------------------------------------

/// One substituted result per watched syscall. `calls == 1` alongside a
/// non-zero `injected` count proves the wrapper surfaced the value
/// without an automatic retry (a retry would show calls == 2).
#[test]
fn injected_eintr_short_and_enosys_all_tiers() {
    // (tag, source, --watch, --inject, expected exit, report needles)
    let cases: Vec<(&str, String, &str, &str, i32, Vec<&str>)> = vec![
        (
            "flock-eintr",
            r#"
fn main() -> int {
    let p:[u8;5]=[u8(102),u8(108),u8(111),u8(99),u8(107)]
    let fd = std.os.create_new_bytes(&p).unwrap_or(-1)
    if fd < 0 { return 10 }
    let m = new FlockMode {shared:false,exclusive:true,unlock:false,nonblocking:false}
    match std.os.flock(fd, m) { Err(e)=>return 0 - e, Ok(_)=>return 40 }
}
"#
            .to_string(),
            "73",
            "eintr",
            4,
            vec!["\"73\": 1", "\"injected\": {\"73\": 1}"],
        ),
        (
            "nanosleep-eintr",
            r#"
fn main() -> int {
    match std.os.clock_nanosleep(Clock::Monotonic, 50000000) { Err(e)=>return 0 - e, Ok(_)=>return 40 }
}
"#
            .to_string(),
            "230",
            "eintr",
            4,
            vec!["\"230\": 1", "\"injected\": {\"230\": 1}"],
        ),
        (
            "copy-short",
            r#"
fn main() -> int {
    let sp:[u8;3]=[u8(112),u8(99),u8(115)]
    let dp:[u8;3]=[u8(112),u8(100),u8(115)]
    let s = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if s < 0 { return 10 }
    let mut pat:[u8;100]=[u8(77);100]
    match std.os.write_some(s, &pat, 0, 100) { Err(e)=>return 11, Ok(n)=>{ if n != 100 { return 12 } } }
    match std.os.close(s) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let d = std.os.create_new_bytes(&dp).unwrap_or(-1)
    if d < 0 { return 15 }
    match std.os.copy_file_range(r, 0, d, 0, 100) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 5 { return 41 } return 0 } }
}
"#
            .to_string(),
            "326",
            "rax:5",
            0,
            vec!["\"326\": 1", "\"injected\": {\"326\": 1}"],
        ),
        (
            "copy-eintr",
            r#"
fn main() -> int {
    let sp:[u8;3]=[u8(112),u8(99),u8(50)]
    let dp:[u8;3]=[u8(112),u8(100),u8(50)]
    let s = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if s < 0 { return 10 }
    let mut pat:[u8;100]=[u8(77);100]
    match std.os.write_some(s, &pat, 0, 100) { Err(e)=>return 11, Ok(n)=>{ if n != 100 { return 12 } } }
    match std.os.close(s) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let d = std.os.create_new_bytes(&dp).unwrap_or(-1)
    if d < 0 { return 15 }
    match std.os.copy_file_range(r, 0, d, 0, 100) { Err(e)=>return 0 - e, Ok(_)=>return 40 }
}
"#
            .to_string(),
            "326",
            "eintr",
            4,
            vec!["\"326\": 1", "\"injected\": {\"326\": 1}"],
        ),
        (
            "sendfile-eintr",
            r#"
fn main() -> int {
    let sp:[u8;3]=[u8(115),u8(102),u8(105)]
    let dp:[u8;3]=[u8(115),u8(102),u8(111)]
    let s = std.os.create_new_bytes(&sp).unwrap_or(-1)
    if s < 0 { return 10 }
    let mut pat:[u8;100]=[u8(77);100]
    match std.os.write_some(s, &pat, 0, 100) { Err(e)=>return 11, Ok(n)=>{ if n != 100 { return 12 } } }
    match std.os.close(s) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&sp, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let d = std.os.create_new_bytes(&dp).unwrap_or(-1)
    if d < 0 { return 15 }
    match std.os.sendfile(d, r, 0, 100) { Err(e)=>return 0 - e, Ok(_)=>return 40 }
}
"#
            .to_string(),
            "40",
            "eintr",
            4,
            vec!["\"40\": 1", "\"injected\": {\"40\": 1}"],
        ),
        (
            "epoll2-enosys",
            r#"
fn main() -> int {
    let ep = std.os.epoll_open().unwrap_or(new Epoll {value:-1})
    if ep.value < 0 { return 10 }
    let mut out:[u8;12]=[u8(0);12]
    let blocked:[Signal;1]=[Signal::Interrupt]
    match std.os.epoll_pwait2(ep, &mut out, 0, &blocked) { Err(e)=>return 0 - e, Ok(_)=>return 40 }
}
"#
            .to_string(),
            "441",
            "rax:-38",
            38,
            vec!["\"441\": 1", "\"injected\": {\"441\": 1}"],
        ),
    ];
    for tier in TIERS {
        for (tag, source, watch, inject, expect, needles) in &cases {
            let root = temp_root(&format!("{tag}-{tier:?}"));
            let artifact = compile(source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tag} {tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = std::process::Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
                .arg("--watch")
                .arg(watch)
                .arg("--inject")
                .arg(inject)
                .arg(&report)
                .arg(&exe)
                .current_dir(&root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{tag} {tier:?}: harness stdout={:?} stderr={}",
                output.stdout,
                String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            let exit: i32 = stats
                .split("\"exit\": ")
                .nth(1)
                .and_then(|s| s.split([',', '}']).next())
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or_else(|| panic!("{tag} {tier:?}: no exit in {stats}"));
            assert_eq!(exit, *expect, "{tag} {tier:?}: {stats}");
            for needle in needles {
                assert!(stats.contains(needle), "{tag} {tier:?}: {needle} missing in {stats}");
            }
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

/// Count-only ptrace run: every argument below is rejected locally, so
/// none of the watched syscalls may even be entered.
#[test]
fn local_rejects_issue_no_syscall_all_tiers() {
    let source = r#"
fn main() -> int {
    let plain = new FallocateFlags {keep_size:false,punch_hole:false,collapse_range:false,zero_range:false,insert_range:false}
    match std.os.fallocate(-1, plain, 0, 4096) { Err(e)=>{ if e != -9 { return 50 } }, Ok(_)=>return 51 }
    let m = new FlockMode {shared:false,exclusive:false,unlock:false,nonblocking:false}
    match std.os.flock(-1, m) { Err(e)=>{ if e != -9 { return 52 } }, Ok(_)=>return 53 }
    match std.os.clock_nanosleep(Clock::Monotonic, -1) { Err(e)=>{ if e != -22 { return 54 } }, Ok(_)=>return 55 }
    match std.os.sendfile(-1, -1, 0, 10) { Err(e)=>{ if e != -9 { return 56 } }, Ok(_)=>return 57 }
    match std.os.fadvise64(-1, -1, 0, Fadvise::Normal) { Err(e)=>{ if e != -9 { return 58 } }, Ok(_)=>return 59 }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("count-{tier:?}"));
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        let report = root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--watch")
            .arg("285,73,230,40,221")
            .arg("--count-only")
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr));
        let stats = std::fs::read_to_string(&report).unwrap();
        for needle in [
            "\"285\": 0",
            "\"73\": 0",
            "\"230\": 0",
            "\"40\": 0",
            "\"221\": 0",
        ] {
            assert!(stats.contains(needle), "{tier:?}: {needle} missing in {stats}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[path = "support/spawn.rs"]
mod spawn;
