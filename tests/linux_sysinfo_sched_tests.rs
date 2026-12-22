use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use golda::cli::{compile_file, TargetArch, TargetOs};
use golda::std_catalog::lookup_std_module;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "golda_sysinfo_sched_{}_{}_{}",
        label,
        std::process::id(),
        id
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn compile_and_run(label: &str, source: &str, opt: u8) -> (i32, String, String) {
    let dir = temp_dir(&format!("{}_o{}", label, opt));
    let src_path = dir.join("main.gld");
    let bin_path = dir.join("main");
    fs::write(&src_path, source).unwrap();
    let res = compile_file(&src_path, Some(&bin_path), opt, TargetOs::Linux, TargetArch::X86_64);
    assert!(
        res.is_ok(),
        "compile failed at O{} for {}: {:?}",
        opt,
        label,
        res.err()
    );
    let output = Command::new(&bin_path).output().expect("run compiled binary");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);
    (code, stdout, stderr)
}

#[test]
fn std_os_exports_sysinfo_and_sched_queries() {
    let module = lookup_std_module("os").expect("std.os module");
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
            "std.os missing fn export: {}",
            name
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
            "std.os missing type export: {}",
            ty
        );
    }
}

#[test]
fn non_linux_x86_64_targets_reject_sysinfo_and_sched_queries_with_e0902() {
    let dir = temp_dir("target_gate");
    let src_path = dir.join("gate.gld");
    let bin_path = dir.join("gate");
    let cases = [
        "let _ = os.getcpu()",
        "let _ = os.sysinfo()",
        "let _ = os.times()",
        "let _ = os.getpriority(os.PriorityWhich::Process, 0)",
        "let _ = os.ioprio_get(os.IoPrioWhich::Process, 0)",
        "let _ = os.sched_getscheduler(0)",
        "let _ = os.sched_getparam(0)",
        "let _ = os.sched_get_priority_min(os.SchedPolicy::Normal)",
        "let _ = os.sched_get_priority_max(os.SchedPolicy::Fifo)",
        "let _ = os.sched_rr_get_interval(0)",
        "let _ = os.sched_getattr(0)",
        "let _ = os.capget(0)",
    ];
    for (idx, expr) in cases.iter().enumerate() {
        let src = format!("import std.os as os\nfn main() -> int {{\n    {}\n    return 0\n}}\n", expr);
        fs::write(&src_path, src).unwrap();
        for (os, arch) in [
            (TargetOs::Linux, TargetArch::AArch64),
            (TargetOs::Linux, TargetArch::RiscV64),
            (TargetOs::Windows, TargetArch::X86_64),
        ] {
            let err = compile_file(&src_path, Some(&bin_path), 0, os, arch)
                .expect_err(&format!("case {} should fail on {:?}/{:?}", idx, os, arch));
            assert!(
                err.contains("E0902"),
                "case {} on {:?}/{:?} expected E0902, got: {}",
                idx,
                os,
                arch,
                err
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn native_sysinfo_and_sched_queries_o0_to_o3() {
    let source = r#"
import std.os as os

fn main() -> int {
    let loc = match os.getcpu() {
        Ok(v) => v,
        Err(_) => return 10,
    }
    if loc.cpu < 0 or loc.node < 0 { return 11 }

    let si = match os.sysinfo() {
        Ok(v) => v,
        Err(_) => return 20,
    }
    if si.uptime <= 0 or si.totalram <= 0 or si.mem_unit <= 0 or si.procs <= 0 {
        return 21
    }

    let tm = match os.times() {
        Ok(v) => v,
        Err(_) => return 30,
    }
    if tm.utime < 0 or tm.stime < 0 { return 31 }

    let nice = match os.getpriority(os.PriorityWhich::Process, 0) {
        Ok(v) => v,
        Err(_) => return 40,
    }
    if nice < -20 or nice > 19 { return 41 }

    match os.ioprio_get(os.IoPrioWhich::Process, 0) {
        Ok(io) => {
            if io.class_id < 0 or io.level < 0 { return 51 }
        }
        Err(e) => {
            if e != -1 and e != -22 { return 52 }
        }
    }

    let pol = match os.sched_getscheduler(0) {
        Ok(v) => v,
        Err(_) => return 60,
    }
    if pol.policy < 0 { return 61 }

    let prio = match os.sched_getparam(0) {
        Ok(v) => v,
        Err(_) => return 70,
    }
    if prio < 0 { return 71 }

    let nmin = match os.sched_get_priority_min(os.SchedPolicy::Normal) {
        Ok(v) => v,
        Err(_) => return 80,
    }
    let nmax = match os.sched_get_priority_max(os.SchedPolicy::Normal) {
        Ok(v) => v,
        Err(_) => return 81,
    }
    if nmin != 0 or nmax != 0 { return 82 }

    let fmin = match os.sched_get_priority_min(os.SchedPolicy::Fifo) {
        Ok(v) => v,
        Err(_) => return 83,
    }
    let fmax = match os.sched_get_priority_max(os.SchedPolicy::Fifo) {
        Ok(v) => v,
        Err(_) => return 84,
    }
    if fmin != 1 or fmax != 99 or fmin > fmax { return 85 }

    let rrmin = match os.sched_get_priority_min(os.SchedPolicy::Rr) {
        Ok(v) => v,
        Err(_) => return 86,
    }
    let rrmax = match os.sched_get_priority_max(os.SchedPolicy::Rr) {
        Ok(v) => v,
        Err(_) => return 87,
    }
    if rrmin != 1 or rrmax != 99 { return 88 }

    let q = match os.sched_rr_get_interval(0) {
        Ok(v) => v,
        Err(_) => return 90,
    }
    if q.seconds < 0 or q.nanoseconds < 0 or q.nanoseconds >= 1000000000 {
        return 91
    }

    let attr = match os.sched_getattr(0) {
        Ok(v) => v,
        Err(_) => return 100,
    }
    if attr.size < 48 or attr.nice < -20 or attr.nice > 19 {
        return 101
    }

    let caps = match os.capget(0) {
        Ok(v) => v,
        Err(_) => return 110,
    }
    // Reading caps must succeed; effective/permitted are plain 64-bit masks.
    let _ = caps.effective
    let _ = caps.permitted
    let _ = caps.inheritable

    return 0
}
"#;
    for opt in 0..=3 {
        let (code, stdout, stderr) = compile_and_run("queries", source, opt);
        assert_eq!(
            code, 0,
            "O{} failed with code {} stdout='{}' stderr='{}'",
            opt, code, stdout, stderr
        );
    }
}

#[test]
fn native_bounds_reject_negative_and_overwide_ids_o0_to_o3() {
    let source = r#"
import std.os as os

fn expect_einval_int(r: Result[int, int]) -> bool {
    return match r {
        Err(e) => e == -22,
        Ok(_) => false,
    }
}

fn main() -> int {
    let too_big = 2147483648 // INT_MAX + 1

    if not expect_einval_int(os.getpriority(os.PriorityWhich::Process, -1)) { return 1 }
    if not expect_einval_int(os.getpriority(os.PriorityWhich::Process, too_big)) { return 2 }

    match os.ioprio_get(os.IoPrioWhich::Process, -1) {
        Err(e) => { if e != -22 { return 3 } }
        Ok(_) => return 4,
    }
    match os.ioprio_get(os.IoPrioWhich::Process, too_big) {
        Err(e) => { if e != -22 { return 5 } }
        Ok(_) => return 6,
    }

    match os.sched_getscheduler(-1) {
        Err(e) => { if e != -22 { return 7 } }
        Ok(_) => return 8,
    }
    match os.sched_getscheduler(too_big) {
        Err(e) => { if e != -22 { return 9 } }
        Ok(_) => return 10,
    }

    if not expect_einval_int(os.sched_getparam(-1)) { return 11 }
    if not expect_einval_int(os.sched_getparam(too_big)) { return 12 }

    match os.sched_rr_get_interval(-1) {
        Err(e) => { if e != -22 { return 13 } }
        Ok(_) => return 14,
    }
    match os.sched_rr_get_interval(too_big) {
        Err(e) => { if e != -22 { return 15 } }
        Ok(_) => return 16,
    }

    match os.sched_getattr(-1) {
        Err(e) => { if e != -22 { return 17 } }
        Ok(_) => return 18,
    }
    match os.sched_getattr(too_big) {
        Err(e) => { if e != -22 { return 19 } }
        Ok(_) => return 20,
    }

    match os.capget(-1) {
        Err(e) => { if e != -22 { return 21 } }
        Ok(_) => return 22,
    }
    match os.capget(too_big) {
        Err(e) => { if e != -22 { return 23 } }
        Ok(_) => return 24,
    }

    return 0
}
"#;
    for opt in 0..=3 {
        let (code, stdout, stderr) = compile_and_run("bounds", source, opt);
        assert_eq!(
            code, 0,
            "bounds O{} failed with code {} stdout='{}' stderr='{}'",
            opt, code, stdout, stderr
        );
    }
}
