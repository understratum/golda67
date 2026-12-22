#![forbid(unsafe_code)]
//! Typed read-only system information, priority, scheduling, and capability
//! queries for `std.os` on Linux x86-64.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::fs;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::os::unix::fs::PermissionsExt;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::PathBuf;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::process::Command;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::sync::atomic::{AtomicUsize, Ordering};

use golda::ast::{OptTier, TargetOs};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn compile(
    source: &str,
    tier: OptTier,
    target: TargetOs,
) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(
        source,
        target,
        golda::cpu::CpuFeatures::baseline(),
        tier,
        None,
    )
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn compile_and_run(label: &str, source: &str, tier: OptTier) -> (i32, String, String) {
    let artifact = compile(source, tier, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("compile failed at {tier:?} for {label}: {e:?}"));
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "golda_sysinfo_sched_{}_{}_{}",
        label,
        std::process::id(),
        id
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("prog");
    fs::write(&bin, &artifact.bytes).unwrap();
    let mut perms = fs::metadata(&bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&bin, perms).unwrap();
    let output = Command::new(&bin).output().expect("run compiled binary");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);
    (code, stdout, stderr)
}

#[test]
fn std_os_exports_sysinfo_and_sched_queries() {
    let module = golda::std_catalog::find_module("os").expect("std.os module");
    for name in [
        "getcpu",
        "sysinfo",
        "times",
        "getpriority",
        "ioprio_get",
        "sched_getscheduler",
        "sched_getparam",
        "sched_get_priority_min",
        "sched_get_priority_max",
        "sched_rr_get_interval",
        "sched_getattr",
        "capget",
    ] {
        assert!(
            module.exported_fns.contains(&name),
            "std.os missing fn export: {name}"
        );
    }
    for ty in [
        "CpuLocation",
        "SysInfo",
        "ProcessTimes",
        "PriorityWhich",
        "IoPrioWhich",
        "IoPriority",
        "SchedPolicy",
        "SchedPolicyInfo",
        "SchedAttr",
        "Capabilities",
    ] {
        assert!(
            module.exported_types.contains(&ty),
            "std.os missing type export: {ty}"
        );
    }
}

#[test]
fn non_linux_x86_64_targets_reject_sysinfo_and_sched_queries_with_e0902() {
    let cases = [
        "let _ = std.os.getcpu()",
        "let _ = std.os.sysinfo()",
        "let _ = std.os.times()",
        "let _ = std.os.getpriority(PriorityWhich::Process, 0)",
        "let _ = std.os.ioprio_get(IoPrioWhich::Process, 0)",
        "let _ = std.os.sched_getscheduler(0)",
        "let _ = std.os.sched_getparam(0)",
        "let _ = std.os.sched_get_priority_min(SchedPolicy::Normal)",
        "let _ = std.os.sched_get_priority_max(SchedPolicy::Fifo)",
        "let _ = std.os.sched_rr_get_interval(0)",
        "let _ = std.os.sched_getattr(0)",
        "let _ = std.os.capget(0)",
    ];
    for (idx, expr) in cases.iter().enumerate() {
        let src = format!("fn main() -> int {{\n    {expr}\n    return 0\n}}\n");
        compile(&src, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("linux x86_64 must accept case {idx}: {e:?}"));
        for target in [
            TargetOs::WindowsX86_64,
            TargetOs::BareMetalX86_64,
            TargetOs::LinuxAarch64,
            TargetOs::LinuxRiscv64,
        ] {
            let err = compile(&src, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted case {idx}"));
            assert_eq!(err.code, "E0902", "case {idx} on {target:?}: {err:?}");
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_sysinfo_and_sched_queries_o0_to_o3() {
    let source = r#"
fn check_sys() -> int {
    match std.os.getcpu() {
        Ok(loc) => { if loc.cpu < 0 or loc.node < 0 { return 11 } }
        Err(_) => { return 10 }
    }
    match std.os.sysinfo() {
        Ok(si) => {
            if si.uptime <= 0 or si.totalram <= 0 or si.mem_unit <= 0 or si.procs <= 0 {
                return 21
            }
        }
        Err(_) => { return 20 }
    }
    match std.os.times() {
        Ok(tm) => { if tm.utime < 0 or tm.stime < 0 { return 31 } }
        Err(_) => { return 30 }
    }
    match std.os.getpriority(PriorityWhich::Process, 0) {
        Ok(nice) => { if nice < -20 or nice > 19 { return 41 } }
        Err(_) => { return 40 }
    }
    match std.os.ioprio_get(IoPrioWhich::Process, 0) {
        Ok(io) => { if io.class_id < 0 or io.level < 0 { return 51 } }
        Err(e) => { if e != -1 and e != -22 { return 52 } }
    }
    return 0
}

fn check_sched() -> int {
    match std.os.sched_getscheduler(0) {
        Ok(pol) => { if pol.policy < 0 { return 61 } }
        Err(_) => { return 60 }
    }
    match std.os.sched_getparam(0) {
        Ok(prio) => { if prio < 0 { return 71 } }
        Err(_) => { return 70 }
    }
    match std.os.sched_get_priority_min(SchedPolicy::Normal) {
        Ok(v) => { if v != 0 { return 80 } }
        Err(_) => { return 81 }
    }
    match std.os.sched_get_priority_max(SchedPolicy::Normal) {
        Ok(v) => { if v != 0 { return 82 } }
        Err(_) => { return 83 }
    }
    match std.os.sched_get_priority_min(SchedPolicy::Fifo) {
        Ok(v) => { if v != 1 { return 84 } }
        Err(_) => { return 85 }
    }
    match std.os.sched_get_priority_max(SchedPolicy::Fifo) {
        Ok(v) => { if v != 99 { return 86 } }
        Err(_) => { return 87 }
    }
    match std.os.sched_get_priority_min(SchedPolicy::Rr) {
        Ok(v) => { if v != 1 { return 88 } }
        Err(_) => { return 89 }
    }
    match std.os.sched_get_priority_max(SchedPolicy::Rr) {
        Ok(v) => { if v != 99 { return 90 } }
        Err(_) => { return 91 }
    }
    return 0
}

fn check_attr_caps() -> int {
    match std.os.sched_rr_get_interval(0) {
        Ok(q) => {
            if q.seconds < 0 or q.nanoseconds < 0 or q.nanoseconds >= 1000000000 {
                return 92
            }
        }
        Err(_) => { return 93 }
    }
    match std.os.sched_getattr(0) {
        Ok(attr) => {
            if attr.size < 48 or attr.nice < -20 or attr.nice > 19 {
                return 101
            }
        }
        Err(_) => { return 100 }
    }
    match std.os.capget(0) {
        Ok(caps) => {
            let _ = caps.effective
            let _ = caps.permitted
            let _ = caps.inheritable
        }
        Err(_) => { return 110 }
    }
    return 0
}

fn main() -> int {
    let r1 = check_sys()
    if r1 != 0 { return r1 }
    let r2 = check_sched()
    if r2 != 0 { return r2 }
    return check_attr_caps()
}
"#;
    for tier in TIERS {
        let (code, stdout, stderr) = compile_and_run("queries", source, tier);
        assert_eq!(
            code, 0,
            "{tier:?} failed with code {code} stdout='{stdout}' stderr='{stderr}'"
        );
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_bounds_reject_negative_and_overwide_ids_o0_to_o3() {
    let source = r#"
fn expect_einval_int(r: Result[int, int]) -> bool {
    return match r {
        Err(e) => e == -22,
        Ok(_) => false,
    }
}

fn bounds_prio(too_big: int) -> int {
    if not expect_einval_int(std.os.getpriority(PriorityWhich::Process, -1)) { return 1 }
    if not expect_einval_int(std.os.getpriority(PriorityWhich::Process, too_big)) { return 2 }
    match std.os.ioprio_get(IoPrioWhich::Process, -1) {
        Err(e) => { if e != -22 { return 3 } }
        Ok(_) => return 4,
    }
    match std.os.ioprio_get(IoPrioWhich::Process, too_big) {
        Err(e) => { if e != -22 { return 5 } }
        Ok(_) => return 6,
    }
    return 0
}

fn bounds_sched(too_big: int) -> int {
    match std.os.sched_getscheduler(-1) {
        Err(e) => { if e != -22 { return 7 } }
        Ok(_) => return 8,
    }
    match std.os.sched_getscheduler(too_big) {
        Err(e) => { if e != -22 { return 9 } }
        Ok(_) => return 10,
    }
    if not expect_einval_int(std.os.sched_getparam(-1)) { return 11 }
    if not expect_einval_int(std.os.sched_getparam(too_big)) { return 12 }
    return 0
}

fn bounds_attr_cap(too_big: int) -> int {
    match std.os.sched_rr_get_interval(-1) {
        Err(e) => { if e != -22 { return 13 } }
        Ok(_) => return 14,
    }
    match std.os.sched_rr_get_interval(too_big) {
        Err(e) => { if e != -22 { return 15 } }
        Ok(_) => return 16,
    }
    match std.os.sched_getattr(-1) {
        Err(e) => { if e != -22 { return 17 } }
        Ok(_) => return 18,
    }
    match std.os.sched_getattr(too_big) {
        Err(e) => { if e != -22 { return 19 } }
        Ok(_) => return 20,
    }
    match std.os.capget(-1) {
        Err(e) => { if e != -22 { return 21 } }
        Ok(_) => return 22,
    }
    match std.os.capget(too_big) {
        Err(e) => { if e != -22 { return 23 } }
        Ok(_) => return 24,
    }
    return 0
}

fn main() -> int {
    let too_big = 2147483648 // INT_MAX + 1
    let r1 = bounds_prio(too_big)
    if r1 != 0 { return r1 }
    let r2 = bounds_sched(too_big)
    if r2 != 0 { return r2 }
    return bounds_attr_cap(too_big)
}
"#;
    for tier in TIERS {
        let (code, stdout, stderr) = compile_and_run("bounds", source, tier);
        assert_eq!(
            code, 0,
            "bounds {tier:?} failed with code {code} stdout='{stdout}' stderr='{stderr}'"
        );
    }
}
