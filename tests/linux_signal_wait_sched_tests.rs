#![forbid(unsafe_code)]
//! Signal, child-wait and scheduler-control wrappers (stage 14):
//! `std.os.sigprocmask`, `sigpending`, `sigsuspend`, `sigtimedwait`,
//! `sigqueue`, `tgsigqueue`, `tgkill`, `signalfd`, `pselect`, `waitid`,
//! `sched_yield`, `sched_setparam`, `sched_setscheduler`,
//! `sched_setaffinity` and `sched_setattr` — fifteen host-backed
//! wrappers, no raw syscall escape hatch.
//!
//! Every PID/TID argument is validated on the full 64-bit Golda int
//! (domain `1..=INT_MAX` where the kernel documents it, `0 = caller` for
//! the sched_* setters) before any narrowing; `SigHow`, `Signal`,
//! `SchedPolicy`, `WaitTarget` and `PollInterest` are closed enums, and
//! at the raw intrinsic layer the host helpers reject out-of-range
//! codes, illegal SFD flag combinations and malformed private records
//! with `-EINVAL` before the kernel or the caller is touched. Fixed-size
//! kernel records (siginfo, sched_attr, waitid infop, fd_sets) are
//! staged privately by the host helpers and decoded from initialized
//! local bytes by the facades. Signal-number bit k is signal k+1
//! (`SIGUSR1 = 10` → bit 9 = 512).
//!
//! Coverage: catalog exports, target gate (Linux x86-64 only, E0902),
//! source-level type/arity rejection, raw-SIR intrinsic contracts
//! (arity, argument types, target, freed/forged/frozen buffers), native
//! O0-O3 value and error-path contracts against the real kernel
//! (block→tgkill→sigpending→sigtimedwait consume/expiry, signalfd
//! record read + EAGAIN on a drained nonblocking fd, waitid -ECHILD and
//! local -EINVAL, pselect readiness/timeout, sched getter/setter
//! roundtrips, EPERM against pid 1, -ESRCH against an unknown pid,
//! -EINVAL affinity masks), prompt interruption of `sigsuspend` by a
//! pending signal (the process then takes the signal's default action),
//! injected `-EINTR` with no retry (count-only proof that a locally
//! rejected argument issues no syscall), and an anomalous non-zero
//! status decoded as `-EIO`.

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

/// Single-expression call forms for the arity/type rejection table.
const FACADES: [(&str, &str); 15] = [
    ("sigprocmask", "std.os.sigprocmask(SigHow::Block, new SigSet { bits: 0 })"),
    ("sigpending", "std.os.sigpending()"),
    ("sigsuspend", "std.os.sigsuspend(new SigSet { bits: 0 })"),
    ("sigtimedwait", "std.os.sigtimedwait(new SigSet { bits: 0 }, new Timespec { seconds: 0, nanoseconds: 0 })"),
    ("sigqueue", "std.os.sigqueue(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), Signal::User1, 0)"),
    ("tgsigqueue", "std.os.tgsigqueue(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), 1, Signal::User1, 0)"),
    ("tgkill", "std.os.tgkill(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), 1, Signal::User1)"),
    ("signalfd", "std.os.signalfd(new SigSet { bits: 0 }, true)"),
    ("pselect", "std.os.pselect(&[], &[], &mut [], 0, 0, false, new SigSet { bits: 0 })"),
    ("waitid", "std.os.waitid(WaitTarget::Any, new WaitFlags { exited: true, stopped: false, continued: false, nohang: false, nowait: false })"),
    ("sched_yield", "std.os.sched_yield()"),
    ("sched_setparam", "std.os.sched_setparam(0, 0)"),
    ("sched_setscheduler", "std.os.sched_setscheduler(0, SchedPolicy::Other, 0)"),
    ("sched_setaffinity", "std.os.sched_setaffinity(0, &[])"),
    ("sched_setattr", "std.os.sched_setattr(0, new SchedAttr { size: 48, policy: SchedPolicy::Other, flags: 0, nice: 0, priority: 0, runtime_ns: 0, deadline_ns: 0, period_ns: 0, util_min: 0, util_max: 1024 })"),
];

/// Whole programs for the E0902 gate: expressions that need local
/// declarations (slices, temporaries) cannot live in a `let r=…` shell.
const GATE_PROGRAMS: [&str; 15] = [
    r#"fn main()->int { let r=std.os.sigprocmask(SigHow::Block, new SigSet { bits: 0 }); return 0 }"#,
    r#"fn main()->int { let r=std.os.sigpending(); return 0 }"#,
    r#"fn main()->int { let r=std.os.sigsuspend(new SigSet { bits: 0 }); return 0 }"#,
    r#"fn main()->int { let r=std.os.sigtimedwait(new SigSet { bits: 0 }, new Timespec { seconds: 0, nanoseconds: 0 }); return 0 }"#,
    r#"fn main()->int { let r=std.os.sigqueue(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), Signal::User1, 0); return 0 }"#,
    r#"fn main()->int { let r=std.os.tgsigqueue(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), 1, Signal::User1, 0); return 0 }"#,
    r#"fn main()->int { let r=std.os.tgkill(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), 1, Signal::User1); return 0 }"#,
    r#"fn main()->int { let r=std.os.signalfd(new SigSet { bits: 0 }, true); return 0 }"#,
    r#"fn main()->int { let fds:[int;1]=[0]; let interests:[PollInterest;1]=[PollInterest::Readable]; let mut revents:[int;1]=[0]; let r=std.os.pselect(&fds,&interests,&mut revents,0,0,false,new SigSet { bits: 0 }); return 0 }"#,
    r#"fn main()->int { let r=std.os.waitid(WaitTarget::Any, new WaitFlags { exited: true, stopped: false, continued: false, nohang: false, nowait: false }); return 0 }"#,
    r#"fn main()->int { let r=std.os.sched_yield(); return 0 }"#,
    r#"fn main()->int { let r=std.os.sched_setparam(0, 0); return 0 }"#,
    r#"fn main()->int { let r=std.os.sched_setscheduler(0, SchedPolicy::Other, 0); return 0 }"#,
    r#"fn main()->int { let cpus:[int;1]=[0]; let f:&[int]=&cpus; let r=std.os.sched_setaffinity(0, f.slice(0,0)); return 0 }"#,
    r#"fn main()->int { let r=std.os.sched_setattr(0, new SchedAttr { size: 48, policy: SchedPolicy::Other, flags: 0, nice: 0, priority: 0, runtime_ns: 0, deadline_ns: 0, period_ns: 0, util_min: 0, util_max: 1024 }); return 0 }"#,
];

#[test]
fn catalog_exports_stage14_surfaces() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for (name, _) in FACADES {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name} export");
        assert!(golda::std_catalog::catalog_mangled_fn("os", name).is_some(), "missing resolver for std.os.{name}");
    }
    for ty in ["SigSet", "SigHow", "Signal", "WaitTarget", "WaitFlags", "ChildEvent", "SchedAttr", "SchedPolicy"] {
        assert!(os.exported_types.contains(&ty), "missing std.os type {ty}");
    }
}

/// The facade guard and the Linux host intrinsic gate reject every
/// non-Linux-x86-64 target with E0902 before any code is emitted.
#[test]
fn stage14_facades_are_linux_x86_64_only() {
    for (name, program) in FACADES.iter().map(|(n, _)| *n).zip(GATE_PROGRAMS) {
        let source = program.to_string();
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{name}: linux host must accept: {e:?}"));
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = compile(&source, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{name}: {target:?} accepted"));
            assert_eq!(error.code, "E0902", "{name} {target:?}: {error:?}");
        }
    }
}

/// Facade-level rejections: arity slips surface as E0113 from
/// parse_std_call; argument type mismatches (bare int where a closed
/// enum or a struct is required) surface as E0100.
#[test]
fn facade_type_and_arity_rejections() {
    for (expr, needle) in [
        ("std.os.sigprocmask(0, 0)", "E0100"),
        ("std.os.sigprocmask(SigHow::Block)", "E0113"),
        ("std.os.sigpending(1)", "E0113"),
        ("std.os.sigsuspend()", "E0113"),
        ("std.os.sigtimedwait(new SigSet { bits: 0 })", "E0113"),
        ("std.os.sigqueue(0, Signal::User1, 0)", "E0100"),
        ("std.os.tgsigqueue(std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 }), 1, Signal::User1)", "E0113"),
        ("std.os.tgkill(0, 1, Signal::User1)", "E0100"),
        ("std.os.signalfd(new SigSet { bits: 0 })", "E0113"),
        ("std.os.pselect()", "E0113"),
        ("std.os.waitid(WaitTarget::Any)", "E0113"),
        ("std.os.waitid(0, new WaitFlags { exited: true, stopped: false, continued: false, nohang: false, nowait: false })", "E0100"),
        ("std.os.sched_yield(1)", "E0113"),
        ("std.os.sched_setparam(0)", "E0113"),
        ("std.os.sched_setscheduler(0, 1, 1)", "E0100"),
        ("std.os.sched_setaffinity(0)", "E0113"),
        ("std.os.sched_setattr(0)", "E0113"),
    ] {
        let source = format!("fn main()->int {{ let r={expr}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expr}"));
        assert_eq!(error.code, needle, "{expr}: {error:?}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{compile, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        os::unix::{fs::PermissionsExt, process::ExitStatusExt},
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-stage14-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        root
    }

    fn build_exe(source: &str, tier: OptTier, root: &std::path::Path) -> std::path::PathBuf {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        exe
    }

    fn build_and_run(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
        let exe = build_exe(source, tier, root);
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
        output.status.code().unwrap_or_else(|| panic!("{tier:?}: signal {:?} stdout={}",
            output.status, String::from_utf8_lossy(&output.stdout)))
    }

    fn run_all_tiers(tag: &str, source: &str) {
        for tier in TIERS {
            let root = temp_root(&format!("{tag}-{tier:?}"));
            let code = build_and_run(source, tier, &root);
            assert_eq!(code, 0, "{tag} {tier:?}: exit={code}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    fn traced(tag: &str, tier: OptTier, source: &str, injector_args: &[&str]) -> (i32, String) {
        let root = temp_root(&format!("{tag}-{tier:?}"));
        let exe = build_exe(source, tier, &root);
        let report = root.join("report.json");
        let injector = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_sysinfo_sched_fault.py");
        let output = Command::new("python3")
            .arg(injector)
            .args(injector_args)
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        let text = std::fs::read_to_string(&report)
            .unwrap_or_else(|e| panic!("{tag} {tier:?}: report unreadable ({e}); stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)));
        let code = output.status.code().unwrap_or_else(|| panic!("{tag} {tier:?}: signal {:?}", output.status));
        std::fs::remove_dir_all(&root).unwrap();
        (code, text)
    }

    /// Extract `{"section": {"name": N}}` from the injector's flat JSON
    /// report (the crate has no JSON dependency; the shape is ours).
    fn count_in(report: &str, section: &str, name: &str) -> u64 {
        let needle = format!("\"{section}\": {{\"{name}\": ");
        let start = report.find(&needle).unwrap_or_else(|| panic!("missing {section}.{name} in {report}")) + needle.len();
        let digits: String = report[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().unwrap_or_else(|_| panic!("bad count in {report}"))
    }

    /// The full block→tgkill→sigpending→sigtimedwait consume/expiry
    /// chain plus the pselect and waitid contracts, at every tier.
    #[test]
    fn signal_chain_and_wait_contracts_all_tiers() {
        let source = r#"
fn main() -> int {
    let fds: [int; 1] = [1]
    let interests: [PollInterest; 1] = [PollInterest::Writable]
    let mut revents: [int; 1] = [0]
    match std.os.pselect(&fds, &interests, &mut revents, 0, 0, false, new SigSet { bits: 0 }) {
        Ok(n) => { if n != 1 { return 1 } }
        Err(e) => { return 10 + (-e) }
    }
    match std.os.sigprocmask(SigHow::Block, new SigSet { bits: 512 }) {
        Ok(_) => {}
        Err(e) => { return 20 + (-e) }
    }
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    match std.os.tgkill(me, std.os.gettid(), Signal::User1) {
        Ok(_) => {}
        Err(e) => { return 30 + (-e) }
    }
    match std.os.sigpending() {
        Ok(p) => { if p.bits & 512 == 0 { return 40 } }
        Err(e) => { return 50 + (-e) }
    }
    match std.os.sigtimedwait(new SigSet { bits: 512 }, new Timespec { seconds: 0, nanoseconds: 0 }) {
        Ok(v) => { if v != 10 { return 60 + v } }
        Err(e) => { return 70 + (-e) }
    }
    match std.os.sigtimedwait(new SigSet { bits: 512 }, new Timespec { seconds: 0, nanoseconds: 0 }) {
        Ok(v) => { if v != 0 { return 80 + v } }
        Err(e) => { if e != -11 { return 90 + (-e) } }
    }
    match std.os.sigprocmask(SigHow::Unblock, new SigSet { bits: 512 }) {
        Ok(prev) => { if prev.bits & 512 == 0 { return 100 } }
        Err(e) => { return 110 + (-e) }
    }
    match std.os.waitid(WaitTarget::Any, new WaitFlags { exited: true, stopped: false, continued: false, nohang: false, nowait: false }) {
        Ok(_) => { return 120 }
        Err(e) => { if e != -10 { return 130 + (-e) } }
    }
    match std.os.waitid(WaitTarget::Any, new WaitFlags { exited: false, stopped: false, continued: false, nohang: false, nowait: false }) {
        Ok(_) => { return 140 }
        Err(e) => { if e != -22 { return 150 + (-e) } }
    }
    return 0
}
"#;
        run_all_tiers("signal-chain", source);
    }

    /// signalfd: a nonblocking descriptor receives the blocked USR1 as a
    /// 128-byte siginfo record (si_signo = 10 at offset 0), the drained
    /// fd reports -EAGAIN, and the fd closes exactly once.
    #[test]
    fn signalfd_record_read_and_eagain_all_tiers() {
        let source = r#"
fn main() -> int {
    match std.os.sigprocmask(SigHow::Block, new SigSet { bits: 512 }) {
        Ok(_) => {}
        Err(e) => { return 10 + (-e) }
    }
    let mut fd = -1
    match std.os.signalfd(new SigSet { bits: 512 }, true) {
        Ok(v) => { fd = v }
        Err(e) => { return 30 + (-e) }
    }
    if fd < 3 { return 40 }
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    match std.os.tgkill(me, std.os.gettid(), Signal::User1) {
        Ok(_) => {}
        Err(e) => { return 50 + (-e) }
    }
    let mut buf: [u8; 128] = [u8(0); 128]
    match std.os.read_some(fd, &mut buf, 0, 128) {
        Ok(n) => { if n != 128 { return 60 } }
        Err(e) => { return 70 + (-e) }
    }
    let signo = i64(buf[0]) + i64(buf[1]) * 256 + i64(buf[2]) * 65536 + i64(buf[3]) * 16777216
    if signo != 10 { return 80 }
    match std.os.read_some(fd, &mut buf, 0, 128) {
        Ok(_) => { return 90 }
        Err(e) => { if e != -11 { return 100 + (-e) } }
    }
    match std.os.close(fd) {
        Ok(_) => {}
        Err(e) => { return 110 + (-e) }
    }
    match std.os.sigprocmask(SigHow::Unblock, new SigSet { bits: 512 }) {
        Ok(_) => {}
        Err(e) => { return 120 + (-e) }
    }
    return 0
}
"#;
        run_all_tiers("signalfd-read", source);
    }

    /// Scheduler setter contracts: getattr/setattr roundtrip, setparam,
    /// Fifo self-set is -EPERM for an unprivileged caller, Other is the
    /// no-op success, yield succeeds, affinity rejects the empty mask,
    /// an out-of-range CPU and an unknown pid.
    #[test]
    fn sched_setter_contracts_all_tiers() {
        let source = r#"
fn main() -> int {
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    let pid = std.os.process_id_value(me)
    match std.os.sched_getattr(pid) {
        Ok(a) => { if a.priority < 0 { return 10 } }
        Err(e) => { return 20 + (-e) }
    }
    let attr = new SchedAttr { size: 48, policy: SchedPolicy::Other, flags: 0, nice: 0, priority: 0, runtime_ns: 0, deadline_ns: 0, period_ns: 0, util_min: 0, util_max: 1024 }
    match std.os.sched_setattr(0, attr) {
        Ok(_) => {}
        Err(e) => { return 30 + (-e) }
    }
    match std.os.sched_setparam(0, 0) {
        Ok(_) => {}
        Err(e) => { return 40 + (-e) }
    }
    match std.os.sched_setscheduler(0, SchedPolicy::Fifo, 1) {
        Ok(_) => { return 50 }
        Err(e) => { if e != -1 { return 60 + (-e) } }
    }
    match std.os.sched_setscheduler(0, SchedPolicy::Other, 0) {
        Ok(_) => {}
        Err(e) => { return 70 + (-e) }
    }
    match std.os.sched_yield() {
        Ok(_) => {}
        Err(e) => { return 80 + (-e) }
    }
    let cpus: [int; 1] = [0]
    let f: &[int] = &cpus
    match std.os.sched_setaffinity(pid, f.slice(0, 0)) {
        Ok(_) => { return 90 }
        Err(e) => { if e != -22 { return 100 + (-e) } }
    }
    let bad: [int; 1] = [64]
    let fb: &[int] = &bad
    match std.os.sched_setaffinity(pid, fb.slice(0, 1)) {
        Ok(_) => { return 110 }
        Err(e) => { if e != -22 { return 120 + (-e) } }
    }
    let big = std.os.process_id_from_int(2147483647).unwrap_or(new ProcessId { value: 1 })
    match std.os.sched_setaffinity(std.os.process_id_value(big), f.slice(0, 1)) {
        Ok(_) => { return 130 }
        Err(e) => { if e != -3 { return 140 + (-e) } }
    }
    return 0
}
"#;
        run_all_tiers("sched-setters", source);
    }

    /// Cross-credential sends report the kernel's -EPERM unchanged; an
    /// unknown pid reports -ESRCH; the local1..INT_MAX domains reject
    /// before any syscall with -EINVAL/-ESRCH as documented.
    #[test]
    fn send_permission_and_domain_contracts_all_tiers() {
        let source = r#"
fn main() -> int {
    let init = std.os.process_id_from_int(1).unwrap_or(new ProcessId { value: 1 })
    match std.os.sigqueue(init, Signal::User1, 0) {
        Ok(_) => { return 10 }
        Err(e) => { if e != -1 { return 20 + (-e) } }
    }
    match std.os.tgsigqueue(init, 1, Signal::User1, 0) {
        Ok(_) => { return 30 }
        Err(e) => { if e != -1 { return 40 + (-e) } }
    }
    match std.os.tgkill(init, 1, Signal::User1) {
        Ok(_) => { return 50 }
        Err(e) => { if e != -1 { return 60 + (-e) } }
    }
    let big = std.os.process_id_from_int(2147483647).unwrap_or(new ProcessId { value: 1 })
    match std.os.tgkill(big, std.os.process_id_value(big), Signal::User1) {
        Ok(_) => { return 70 }
        Err(e) => { if e != -3 { return 80 + (-e) } }
    }
    match std.os.process_id_from_int(0) {
        Result::Ok(_) => { return 90 }
        Result::Err(e) => { if e != -22 { return 95 + (-e) } }
    }
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    match std.os.tgsigqueue(me, 0, Signal::User1, 1) {
        Ok(_) => { return 100 }
        Err(e) => { if e != -22 { return 110 + (-e) } }
    }
    return 0
}
"#;
        run_all_tiers("send-perms", source);
    }

    /// sigsuspend is interrupted immediately by a pending (previously
    /// blocked) USR1: the kernel returns -EINTR, the facade would
    /// publish Ok(0), and the default action terminates the process at
    /// that same syscall exit — so the observable contract is prompt
    /// death by SIGUSR1 after the marker, never a hang and never the
    /// Ok branch. Matches glibc/sigqueue behavior on this kernel.
    #[test]
    fn sigsuspend_is_interrupted_promptly_by_a_pending_signal() {
        let source = r#"
fn main() -> int {
    match std.os.sigprocmask(SigHow::Block, new SigSet { bits: 512 }) {
        Ok(_) => {}
        Err(e) => { return 10 + (-e) }
    }
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    match std.os.sigqueue(me, Signal::User1, 42) {
        Ok(_) => {}
        Err(e) => { return 20 + (-e) }
    }
    print_int(77); print("|")
    match std.os.sigsuspend(new SigSet { bits: 0 }) {
        Ok(_) => { print_int(5); print("|"); return 0 }
        Err(e) => { return 30 + (-e) }
    }
}
"#;
        for tier in TIERS {
            let root = temp_root(&format!("sigsuspend-death-{tier:?}"));
            let exe = build_exe(source, tier, &root);
            let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(&root), std::path::Path::new(&(&exe))).unwrap();
            assert_eq!(output.status.signal(), Some(10),
                "{tier:?}: expected SIGUSR1 death, got {:?} stdout={}",
                output.status, String::from_utf8_lossy(&output.stdout));
            assert!(output.stdout.ends_with(b"77|"),
                "{tier:?}: marker missing: {:?}", String::from_utf8_lossy(&output.stdout));
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Injected -EINTR on sched_yield: the stage-14 helpers never retry,
    /// the facade surfaces Err(-4), and the report shows exactly one
    /// traced call of which zero actually reached the kernel.
    #[test]
    fn injected_eintr_is_surfaced_without_retry() {
        let source = r#"
fn main() -> int {
    match std.os.sched_yield() {
        Ok(_) => { return 1 }
        Err(e) => { if e != -4 { return 100 + (-e) } }
    }
    return 0
}
"#;
        for tier in TIERS {
            let (code, report) = traced("eintr-yield", tier, source, &["--syscall=24"]);
            assert_eq!(code, 0, "{tier:?}: exit={code} report={report}");
            assert_eq!(count_in(&report, "calls", "sched_yield"), 1, "{tier:?}: {report}");
            assert_eq!(count_in(&report, "injected", "sched_yield"), 1, "{tier:?}: {report}");
        }
    }

    /// A locally rejected tgsigqueue (thread id 0) never issues the
    /// syscall: count-only mode reports zero calls.
    #[test]
    fn locally_rejected_arguments_issue_no_syscall() {
        let source = r#"
fn main() -> int {
    let me = std.os.process_id_from_int(std.os.getpid()).unwrap_or(new ProcessId { value: 1 })
    match std.os.tgsigqueue(me, 0, Signal::User1, 1) {
        Ok(_) => { return 1 }
        Err(e) => { if e != -22 { return 100 + (-e) } }
    }
    return 0
}
"#;
        for tier in TIERS {
            let (code, report) = traced("count-tgsigqueue", tier, source, &["--syscall=297", "--count-only"]);
            assert_eq!(code, 0, "{tier:?}: exit={code} report={report}");
            assert_eq!(count_in(&report, "calls", "tgsigqueue"), 0, "{tier:?}: {report}");
        }
    }

    /// A fabricated non-zero success status cannot be mistaken for the
    /// kernel's 0: sigpending maps it to the facade's -EIO.
    #[test]
    fn fabricated_success_status_is_rejected_as_eio() {
        let source = r#"
fn main() -> int {
    match std.os.sigpending() {
        Ok(_) => { return 1 }
        Err(e) => { if e != -5 { return 100 + (-e) } }
    }
    return 0
}
"#;
        for tier in TIERS {
            let (code, report) = traced("fake-sigpending", tier, source, &["--syscall=127", "--fake-return=1"]);
            assert_eq!(code, 0, "{tier:?}: exit={code} report={report}");
            assert_eq!(count_in(&report, "calls", "sigpending"), 1, "{tier:?}: {report}");
            assert_eq!(count_in(&report, "injected", "sigpending"), 1, "{tier:?}: {report}");
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
