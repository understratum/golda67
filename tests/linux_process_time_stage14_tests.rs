//! Stage-14: process/time/signal-set wrappers, openat2, readahead,
//! pidfd_getfd and the std.mem futex_waitv/futex_wake primitives.
//!
//! Coverage: facade arity/type rejections (E0113/E0100), catalog
//! exports, the non-Linux target gate (E0902), then natural O0-O3
//! execution of every new wrapper with closed-domain negatives via
//! exit codes. EINTR/errno injection and native futex evidence follow
//! in the fault module below. Synthetic values never stand in for
//! kernel safety proofs: every syscall result surfaces unchanged.

use golda::cpu::CpuFeatures;
use golda::diag::Diagnostic;
use golda::ast::{OptTier, TargetOs};

/// Compile `source` for `target` at `tier`.
fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, Diagnostic> {
    golda::compile_source_with_options(source, target, CpuFeatures::baseline(), tier, None)
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::Ordering;
    let root = std::env::temp_dir().join(format!(
        "golda-stage14-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    root
}

/// Compile and run `source`, returning the process exit code.
fn run_code(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
    use std::os::unix::fs::PermissionsExt;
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

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

// ---------------------------------------------------------------------------
// Facade, catalog and target-gate layers.
// ---------------------------------------------------------------------------

/// Every facade rejects at the type/arity layer before any codegen:
/// wrong argument counts are E0113, wrong argument types E0100.
#[test]
fn stage14_facade_rejections() {
    for (expression, needle) in [
        ("std.os.setpgid(0)", "E0113"),
        ("std.os.setpgid(true, 0)", "E0100"),
        ("std.os.setsid(0)", "E0113"),
        ("std.os.setpriority(0)", "E0113"),
        ("std.os.setrlimit(0, 0, 0)", "E0100"),
        ("std.os.readahead(0)", "E0113"),
        ("std.os.openat2(0)", "E0113"),
        ("std.os.pidfd_getfd(0)", "E0113"),
        ("std.os.utime(0, 0, 0)", "E0100"),
        ("std.os.utimes(0)", "E0113"),
        ("std.os.futimesat(0)", "E0113"),
        ("std.os.utimensat(0, [48])", "E0113"),
        ("std.os.run_at(0)", "E0113"),
        ("std.mem.futex_waitv(0, 0, 0)", "E0113"),
        ("std.mem.futex_wake(0, 0)", "E0113"),
    ] {
        let source = format!("fn main()->int {{ let result={expression}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

/// The catalog exposes every new std.os facade and the mangled resolver
/// finds its gld implementation.
#[test]
fn stage14_catalog_exports() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in [
        "run_at", "setpgid", "setsid", "setpriority", "setrlimit", "readahead",
        "openat2", "pidfd_getfd", "utime", "utimes", "futimesat", "utimensat",
    ] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}"
        );
    }
}

/// Type-valid programs (one per facade) are accepted on Linux and
/// rejected with E0902 on every non-Linux-x86-64 target before any
/// syscall layer is reachable.
#[test]
fn stage14_target_gate() {
    let programs = [
        "fn main()->int { let result=std.os.setpgid(0, 0)\nreturn 0 }",
        "fn main()->int { let result=std.os.setsid()\nreturn 0 }",
        "fn main()->int { let result=std.os.setpriority(PriorityWhich::Process, 0, 0)\nreturn 0 }",
        "fn main()->int { let result=std.os.setrlimit(RlimitKind::Nofile, 1024, 1024)\nreturn 0 }",
        "fn main()->int { let result=std.os.readahead(0, 0, 4096)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet result=std.os.openat2(-100, &p, 0, 0, 0)\nreturn 0 }",
        "fn main()->int { let result=std.os.pidfd_getfd(0, 1)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet result=std.os.utime(&p, 0, 0)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet result=std.os.utimes(&p, 0, 0, 0, 0)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet result=std.os.futimesat(-100, &p, 0, 0, 0, 0)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet result=std.os.utimensat(-100, &p, 0, 0, 0, 0, 0)\nreturn 0 }",
        "fn main()->int { let p:[u8;2]=[u8(120),u8(0)]\nlet a:[u8;4]=[u8(97),u8(0),u8(0),u8(0)]\nlet result=std.os.run_at(-100, &p, &a, 0, 1, 2)\nreturn 0 }",
    ];
    for source in programs {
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
                .unwrap_or_else(|| panic!("{target:?} accepted gate program"));
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Shared declarations.
// ---------------------------------------------------------------------------

/// Page-drop helper: every mapped-page program must release its owner
/// before returning (E0202 discipline), regardless of the verdict.
const CLEANUP_HELPER: &str = r#"
fn unmap_wrapper(mapping: MappedPages, status: &mut [int]) -> PageUnmapResult {
    return std.mem.unmap_pages(mapping, status)
}
fn cleanup_pages(mapping: MappedPages, status: &mut [int]) -> int {
    match unmap_wrapper(mapping, status) {
        PageUnmapResult::Unmapped => return 0,
        PageUnmapResult::Failed(recovered, errno) => return 1 + cleanup_pages(recovered, status),
    }
    return 0
}
"#;

/// Little-endian i64 decode against the raw kernel stat record.
fn le_word_helper() -> &'static str {
    r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off]) | (i64(b[off + 1]) << 8) | (i64(b[off + 2]) << 16) | (i64(b[off + 3]) << 24) | (i64(b[off + 4]) << 32) | (i64(b[off + 5]) << 40) | (i64(b[off + 6]) << 48) | (i64(b[off + 7]) << 56)
}
"#
}

// ---------------------------------------------------------------------------
// Natural O0-O3 roundtrips: kernel verdicts and read-backs.
// ---------------------------------------------------------------------------

/// setpgid/setsid surface the kernel's own verdict: success (0 / a new
/// session id) or exactly EPERM (-1) when the caller already leads a
/// group. Anything else is a contract break.
#[test]
fn setpgid_and_setsid_kernel_verdicts_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("proc-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    match std.os.setpgid(0, 0) { Err(e)=>{ if e == -1 { return 1 } return 2 }, Ok(v)=>{ if v != 0 { return 3 } } }
    return 0
}
"#,
            tier,
            &root,
            0,
        );
        run_expect(
            r#"
fn main() -> int {
    match std.os.setsid() { Err(e)=>{ if e == -1 { return 1 } return 2 }, Ok(v)=>{ if v < 0 { return 3 } } }
    return 0
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// setpriority/getpriority agree on the nice mapping: after setting
/// nice=5 for this process the facade reads back exactly5.
#[test]
fn setpriority_roundtrip_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("prio-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    match std.os.setpriority(PriorityWhich::Process, 0, 5) { Err(e)=>return 1, Ok(_)=>{} }
    match std.os.getpriority(PriorityWhich::Process, 0) { Err(e)=>return 2, Ok(n)=>{ if n != 5 { return 3 } } }
    return 0
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// setrlimit roundtrips the current Nofile record unchanged and a
/// soft>hard pair is rejected by the kernel with EINVAL (-22).
#[test]
fn setrlimit_roundtrip_and_einval_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("rlim-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    match std.os.getrlimit(RlimitKind::Nofile) {
        Err(e)=>{ return 10 },
        Ok(cur)=>{ match std.os.setrlimit(RlimitKind::Nofile, cur.cur, cur.max) { Err(e)=>{ return 1 }, Ok(_)=>{} } }
    }
    match std.os.setrlimit(RlimitKind::Nofile, 1000000, 1024) { Err(e)=>{ if e == -22 { return 0 } return 2 }, Ok(_)=>{ return 3 } }
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// readahead schedules without moving the file position (the following
/// sequential read still starts at0) and a negative fd is closed to
/// EINVAL before any syscall.
#[test]
fn readahead_roundtrip_and_domain_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("ahead-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    let ip:[u8;5]=[u8(97),u8(104),u8(46),u8(100),u8(48)]
    let f = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if f < 0 { return 10 }
    let data:[u8;8]=[u8(65),u8(66),u8(67),u8(68),u8(69),u8(70),u8(71),u8(72)]
    match std.os.write_some(f, &data, 0, 8) { Err(e)=>return 11, Ok(n)=>{ if n != 8 { return 12 } } }
    match std.os.close(f) { Err(e)=>return 13, Ok(_)=>{} }
    // readahead needs FMODE_READ: reopen read-only, schedule, verify the
    // descriptor still starts at zero after the schedule.
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    match std.os.readahead(r, 0, 8) { Err(e)=>return 15, Ok(v)=>{ if v != 0 { return 16 } } }
    match std.os.seek(r, 0, SeekOrigin::Start) { Err(e)=>return 17, Ok(p)=>{ if p != 0 { return 18 } } }
    let mut x:[u8;8]=[u8(0);8]
    match std.os.read_some(r, &mut x, 0, 8) { Err(e)=>return 19, Ok(n)=>{ if n != 8 { return 20 } } }
    if x[0] != 65 or x[7] != 72 { return 21 }
    match std.os.close(r) { Err(e)=>return 22, Ok(_)=>{} }
    match std.os.readahead(-1, 0, 4096) { Err(e)=>{ if e == -22 { return 0 } return 1 }, Ok(_)=>return 2 }
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// openat2 creates through the closed how-subset, every out-of-subset
/// word rejects locally with EINVAL, and a missing path surfaces the
/// kernel's ENOENT (-2).
#[test]
fn openat2_create_and_closed_domain_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("o2-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    let p:[u8;7]=[u8(111),u8(50),u8(46),u8(100),u8(97),u8(116),u8(48)]
    let fd = std.os.openat2(-100, &p, 65, 384, 0).unwrap_or(-1)
    if fd < 0 { return 10 }
    match std.os.close(fd) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.openat2(-100, &p, 18, 0, 0) { Err(e)=>{ if e != -22 { return 1 } }, Ok(_)=>return 2 }
    match std.os.openat2(-100, &p, 0, 512, 0) { Err(e)=>{ if e != -22 { return 3 } }, Ok(_)=>return 4 }
    match std.os.openat2(-100, &p, 0, 0, 256) { Err(e)=>{ if e != -22 { return 5 } }, Ok(_)=>return 6 }
    let q:[u8;12]=[u8(110),u8(111),u8(112),u8(101),u8(45),u8(109),u8(105),u8(115),u8(115),u8(105),u8(110),u8(103)]
    match std.os.openat2(-100, &q, 0, 0, 0) { Err(e)=>{ if e == -2 { return 0 } return 7 }, Ok(_)=>return 8 }
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// pidfd_getfd duplicates this process's own stdin through a fresh
/// pidfd (self-ptrace is permitted) and a negative pidfd is closed to
/// EINVAL before the syscall.
#[test]
fn pidfd_getfd_self_duplicate_and_domain_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("pfdg-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    let me = std.os.current_pid()
    let mut dupfd = -1
    match std.os.pidfd_open(me) {
        Err(e)=>{ return 10 },
        Ok(pf)=>{
            match std.os.pidfd_getfd(pf.value, 0) {
                Err(e)=>{ return 11 },
                Ok(fd)=>{ if fd < 0 { return 12 } dupfd = fd }
            }
            match std.os.close(dupfd) { Err(e)=>{ return 13 }, Ok(_)=>{} }
            match std.os.pidfd_close(pf) { Err(e)=>{ return 14 }, Ok(_)=>{} }
        }
    }
    match std.os.pidfd_getfd(-1, 0) { Err(e)=>{ if e == -22 { return 0 } return 1 }, Ok(_)=>return 2 }
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// utime writes whole-second stamps: the raw stat read-back shows both
/// seconds and zero nanoseconds; a missing path surfaces ENOENT.
#[test]
fn utime_set_and_stat_readback_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("utime-{tier:?}"));
        run_expect(
            &format!(
                "{helper}\n{body}",
                helper = le_word_helper(),
                body = r#"
fn main() -> int {
    let p:[u8;8]=[u8(117),u8(116),u8(46),u8(100),u8(97),u8(116),u8(49),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utime(&p, 1000000000, 1100000000) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    let mut rec:[u8;144]=[u8(0);144]
    match std.os.lstat_raw(&p, &mut rec) { Err(e)=>return 14, Ok(_)=>{} }
    if le_word(&rec, 72) != 1000000000 { return 15 }
    if le_word(&rec, 88) != 1100000000 { return 16 }
    if le_word(&rec, 80) != 0 { return 17 }
    if le_word(&rec, 96) != 0 { return 17 }
    let q:[u8;12]=[u8(110),u8(111),u8(112),u8(101),u8(45),u8(117),u8(116),u8(105),u8(109),u8(101),u8(50),u8(51)]
    match std.os.utime(&q, 0, 0) { Err(e)=>{ if e == -2 { return 0 } return 18 }, Ok(_)=>return 19 }
}
"#
            ),
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// utimes carries microseconds: stat shows the seconds and the
/// nanoseconds (usec*1000); a usec outside [0,999999] is rejected by
/// the kernel with EINVAL.
#[test]
fn utimes_microsecond_readback_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("utimes-{tier:?}"));
        run_expect(
            &format!(
                "{helper}\n{body}",
                helper = le_word_helper(),
                body = r#"
fn main() -> int {
    let p:[u8;9]=[u8(117),u8(116),u8(46),u8(100),u8(97),u8(116),u8(50),u8(48),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utimes(&p, 1000000000, 123456, 1100000000, 654321) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    let mut rec:[u8;144]=[u8(0);144]
    match std.os.lstat_raw(&p, &mut rec) { Err(e)=>return 14, Ok(_)=>{} }
    if le_word(&rec, 72) != 1000000000 { return 15 }
    if le_word(&rec, 80) != 123456000 { return 15 }
    if le_word(&rec, 88) != 1100000000 { return 16 }
    if le_word(&rec, 96) != 654321000 { return 16 }
    match std.os.utimes(&p, 1000000000, 1000000, 0, 0) { Err(e)=>{ if e == -22 { return 0 } return 17 }, Ok(_)=>return 18 }
}
"#,
            ),
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// futimesat resolves the path against AT_FDCWD and lands the same
/// microsecond stamps; a negative dirfd beyond -100 is closed to EINVAL
/// inside the helper before the syscall.
#[test]
fn futimesat_dirfd_relative_readback_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("futs-{tier:?}"));
        run_expect(
            &format!(
                "{helper}\n{body}",
                helper = le_word_helper(),
                body = r#"
fn main() -> int {
    let p:[u8;10]=[u8(102),u8(116),u8(46),u8(100),u8(97),u8(116),u8(49),u8(48),u8(48),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.futimesat(-100, &p, 1000000000, 1, 1100000000, 2) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    let mut rec:[u8;144]=[u8(0);144]
    match std.os.lstat_raw(&p, &mut rec) { Err(e)=>return 14, Ok(_)=>{} }
    if le_word(&rec, 72) != 1000000000 { return 15 }
    if le_word(&rec, 80) != 1000 { return 15 }
    if le_word(&rec, 88) != 1100000000 { return 16 }
    if le_word(&rec, 96) != 2000 { return 16 }
    match std.os.futimesat(-101, &p, 0, 0, 0, 0) { Err(e)=>{ if e == -22 { return 0 } return 17 }, Ok(_)=>return 18 }
}
"#,
            ),
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// utimensat lands nanosecond stamps (including UTIME_NOW=-1 /
/// UTIME_OMIT=-2 pass-through), keeps the closed AT flag subset, and
/// surfaces the kernel's nsec-domain EINVAL.
#[test]
fn utimensat_nanosecond_readback_and_flags_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("utms-{tier:?}"));
        run_expect(
            &format!(
                "{helper}\n{body}",
                helper = le_word_helper(),
                body = r#"
fn main() -> int {
    let p:[u8;11]=[u8(117),u8(116),u8(46),u8(100),u8(97),u8(116),u8(51),u8(48),u8(48),u8(48),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utimensat(-100, &p, 1000000000, 500, 1100000000, 600, 0) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    let mut rec:[u8;144]=[u8(0);144]
    match std.os.lstat_raw(&p, &mut rec) { Err(e)=>return 14, Ok(_)=>{} }
    if le_word(&rec, 72) != 1000000000 { return 15 }
    if le_word(&rec, 80) != 500 { return 15 }
    if le_word(&rec, 88) != 1100000000 { return 16 }
    if le_word(&rec, 96) != 600 { return 16 }
    // UTIME_NOW on atime, UTIME_OMIT on mtime: the raw -1/-2 words pass
    // through untouched; the verdict is the kernel's own — sentinel-capable
    // kernels return0, kernels rejecting the sentinels return EINVAL (-22).
    match std.os.utimensat(-100, &p, 0, -1, 0, -2, 0) { Err(e)=>{ if e != -22 { return 17 } }, Ok(v)=>{ if v != 0 { return 18 } } }
    // Closed AT subset: bit2 is outside {0,256,4096,4352}.
    match std.os.utimensat(-100, &p, 0, 0, 0, 0, 4) { Err(e)=>{ if e == -22 { return 0 } return 19 }, Ok(_)=>return 20 }
}
"#,
            ),
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// run_at execs /bin/true through execveat at AT_FDCWD and reports the
/// child's zero exit; a missing file surfaces the child's ENOENT and a
/// stdio word above the21-bit pack domain is rejected by the wrapper.
#[test]
fn run_at_execveat_status_and_errors_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("rata-{tier:?}"));
        run_expect(
            r#"
fn main() -> int {
    let path:[u8;9]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101)]
    let argv:[u8;2]=[u8(116),u8(0)]
    match std.os.run_at(-100, &path, &argv, 0, 1, 2) {
        Err(e)=>return 10,
        Ok(st)=>{ match st { ProcessStatus::Exited(c)=>{ if c == 0 { return 0 } return 11 }, ProcessStatus::Signaled(_)=>return 12 } }
    }
}
"#,
            tier,
            &root,
            0,
        );
        run_expect(
            r#"
fn main() -> int {
    let path:[u8;13]=[u8(47),u8(110),u8(111),u8(112),u8(101),u8(47),u8(100),u8(101),u8(97),u8(100),u8(98),u8(101),u8(101)]
    let argv:[u8;2]=[u8(116),u8(0)]
    match std.os.run_at(-100, &path, &argv, 0, 1, 2) {
        Err(e)=>{ if e == -2 { return 0 } return 1 },
        Ok(st)=>return 2
    }
}
"#,
            tier,
            &root,
            0,
        );
        run_expect(
            r#"
fn main() -> int {
    let path:[u8;9]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101)]
    let argv:[u8;2]=[u8(116),u8(0)]
    match std.os.run_at(-100, &path, &argv, 2097152, 1, 2) {
        Err(e)=>{ if e == -9 { return 0 } return 1 },
        Ok(st)=>return 2
    }
}
"#,
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// std.mem futex_waitv / futex_wake: native kernel verdicts.
// ---------------------------------------------------------------------------

/// The wait path is proven by real kernel results on a private u32
/// slot: a value mismatch returns -EAGAIN immediately, an expiring
/// deadline returns -ETIMEDOUT (the address was valid — an invalid
/// uaddr would be -EFAULT), wake with no waiters returns0 on the same
/// valid address, and every closed-domain word rejects with EINVAL
/// before the syscall.
#[test]
fn futex_waitv_wake_kernel_verdicts_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("futex-{tier:?}"));
        run_expect(
            &format!(
                "{helper}\n{body}",
                helper = CLEANUP_HELPER,
                body = r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let w = std.mem.futex_wake(m, 0, 1)
    let mismatch = std.mem.futex_waitv(m, 0, 1, -1)
    let timed = std.mem.futex_waitv(m, 0, 0, 30)
    let bad_off = std.mem.futex_waitv(m, 4096, 0, 0)
    let bad_align = std.mem.futex_waitv(m, 2, 0, 0)
    let bad_val = std.mem.futex_waitv(m, 0, 4294967296, 0)
    let bad_count = std.mem.futex_wake(m, 0, -1)
    let big_count = std.mem.futex_wake(m, 0, 2147483648)
    assert(cleanup_pages(m, &mut st) == 0)
    if w != 0 { return 1 }
    if mismatch != -11 { return 2 }
    if timed != -110 { return 3 }
    if bad_off != -22 { return 4 }
    if bad_align != -22 { return 5 }
    if bad_val != -22 { return 6 }
    if bad_count != -22 { return 7 }
    if big_count != -22 { return 8 }
    return 0
}
"#
            ),
            tier,
            &root,
            0,
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Fault injection: EINTR retry policy and local-reject discipline.
// ---------------------------------------------------------------------------

/// The first entry of each watched number is cancelled by
/// tests/support/linux_alloc_time_fault.py. The four timestamp helpers
/// and openat2 restart inside the host emitter (calls=2, injected=1),
/// while futex_waitv carries a deadline and must NOT restart
/// (calls=1): a substituted -EINTR surfaces to the caller as -4.
#[test]
fn injected_eintr_retry_and_no_restart_all_tiers() {
    use std::os::unix::fs::PermissionsExt;
    let cases: Vec<(&str, String, &str, &str, i32, Vec<&str>)> = vec![
        (
            "ts-openat2-eintr-retries",
            r#"
fn main() -> int {
    let p:[u8;7]=[u8(101),u8(105),u8(46),u8(100),u8(97),u8(116),u8(49)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utime(&p, 1000000000, 1100000000) { Err(e)=>return 12, Ok(_)=>{} }
    match std.os.utimes(&p, 1000000000, 1, 1100000000, 2) { Err(e)=>return 13, Ok(_)=>{} }
    match std.os.futimesat(-100, &p, 1000000000, 3, 1100000000, 4) { Err(e)=>return 14, Ok(_)=>{} }
    match std.os.utimensat(-100, &p, 1000000000, 5, 1100000000, 6, 0) { Err(e)=>return 15, Ok(_)=>{} }
    let q:[u8;6]=[u8(111),u8(50),u8(46),u8(100),u8(97),u8(116)]
    let fd = std.os.openat2(-100, &q, 65, 384, 0).unwrap_or(-1)
    if fd < 0 { return 16 }
    match std.os.close(fd) { Err(e)=>return 17, Ok(_)=>{} }
    return 0
}
"#
            .to_string(),
            "132,235,261,280,437",
            "eintr",
            0,
            vec![
                "\"132\": 2", "\"235\": 2", "\"261\": 2", "\"280\": 2", "\"437\": 2",
                "\"injected\": {\"132\": 1, \"235\": 1, \"261\": 1, \"280\": 1, \"437\": 1}",
            ],
        ),
        (
            "waitv-eintr-no-restart",
            format!(
                "{helper}\n{body}",
                helper = CLEANUP_HELPER,
                body = r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    // A substituted -EINTR surfaces immediately: the wait has a
    // deadline, so no restart is permitted (calls stays at1).
    let r = std.mem.futex_waitv(m, 0, 0, 5000)
    assert(cleanup_pages(m, &mut st) == 0)
    if r != -4 { return 1 }
    return 0
}
"#
            ),
            "449",
            "eintr",
            0,
            vec!["\"449\": 1", "\"injected\": {\"449\": 1}"],
        ),
    ];
    for (tag, source, watch, inject, expected_exit, needles) in cases {
        for tier in TIERS {
            let root = temp_root(&format!("{tag}-{tier:?}"));
            let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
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
            for needle in needles.iter().chain([format!("\"exit\": {expected_exit}").as_str()].iter()) {
                assert!(stats.contains(needle), "{tag} {tier:?}: {needle} missing in {stats}");
            }
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

/// Every stage-14 local reject runs under a count-only watch: the
/// watched numbers stay at zero, proving the facade or the helper
/// rejected the word before any kernel entry. setsid and setrlimit are
/// excluded: neither has a facade-rejectable input (their closed
/// domains are enums), so their syscall always issues.
#[test]
fn local_rejects_issue_no_syscall_all_tiers() {
    use std::os::unix::fs::PermissionsExt;
    let source = format!(
        "{helper}\n{body}",
        helper = CLEANUP_HELPER,
        body = r#"
fn main() -> int {
    // host-closed domains (no syscall)
    match std.os.setpgid(-1, 0) { Err(e)=>{ if e != -22 { return 1 } }, Ok(_)=>return 2 }
    match std.os.readahead(-1, 0, 4096) { Err(e)=>{ if e != -22 { return 3 } }, Ok(_)=>return 4 }
    match std.os.pidfd_getfd(-1, 0) { Err(e)=>{ if e != -22 { return 5 } }, Ok(_)=>return 6 }
    let big:[u8;4096]=[u8(97);4096]
    match std.os.utime(&big, 0, 0) { Err(e)=>{ if e != -36 { return 7 } }, Ok(_)=>return 8 }
    match std.os.utimes(&big, 0, 0, 0, 0) { Err(e)=>{ if e != -36 { return 9 } }, Ok(_)=>return 10 }
    match std.os.futimesat(-100, &big, 0, 0, 0, 0) { Err(e)=>{ if e != -36 { return 11 } }, Ok(_)=>return 12 }
    let p:[u8;2]=[u8(120),u8(49)]
    match std.os.utimensat(-100, &p, 0, 0, 0, 0, 4) { Err(e)=>{ if e != -22 { return 13 } }, Ok(_)=>return 14 }
    // facade-closed domains (no syscall)
    match std.os.setpriority(PriorityWhich::Process, -1, 0) { Err(e)=>{ if e != -22 { return 15 } }, Ok(_)=>return 16 }
    match std.os.openat2(-100, &p, 18, 0, 0) { Err(e)=>{ if e != -22 { return 17 } }, Ok(_)=>return 18 }
    let path:[u8;9]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101)]
    let argv:[u8;2]=[u8(116),u8(0)]
    match std.os.run_at(-100, &path, &argv, 2097152, 1, 2) { Err(e)=>{ if e != -9 { return 19 } }, Ok(_)=>return 20 }
    // mapped-slot futex domains (no syscall)
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let a = std.mem.futex_waitv(m, 4096, 0, 0)
    let b = std.mem.futex_wake(m, 0, -1)
    assert(cleanup_pages(m, &mut st) == 0)
    if a != -22 { return 21 }
    if b != -22 { return 22 }
    return 0
}
"#
    );
    let watch = "109,141,187,437,438,132,235,261,280,322,202,449";
    for tier in TIERS {
        let root = temp_root(&format!("noreject-{tier:?}"));
        let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("noreject {tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        let report = root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--watch")
            .arg(watch)
            .arg("--count-only")
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "noreject {tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr));
        let stats = std::fs::read_to_string(&report).unwrap();
        for nr in watch.split(',') {
            let needle = format!("\"{nr}\": 0");
            assert!(stats.contains(&needle), "noreject {tier:?}: {needle} missing in {stats}");
        }
        assert!(stats.contains("\"exit\": 0"), "noreject {tier:?}: {stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[path = "support/spawn.rs"]
mod spawn;
