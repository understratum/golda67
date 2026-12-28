//! Futex v3: the bounded owner form and the complete-scope execute form
//! spelled for source (the previously reserved `ScopedRun` /
//! `ScopedExecute` / `ScopedWord*` intrinsics were internal SIR-only).
//!
//! These are the negative *source-syntax* cases for the safety gate: the
//! mandatory SIR verifier already rejects the forged SIR forms (see
//! `futex_v1_verify.rs` and `futex_v2_verify.rs`); this file proves that
//! the source compiler neither loses those guarantees nor blocks
//! well-formed programs, and that source diagnostics fail closed on
//! malformed programs. Owner values are linear (`Type::is_linear`), so a
//! dropped owner cannot be reused. The public safety claims of
//! `docs/LINUX_FUTEX_V1_DESIGN.md` remain discharged by the SIR-level
//! evidence; these tests add the source-spelling layer only.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::diag::Diagnostic;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

#[path = "support/spawn.rs"]
mod spawn;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The bounded owner form: create → run one participant (which stores42
/// through the participant token) → drop. The futex word itself lives in
/// the runtime's MAP_SHARED page (design doc: parent code never reads it);
/// the status slice carries bounded errno receipts — 0 after a successful
/// create and after a successful drop. Exit 0 only on the exact expected
/// receipt state and a clean join.
const OWNER_SOURCE: &str = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    std.os.futex_store(p, 42)
    return 0
}

fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r != 0 { return 70 }
    if status[0] != 0 { return 71 }
    return 0
}
"#;

/// The complete-scope execute form owns a private word initialised to the
/// `initial` operand and returns its final value on a clean join (v1
/// contract: `execute(0xffff_ffff, 0) -> 0xffff_ffff`).
const EXECUTE_SOURCE: &str = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    std.os.futex_store(p, 7)
    return 0
}

fn main() -> int {
    let r = std.os.futex_execute(worker, 0, 2)
    if r != 7 { return 70 }
    return 0
}
"#;

/// The admitted cas-loop worker shape from the design document: entry
/// prefix literal, load into the already-initialized local, CAS on
/// `old`, break when the CAS returns the expected value (the x86
/// `cmpxchg` found-value contract), return 0. One worker performs the
/// CAS exactly once; the parent asserts the clean join and the success
/// receipt (the word value itself is worker-visible only, by design).
const CAS_LOOP_SOURCE: &str = r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let mut old = 0
    while true {
        old = std.os.futex_load(p)
        if std.os.futex_cas(p, old, old + 1) == old { break }
    }
    return 0
}

fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(worker, w, 1)
    std.os.futex_drop(w, &mut status)
    if r != 0 { return 70 }
    if status[0] != 0 { return 71 }
    return 0
}
"#;

fn compile(
    source: &str,
    tier: OptTier,
    target: TargetOs,
) -> Result<golda::BuildArtifact, Diagnostic> {
    golda::compile_source_with_options(source, target, CpuFeatures::baseline(), tier, None)
}

fn temp_exe(label: &str, tier: OptTier) -> PathBuf {
    std::env::temp_dir().join(format!(
        "golda_futex_v3_{}_{}_{}_{:?}",
        label,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst),
        tier
    ))
}

/// Native process run: write, spawn, reap, assert exact status (bounded
/// deadline, `try_wait` polling — no sleep-only waits).
fn run_native(art: &golda::BuildArtifact, label: &str, tier: OptTier) {
    let path = temp_exe(label, tier);
    fs::write(&path, &art.bytes).expect("write native futex v3 binary");
    let mut perm = fs::metadata(&path).expect("stat native futex v3 binary").permissions();
    perm.set_mode(0o755);
    fs::set_permissions(&path, perm).expect("chmod native futex v3 binary");
    let mut command = spawn::executable_command(&path);
    command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = spawn::spawn_command(&mut command, &path);
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait().expect("poll native futex v3 program") {
            Some(status) => break status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("native futex v3 program did not exit within 30s (hang)");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    let _ = fs::remove_file(&path);
    assert!(
        status.success(),
        "{label}/{tier:?}: native exit {status:?} (expected success)"
    );
}

#[test]
fn futex_v3_source_owner_form() {
    // The scoped runtime is Linux-only: every other target must reject the
    // source form with E0902 at the backend gate (checked below).
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let art = compile(OWNER_SOURCE, tier, TargetOs::LinuxX86_64).unwrap_or_else(|e| {
            panic!("futex v3 owner source must compile at {tier:?}: {:?}", e)
        });
        run_native(&art, "owner", tier);
    }
}

#[test]
fn futex_v3_source_execute_form() {
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let art = compile(EXECUTE_SOURCE, tier, TargetOs::LinuxX86_64).unwrap_or_else(|e| {
            panic!("futex v3 execute source must compile at {tier:?}: {:?}", e)
        });
        run_native(&art, "execute", tier);
    }
}

#[test]
fn futex_v3_source_cas_loop() {
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let art = compile(CAS_LOOP_SOURCE, tier, TargetOs::LinuxX86_64).unwrap_or_else(|e| {
            panic!("futex v3 cas-loop source must compile at {tier:?}: {:?}", e)
        });
        run_native(&art, "casloop", tier);
    }
}

/// The scoped runtime is Linux-only from source to backend: another
/// target must reject the same well-formed program with E0902.
#[test]
fn futex_v3_source_rejects_non_linux_targets() {
    for target in [
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
        TargetOs::BareMetalX86_64,
    ] {
        let err = match compile(OWNER_SOURCE, OptTier::O0, target) {
            Ok(_) => panic!("{target:?} must reject the scoped futex source form"),
            Err(e) => e,
        };
        assert_eq!(err.code, "E0902", "{target:?}: {:?}", err);
    }
}

/// Source that must NOT compile: the source layer's own diagnostics are
/// fail-closed, and each rejected program names the reason.
#[test]
fn futex_v3_source_rejects() {
    let cases: &[(&str, &str, &str)] = &[
        // The owner is a binding value: bare create is rejected (same
        // policy family as the SIR owner-in-let check).
        (
            "bare owner creation",
            r#"
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    std.os.futex_create(0, &mut status)
    return 0
}
"#,
            "E0901",
        ),
        // Word operations borrow the participant token: an integer in the
        // participant slot is not a token.
        (
            "word op with non-participant",
            r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let w: FutexWord = std.os.futex_load(1)
    return 0
}
fn main() -> int { return 0 }
"#,
            "E0113",
        ),
        // futex_store expects two operands.
        (
            "wrong arity",
            r#"
fn worker(p: FutexParticipant, index: int) -> int {
    let r = std.os.futex_store(p)
    return r
}
fn main() -> int { return 0 }
"#,
            "E0113",
        ),
        // run binds a named worker function, not a value.
        (
            "unknown worker",
            r#"
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &mut status)
    let r = std.os.futex_run(nope, w, 1)
    std.os.futex_drop(w, &mut status)
    return 0
}
"#,
            "E0012",
        ),
        // The status buffer must be a mutable slice (`&mut`), not a
        // read-only borrow.
        (
            "immutable status borrow",
            r#"
fn main() -> int {
    let mut status: [int; 2] = [0, 1]
    let w: FutexWord = std.os.futex_create(0, &status)
    std.os.futex_drop(w, &mut status)
    return 0
}
"#,
            "E0113",
        ),
        // run's word operand must be the owner local, not an integer.
        (
            "run with non-owner",
            r#"
fn worker(p: FutexParticipant, index: int) -> int { return 0 }
fn main() -> int {
    let r = std.os.futex_run(worker, 5, 1)
    return 0
}
"#,
            "E0113",
        ),
    ];
    for (label, source, expect) in cases {
        let err = match compile(source, OptTier::O0, TargetOs::LinuxX86_64) {
            Ok(_) => panic!("futex v3 source must reject: {label}"),
            Err(e) => e,
        };
        assert!(
            err.code == *expect,
            "{label}: expected {expect}, got {} ({})",
            err.code,
            err.title
        );
    }
}
