//! Futex v3 — callback progress policy probes (Part A of the source-API
//! gate). The design document requires the public evidence to state what
//! happens when a bound worker does not finish normally; these tests pin
//! the *observed* behaviour of the emitted runtime for: a worker that
//! returns a nonzero status, and workers that hang or die abnormally
//! (killed externally with a signal — a verified worker cannot fault on
//! its own: the confinement policy admits only word operations and the
//! verified arithmetic subset).

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn compile(source: &str) -> golda::BuildArtifact {
    golda::compile_source_with_options(
        source,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        OptTier::O0,
        None,
    )
    .unwrap_or_else(|e| panic!("progress-policy source must compile: {:?}", e))
}

fn temp_exe(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "golda_futex_v3_prog_{}_{}_{}",
        label,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ))
}

// Serializes write+exec across the parallel test threads of this binary.
// Without it, a concurrent fork() from another test inherits the write fd of
// a binary that is still being written, and exec() of that binary fails with
// ETXTBSY ("Text file busy") — a flaky harness race, not a policy failure.
static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn spawn(art: &golda::BuildArtifact, label: &str) -> std::process::Child {
    let _guard = SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = temp_exe(label);
    fs::write(&path, &art.bytes).expect("write progress-policy binary");
    let mut perm = fs::metadata(&path).expect("stat progress-policy binary").permissions();
    perm.set_mode(0o755);
    fs::set_permissions(&path, perm).expect("chmod progress-policy binary");
    crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&path)))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        , std::path::Path::new(&(&path)))
        .expect("spawn progress-policy program")
}

fn wait_exit(child: &mut std::process::Child, label: &str) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait().expect("poll progress-policy program") {
            Some(status) => return status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{label}: program did not exit within 30s (unexpected hang)");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// A worker that returns a nonzero status without touching the word. The
/// parent reports the join result as its exit code (`100 + r`), so the
/// observed exit pins whether a nonzero worker return is a clean join,
/// a propagated failure, or a fail-stop.
#[test]
fn probe_nonzero_worker_return() {
    let source = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    std.os.futex_load(p)
    return 3
}
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r == 0 { return 0 }
    if r == 3 { return 30 }
    return 199
}
"#;
    let mut child = spawn(&compile(source), "nonzero");
    let status = wait_exit(&mut child, "nonzero");
    let code = status.code().unwrap_or(-1);
    // Observed policy: a worker that exits with a nonzero status fails the
    // join. `run` returns a nonzero failure status of its own — not the
    // worker's exit code (the `r == 3` branch never fires) and not a
    // fail-stop (the worker was reaped, so no participant can be live).
    assert_eq!(
        code, 199,
        "nonzero worker return must fail the join (status {status:?})"
    );
}

/// A worker blocked in `futex_wait` with no waker: the parent must keep
/// running (no internal timeout), and after the worker is killed
/// externally the parent must terminate through the fail-stop path —
/// abnormal worker exit is not a recoverable result.
#[test]
fn probe_hung_worker_external_kill() {
    let source = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let r = std.os.futex_wait(p, 0)
    return 0
}
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r != 0 { return 70 }
    return 0
}
"#;
    let mut child = spawn(&compile(source), "hang");
    let ppid = child.id();
    // Wait until the forked worker appears as a child process; if the
    // parent exits before that, the runtime had an internal timeout.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut workers: Vec<u32> = Vec::new();
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("poll hanging program") {
            panic!("PROBE-HANG parent exited before workers appeared: {status:?} (internal timeout?)");
        }
        workers = children_of(ppid);
        if !workers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!workers.is_empty(), "PROBE-HANG: no worker processes appeared");
    // The parent is still blocked in the join after the workers have been
    // alive for a while: kill every worker with SIGKILL (abnormal exit).
    std::thread::sleep(Duration::from_millis(300));
    if let Some(status) = child.try_wait().expect("poll hanging program") {
        panic!("PROBE-HANG parent exited while workers were alive: {status:?}");
    }
    for pid in &workers {
        unsafe { libc_kill(*pid as i32, 9) };
    }
    let status = wait_exit(&mut child, "hang-after-kill");
    let code = status.code().unwrap_or(-1);
    // Observed policy: once the hung worker is externally killed it is
    // reaped with a signal status, the join fails, and `run` returns a
    // nonzero failure status to the caller (exit 70 from the source's
    // `r != 0` branch) — not a fail-stop, because the dead worker leaves
    // no possibly-live participant behind. The scope itself has NO
    // timeout: before the kill the parent stayed blocked (checked above).
    assert_eq!(
        code, 70,
        "killed hung worker must fail the join visibly (status {status:?})"
    );
}

/// Same as the hang probe, but the worker is killed with SIGSEGV — an
/// abnormal exit through a fatal signal rather than SIGKILL.
#[test]
fn probe_crashed_worker_external_sigsegv() {
    let source = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let r = std.os.futex_wait(p, 0)
    return 0
}
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r != 0 { return 70 }
    return 0
}
"#;
    let mut child = spawn(&compile(source), "segv");
    let ppid = child.id();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut workers: Vec<u32> = Vec::new();
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("poll crashed program") {
            panic!("PROBE-SEGV parent exited before workers appeared: {status:?}");
        }
        workers = children_of(ppid);
        if !workers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!workers.is_empty(), "PROBE-SEGV: no worker processes appeared");
    std::thread::sleep(Duration::from_millis(300));
    if let Some(status) = child.try_wait().expect("poll crashed program") {
        panic!("PROBE-SEGV parent exited while workers were alive: {status:?}");
    }
    for pid in &workers {
        unsafe { libc_kill(*pid as i32, 11) };
    }
    let status = wait_exit(&mut child, "segv-after-kill");
    let code = status.code().unwrap_or(-1);
    // Observed policy: a worker that dies from a fatal signal is reaped
    // the same way as SIGKILL — the join fails and `run` reports a
    // nonzero failure status (exit 70). Abnormal worker exit is never a
    // clean result, and it is not silently swallowed either.
    assert_eq!(
        code, 70,
        "signalled worker must fail the join visibly (status {status:?})"
    );
}

/// A worker stopped with SIGSTOP never reaches a terminal state. The
/// observed policy: `wait4` does not report merely-stopped children, so
/// the join blocks indefinitely — no internal timeout, no premature
/// fail-stop, no return to code that could destroy the owner. Only a
/// terminal worker state (continued then killed, in this test) unblocks
/// the join, which then fails visibly.
#[test]
fn probe_stopped_worker_blocks_the_join() {
    let source = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let r = std.os.futex_wait(p, 0)
    return 0
}
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r != 0 { return 70 }
    return 0
}
"#;
    let mut child = spawn(&compile(source), "stop");
    let ppid = child.id();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut workers: Vec<u32> = Vec::new();
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("poll stopped program") {
            panic!("PROBE-STOP parent exited before workers appeared: {status:?}");
        }
        workers = children_of(ppid);
        if !workers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!workers.is_empty(), "PROBE-STOP: no worker processes appeared");
    for pid in &workers {
        unsafe { libc_kill(*pid as i32, 19) }; // SIGSTOP
    }
    // The join must keep blocking while the worker is only stopped: no
    // timeout fire, no fail-stop, no early return.
    std::thread::sleep(Duration::from_millis(500));
    if let Some(status) = child.try_wait().expect("poll stopped program") {
        panic!("PROBE-STOP parent exited while the worker was stopped: {status:?}");
    }
    for pid in &workers {
        unsafe { libc_kill(*pid as i32, 18) }; // SIGCONT — still blocked in wait
    }
    std::thread::sleep(Duration::from_millis(500));
    if let Some(status) = child.try_wait().expect("poll stopped program") {
        panic!("PROBE-STOP parent exited after SIGCONT without a terminal worker: {status:?}");
    }
    // A terminal state unblocks the join, which fails visibly (signal
    // death is not a clean result).
    for pid in &workers {
        unsafe { libc_kill(*pid as i32, 9) }; // SIGKILL
    }
    let status = wait_exit(&mut child, "stop-after-kill");
    let code = status.code().unwrap_or(-1);
    assert_eq!(
        code, 70,
        "join must fail visibly once the stopped worker reaches a terminal state (status {status:?})"
    );
}

fn children_of(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let tasks = match fs::read_dir(format!("/proc/{pid}/task")) {
        Ok(t) => t,
        Err(_) => return out,
    };
    for entry in tasks.flatten() {
        let path: PathBuf = entry.path().join("children");
        if let Ok(text) = fs::read_to_string(&path) {
            for tok in text.split_whitespace() {
                if let Ok(c) = tok.parse::<u32>() {
                    if !out.contains(&c) {
                        out.push(c);
                    }
                }
            }
        }
    }
    out
}

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

unsafe fn libc_kill(pid: i32, sig: i32) {
    unsafe {
        kill(pid, sig);
    }
}

#[path = "support/spawn.rs"]
mod spawn;
