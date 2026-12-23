#![forbid(unsafe_code)]
//! Verified execute-form evidence for the scoped futex v1 gate.
//!
//! The mandatory verifier now admits two forms: `ScopedExecute` bound by
//! name to a worker whose first parameter is the participant token, with
//! atomic word operations borrowed directly by that participant inside the
//! worker and boolean assertions in the parent (this file), and the bounded
//! owner form `futex_v2_verify.rs`. Malformed owner-form operations —
//! `ScopedRun`, `ScopedWordCreate/Drop` outside the bounded statement
//! shape — unbound workers, ordinary calls into workers and every other
//! intrinsic stay rejected. These tests exercise the public verification,
//! optimizer-preservation and emit paths on the actual snapshot, then run
//! the emitted binary natively with real concurrent workers — the
//! obligations named in `docs/LINUX_FUTEX_V1_DESIGN.md`. Source syntax
//! for these intrinsics was closed here and opened later by futex v3
//! (`tests/futex_v3_source_api.rs`); this file keeps the SIR-level
//! evidence.
use golda::{
    ast::*,
    codegen_x86_64::CodegenX86_64,
    cpu::CpuFeatures,
    sir_verify::{verify_program, verify_target},
    span::Span,
    stdlib::StdFn,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn bin(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn call(func: StdFn, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::StdCall { func, args }
}
fn check(lhs: SirExpr, rhs: i64) -> SirStmt {
    SirStmt::Expr(call(
        StdFn::Assert,
        vec![bin(BinOp::Eq, lhs, SirExpr::Int(rhs))],
    ))
}

/// Weight per callback index without shift/divide (both excluded from the
/// worker arithmetic subset): 1, 10, 100, 1000. With at most four workers
/// no digit carry is possible, so the final sum 1111 proves each index in
/// [0,4) ran exactly once — not merely that some callback ran.
fn weight() -> SirExpr {
    SirExpr::Select {
        cond: Box::new(bin(BinOp::Eq, SirExpr::Var(1), SirExpr::Int(0))),
        then_val: Box::new(SirExpr::Int(1)),
        else_val: Box::new(SirExpr::Select {
            cond: Box::new(bin(BinOp::Eq, SirExpr::Var(1), SirExpr::Int(1))),
            then_val: Box::new(SirExpr::Int(10)),
            else_val: Box::new(SirExpr::Select {
                cond: Box::new(bin(BinOp::Eq, SirExpr::Var(1), SirExpr::Int(2))),
                then_val: Box::new(SirExpr::Int(100)),
                else_val: Box::new(SirExpr::Int(1000)),
            }),
        }),
    }
}

fn worker(name: &str) -> SirFunc {
    SirFunc {
        name: name.into(),
        params: vec![
            ("participant".into(), Type::ScopedFutexParticipant, 0),
            ("index".into(), Type::int(), 1),
        ],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![
            LocalSlot {
                name: "participant".into(),
                ty: Type::ScopedFutexParticipant,
                qword_count: 1,
            },
            LocalSlot {
                name: "index".into(),
                ty: Type::int(),
                qword_count: 1,
            },
            LocalSlot {
                name: "old".into(),
                ty: Type::int(),
                qword_count: 1,
            },
        ],
        // Entry-prefix literal let first: the conservative definite-init
        // subset only trusts a top-level prefix. Bounds return before any
        // atomic work; the CAS retry loop uses only whitelisted operators.
        body: vec![
            SirStmt::Let {
                slot: 2,
                init: SirExpr::Int(0),
            },
            SirStmt::If {
                cond: bin(BinOp::Lt, SirExpr::Var(1), SirExpr::Int(0)),
                then_body: vec![SirStmt::Return(Some(SirExpr::Int(1)))],
                else_body: vec![],
            },
            SirStmt::If {
                cond: bin(BinOp::Ge, SirExpr::Var(1), SirExpr::Int(4)),
                then_body: vec![SirStmt::Return(Some(SirExpr::Int(1)))],
                else_body: vec![],
            },
            SirStmt::While {
                cond: SirExpr::Bool(true),
                body: vec![
                    SirStmt::Assign {
                        slot: 2,
                        val: call(StdFn::ScopedWordLoad, vec![SirExpr::Var(0)]),
                    },
                    SirStmt::If {
                        cond: bin(
                            BinOp::Eq,
                            call(
                                StdFn::ScopedWordCas,
                                vec![
                                    SirExpr::Var(0),
                                    SirExpr::Var(2),
                                    bin(BinOp::Add, SirExpr::Var(2), weight()),
                                ],
                            ),
                            SirExpr::Var(2),
                        ),
                        then_body: vec![SirStmt::Break],
                        else_body: vec![],
                    },
                ],
            },
            SirStmt::Return(Some(SirExpr::Int(0))),
        ],
        span: Span::new(0, 0),
    }
}

/// The positive fixture: a parent that exercises the complete-scope entry at
/// several shapes, and one bound worker accumulating the weight sum.
fn scoped_program() -> CompiledProgram {
    let symbol = 0usize; // strings[0]
    let execute = |initial: i64, count: i64| {
        call(
            StdFn::ScopedExecute { worker: symbol },
            vec![SirExpr::Int(initial), SirExpr::Int(count)],
        )
    };
    let main = SirFunc {
        name: "main".into(),
        params: vec![],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![],
        body: vec![
            check(execute(0, 0), 0),
            check(execute(0xffff_ffff, 0), 0xffff_ffff),
            check(execute(0x1_0000_0000, 0), -22),
            check(execute(0, 65), -22),
            check(execute(0, 1), 1),
            check(execute(0, 2), 11),
            check(execute(0, 4), 1111),
            SirStmt::Return(Some(SirExpr::Int(0))),
        ],
        span: Span::new(0, 0),
    };
    CompiledProgram {
        funcs: vec![main, worker("scope_worker")],
        strings: vec!["scope_worker".into()],
        structs: vec![],
        enums: vec![],
        report: SuperoptReport::default(),
    }
}

#[test]
fn verified_execute_form_passes_structural_verification_and_targets() {
    let p = scoped_program();
    verify_program(&p).expect("well-formed execute form must verify");
    verify_target(&p, TargetOs::LinuxX86_64).expect("native target must accept the execute form");
    // Cross-target restriction is unchanged: no other backend implements the
    // scoped runtime, so the gate stays E0902 there.
    for target in [
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
        TargetOs::WindowsX86_64,
        TargetOs::BareMetalX86_64,
    ] {
        let err = verify_target(&p, target)
            .expect_err("{target:?} must reject the execute form");
        assert_eq!(err.code, "E0902", "{target:?}: {err:?}");
    }
}

#[test]
fn malformed_owner_operations_stay_rejected_at_verification_and_emit() {
    for owner in [
        StdFn::ScopedRun { worker: 0 },
        StdFn::ScopedWordCreate,
        StdFn::ScopedWordDrop,
    ] {
        let mut p = scoped_program();
        let args = vec![SirExpr::Int(0); owner.signature().arguments.len()];
        p.funcs[0]
            .body
            .insert(0, SirStmt::Expr(call(owner, args)));
        let err = match verify_program(&p) {
            Err(e) => e,
            Ok(()) => panic!("{owner:?}: malformed owner form must stay rejected"),
        };
        assert_eq!(err.code, "E0901", "{owner:?}");
        // These malformed shapes float the operation in expression
        // position with integer operands: the site check fires first (no
        // nominal owner local), and operation-only SIR dies at the same
        // check. Either way the shape outside the bounded form is closed.
        let message = format!("{err:?}");
        assert!(
            [
                "internal scoped futex operation",
                "direct nominal owner",
                "intrinsic, parallel or async",
            ]
                .iter()
                .any(|marker| message.contains(marker)),
            "{owner:?}: {err:?}"
        );
        assert!(
            CodegenX86_64::emit_binary(&p, TargetOs::LinuxX86_64).is_err(),
            "{owner:?}: emit must not bypass verification"
        );
    }
}

#[test]
fn word_operations_require_an_execute_bound_worker() {
    // Same worker with atomic operations, but no execute site anywhere:
    // a participant parameter alone never authorizes atomic access.
    let mut p = scoped_program();
    p.funcs[0].body = vec![SirStmt::Return(Some(SirExpr::Int(0)))];
    let err = verify_program(&p)
        .expect_err("unbound worker operations must be rejected");
    assert_eq!(err.code, "E0901");
    // A second participant worker that no execute site binds stays dark.
    let mut p = scoped_program();
    p.funcs.push(worker("scope_worker_two"));
    let err = verify_program(&p)
        .expect_err("unbound second worker must be rejected");
    assert_eq!(err.code, "E0901");
}

#[test]
fn parent_cannot_borrow_word_operations_or_enter_workers() {
    // Atomic operations outside a worker are refused by the policy even
    // when the arity and operand types would otherwise line up.
    let mut p = scoped_program();
    p.funcs[0].body.insert(
        0,
        SirStmt::Expr(call(StdFn::ScopedWordLoad, vec![SirExpr::Int(0)])),
    );
    let err = verify_program(&p)
        .expect_err("parent-side word operation must be rejected");
    assert_eq!(err.code, "E0901");
    // Ordinary SIR cannot call a worker by name.
    let mut p = scoped_program();
    p.funcs[0].body.insert(
        0,
        SirStmt::Expr(SirExpr::Call {
            func_name: "scope_worker".into(),
            args: vec![],
        }),
    );
    let err = verify_program(&p)
        .expect_err("ordinary call into a worker must be rejected");
    assert_eq!(err.code, "E0901");
    assert!(
        format!("{err:?}").contains("cannot be called by ordinary SIR"),
        "{err:?}"
    );
}

#[test]
fn worker_subset_stays_narrow() {
    // Assertions observe booleans only in the parent; inside a worker the
    // expression whitelist rejects them along with any other intrinsic.
    let mut p = scoped_program();
    p.funcs[1].body.insert(
        0,
        SirStmt::Expr(call(StdFn::Assert, vec![SirExpr::Bool(true)])),
    );
    let err = verify_program(&p)
        .expect_err("assert inside a worker must be rejected");
    assert_eq!(err.code, "E0901");
    // Shifts remain outside the verified worker arithmetic subset.
    let mut p = scoped_program();
    p.funcs[1].body.insert(
        1,
        SirStmt::Let {
            slot: 2,
            init: bin(BinOp::Shl, SirExpr::Int(1), SirExpr::Var(1)),
        },
    );
    let err = verify_program(&p)
        .expect_err("shift inside a worker must be rejected");
    assert_eq!(err.code, "E0901");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::*;

    fn exe(bytes: &[u8], path: &Path) {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn spawn_fixture(path: &Path) -> std::process::Child {
        // A concurrent test's fork can briefly inherit a writable descriptor
        // before CLOEXEC closes it. Retry only Linux ETXTBSY, with a bound.
        let start = Instant::now();
        loop {
            match Command::new(path).spawn() {
                Ok(child) => return child,
                Err(e) if e.raw_os_error() == Some(26) && start.elapsed() < Duration::from_secs(3) => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("cannot spawn execute-form fixture: {e}"),
            }
        }
    }

    #[test]
    fn verified_execute_form_survives_every_tier_and_runs_natively() {
        for tier in TIERS {
            let mut p = scoped_program();
            verify_program(&p).unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let snapshot = p.funcs.clone();
            golda::tiers::optimize_program_with_tier(
                &mut p,
                tier,
                &CpuFeatures::baseline(),
                None,
            )
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            // Scoped preservation by identity: no transformation, inlining,
            // string rewrite or cache insert may touch the snapshot, so the
            // worker symbol binding and effect ordering survive by
            // construction. Final verification repeats the binding check.
            assert_eq!(p.funcs, snapshot, "{tier:?} must preserve the scoped snapshot");
            assert_eq!(p.strings, vec!["scope_worker".to_string()], "{tier:?}");
            verify_program(&p).unwrap_or_else(|e| panic!("{tier:?} post-opt: {e:?}"));
            let bytes = CodegenX86_64::emit_binary_with_mode(
                &p,
                TargetOs::LinuxX86_64,
                &CpuFeatures::baseline(),
                false,
                true,
            )
            .unwrap_or_else(|e| panic!("{tier:?}: emit: {e:?}"));
            let path = std::env::temp_dir().join(format!(
                "golda-futex-verify-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            exe(&bytes, &path);
            let mut child = spawn_fixture(&path);
            let start = Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                if start.elapsed() > Duration::from_secs(15) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = fs::remove_file(&path);
                    panic!("{tier:?}: execute-form fixture timed out");
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            let _ = fs::remove_file(&path);
            assert_eq!(
                status.code(),
                Some(0),
                "{tier:?}: concurrent execute fixture failed"
            );
        }
    }
}
