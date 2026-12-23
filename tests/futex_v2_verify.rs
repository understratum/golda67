#![forbid(unsafe_code)]
//! Owner-form (bounded create/run/drop) evidence for the scoped futex v2
//! gate.
//!
//! The mandatory verifier now admits two forms: the complete-scope execute
//! form (see `futex_v1_verify.rs`) and the bounded owner form exercised
//! here — `ScopedWordCreate` bound to a direct owner local from a
//! frame-derived status slice, `ScopedRun` waves against that live owner,
//! and a discarded `ScopedWordDrop` consuming it. Everything outside that
//! shape stays rejected: forged initializers, non-statement create/drop,
//! foreign status buffers, parameter/return/nested owner metadata, use
//! before create, double drop, use after drop, live owner at exit and
//! unbound run workers. These tests exercise the public verification,
//! optimizer-preservation and emit paths on the actual snapshot, then run
//! the emitted binary natively with real concurrent workers — the
//! obligations named in `docs/LINUX_FUTEX_V1_DESIGN.md` ("Bounded owner
//! form"). Source syntax for these intrinsics was closed here and
//! opened later by futex v3 (`tests/futex_v3_source_api.rs`).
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
/// no digit carry is possible, so a sum of 1111 would prove each index in
/// [0,4) ran exactly once. The parent cannot read the word (word
/// operations stay worker-only), so the admitted form proves completion
/// through the exact join instead; per-index word content stays in the
/// private lowering tests.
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

/// Local slots of the positive fixture: owner, frame status array, status
/// slice over that array.
const OWNER: usize = 0;
const STATUS: usize = 1;
const SLICE: usize = 2;

fn run(count: i64) -> SirExpr {
    call(
        StdFn::ScopedRun { worker: 0 },
        vec![SirExpr::Var(OWNER), SirExpr::Int(count)],
    )
}
fn status_word(index: i64) -> SirExpr {
    SirExpr::Index {
        base_slot: STATUS,
        idx: Box::new(SirExpr::Int(index)),
        elem_size: 8,
    }
}

/// The positive fixture: entry-prefix lets derive the status slice from a
/// frame array, create the shared word with a zero status receipt, run
/// three waves of concurrent workers (including a four-worker CAS wave),
/// then consume the owner in a discarded drop statement and re-check the
/// receipt. Everything is top-level and straight-line so the site checks,
/// the definite-init prefix and the linear dataflow all apply directly.
fn owner_program() -> CompiledProgram {
    let main = SirFunc {
        name: "main".into(),
        params: vec![],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![
            LocalSlot {
                name: "owner".into(),
                ty: Type::ScopedFutexWord,
                qword_count: 1,
            },
            LocalSlot {
                name: "status".into(),
                ty: Type::Array(Box::new(Type::int()), 2),
                qword_count: 2,
            },
            LocalSlot {
                name: "slice".into(),
                ty: Type::Slice {
                    elem: Box::new(Type::int()),
                    mutable: true,
                },
                qword_count: 2,
            },
        ],
        body: vec![
            SirStmt::Let {
                slot: STATUS,
                init: SirExpr::ArrayRepeat {
                    slot: STATUS,
                    val: Box::new(SirExpr::Int(0)),
                    len: 2,
                },
            },
            SirStmt::Let {
                slot: SLICE,
                init: call(
                    StdFn::SliceFromArray,
                    vec![SirExpr::Var(STATUS), SirExpr::Int(2)],
                ),
            },
            SirStmt::Let {
                slot: OWNER,
                init: call(
                    StdFn::ScopedWordCreate,
                    vec![SirExpr::Int(0), SirExpr::Var(SLICE)],
                ),
            },
            // Creation receipt: the helper published success (0).
            check(status_word(0), 0),
            check(run(0), 0),
            check(run(4), 0),
            check(run(1), 0),
            SirStmt::Expr(call(
                StdFn::ScopedWordDrop,
                vec![SirExpr::Var(OWNER), SirExpr::Var(SLICE)],
            )),
            // Drop receipt: the helper published success (0).
            check(status_word(0), 0),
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
fn owner_form_verifies_and_targets_linux_only() {
    let p = owner_program();
    verify_program(&p).expect("well-formed owner form must verify");
    verify_target(&p, TargetOs::LinuxX86_64).expect("native target must accept the owner form");
    for target in [
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
        TargetOs::WindowsX86_64,
        TargetOs::BareMetalX86_64,
    ] {
        let err = verify_target(&p, target)
            .expect_err(&format!("{target:?} must reject the owner form"));
        assert_eq!(err.code, "E0902", "{target:?}: {err:?}");
    }
}

#[test]
fn forged_owner_initializer_is_rejected() {
    let mut p = owner_program();
    // Replace the create binding with a raw integer: the type boundary
    // must refuse to place an integer where only a create result belongs.
    p.funcs[0].body[2] = SirStmt::Let {
        slot: OWNER,
        init: SirExpr::Int(0),
    };
    let err = verify_program(&p)
        .expect_err("integer owner initializer must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    let message = format!("{err:?}");
    assert!(
        message.contains("mismatch") || message.contains("expected"),
        "{err:?}"
    );
}

#[test]
fn create_must_be_a_binding_statement() {
    // A create result floating in expression position (statement discard,
    // return, arithmetic operand) never binds an owner local.
    let mut p = owner_program();
    p.funcs[0].body.insert(
        0,
        SirStmt::Expr(call(
            StdFn::ScopedWordCreate,
            vec![SirExpr::Int(0), SirExpr::Var(SLICE)],
        )),
    );
    let err = verify_program(&p)
        .expect_err("discarded create must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("direct nominal owner local"),
        "{err:?}"
    );
    // The same create is refused through emit: no path bypasses verify.
    assert_eq!(
        CodegenX86_64::emit_binary(&p, TargetOs::LinuxX86_64)
            .unwrap_err()
            .code,
        "E0901"
    );
}

#[test]
fn status_buffer_must_be_frame_derived() {
    // Raw address arithmetic cannot masquerade as the status slice.
    let mut p = owner_program();
    p.funcs[0].body[2] = SirStmt::Let {
        slot: OWNER,
        init: call(
            StdFn::ScopedWordCreate,
            vec![
                SirExpr::Int(0),
                call(
                    StdFn::FatPtrMake,
                    vec![SirExpr::Var(STATUS), SirExpr::Int(1)],
                ),
            ],
        ),
    };
    let err = verify_program(&p)
        .expect_err("raw-address status must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("direct nominal slice local"),
        "{err:?}"
    );
}

#[test]
fn status_slice_must_come_from_a_frame_array_let() {
    // A parameter-provided slice has caller provenance, not frame
    // provenance: the SliceFromArray definition shape is missing.
    let mut p = owner_program();
    p.funcs[0].locals.push(LocalSlot {
        name: "foreign".into(),
        ty: Type::Slice {
            elem: Box::new(Type::int()),
            mutable: true,
        },
        qword_count: 2,
    });
    let foreign = p.funcs[0].locals.len() - 1;
    let foreign_ty = p.funcs[0].locals[foreign].ty.clone();
    p.funcs[0]
        .params
        .push(("foreign".into(), foreign_ty, foreign));
    p.funcs[0].body[2] = SirStmt::Let {
        slot: OWNER,
        init: call(
            StdFn::ScopedWordCreate,
            vec![SirExpr::Int(0), SirExpr::Var(foreign)],
        ),
    };
    let err = verify_program(&p)
        .expect_err("parameter status slice must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("frame-derived slice"),
        "{err:?}"
    );
}

#[test]
fn drop_must_be_a_discarded_statement() {
    // Binding the drop result re-opens an owner value the dataflow would
    // have to chase; the bounded form only admits the discarded statement.
    let mut p = owner_program();
    let drop_position = p
        .funcs[0]
        .body
        .iter()
        .position(|s| matches!(s, SirStmt::Expr(SirExpr::StdCall { func: StdFn::ScopedWordDrop, .. })))
        .expect("fixture contains a drop");
    p.funcs[0].body[drop_position] = SirStmt::Let {
        slot: OWNER,
        init: call(
            StdFn::ScopedWordDrop,
            vec![SirExpr::Var(OWNER), SirExpr::Var(SLICE)],
        ),
    };
    let err = verify_program(&p)
        .expect_err("bound drop result must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("direct nominal owner local"),
        "{err:?}"
    );
}

#[test]
fn drop_requires_the_direct_owner_local() {
    let mut p = owner_program();
    p.funcs[0].body.insert(
        0,
        SirStmt::Expr(call(
            StdFn::ScopedWordDrop,
            vec![SirExpr::Int(0), SirExpr::Var(SLICE)],
        )),
    );
    let err = verify_program(&p)
        .expect_err("integer drop operand must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("direct nominal owner local"),
        "{err:?}"
    );
}

#[test]
fn run_requires_the_direct_owner_local() {
    let mut p = owner_program();
    p.funcs[0].body.insert(
        0,
        SirStmt::Expr(call(
            StdFn::ScopedRun { worker: 0 },
            vec![SirExpr::Int(0), SirExpr::Int(1)],
        )),
    );
    let err = verify_program(&p)
        .expect_err("integer run operand must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("direct nominal owner local"),
        "{err:?}"
    );
}

#[test]
fn run_count_outside_the_bounded_range_is_rejected() {
    let mut p = owner_program();
    p.funcs[0].body.insert(
        0,
        check(
            call(
                StdFn::ScopedRun { worker: 0 },
                vec![SirExpr::Var(OWNER), SirExpr::Int(65)],
            ),
            0,
        ),
    );
    let err = verify_program(&p)
        .expect_err("count 65 must be rejected at the site check");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(format!("{err:?}").contains("bounded literal"), "{err:?}");
}

#[test]
fn create_initial_word_outside_u32_is_rejected() {
    let mut p = owner_program();
    p.funcs[0].body[2] = SirStmt::Let {
        slot: OWNER,
        init: call(
            StdFn::ScopedWordCreate,
            vec![SirExpr::Int(0x1_0000_0000), SirExpr::Var(SLICE)],
        ),
    };
    let err = verify_program(&p)
        .expect_err("initial word above u32 must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(format!("{err:?}").contains("u32-bounded"), "{err:?}");
}

#[test]
fn owner_parameter_return_and_nested_metadata_stay_rejected() {
    // Parameter: the caller would hand over unproven provenance.
    let mut p = owner_program();
    let slot = p.funcs[0].locals.len();
    p.funcs[0].locals.push(LocalSlot {
        name: "passed".into(),
        ty: Type::ScopedFutexWord,
        qword_count: 1,
    });
    p.funcs[0]
        .params
        .push(("passed".into(), Type::ScopedFutexWord, slot));
    let err = verify_program(&p).expect_err("owner parameter must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("owner type outside a direct local"),
        "{err:?}"
    );
    // Return: the owner would escape its function.
    let mut p = owner_program();
    p.funcs[0].ret_ty = Type::ScopedFutexWord;
    assert_eq!(
        verify_program(&p).expect_err("owner return must be rejected").code,
        "E0901"
    );
    // Nested: array of owners hides the capability from direct-local rules.
    let mut p = owner_program();
    p.funcs[0].locals.push(LocalSlot {
        name: "hidden".into(),
        ty: Type::Array(Box::new(Type::ScopedFutexWord), 1),
        qword_count: 1,
    });
    assert_eq!(
        verify_program(&p)
            .expect_err("nested owner metadata must be rejected")
            .code,
        "E0901"
    );
}

#[test]
fn use_before_create_is_rejected_by_initialization_dataflow() {
    let mut p = owner_program();
    // Move the create binding behind the run waves: the site checks pass
    // positionally, so the definite-initialization pass must refuse the
    // read of an owner that does not exist yet.
    let create = p.funcs[0].body.remove(2);
    let drop_position = p.funcs[0]
        .body
        .iter()
        .position(|s| matches!(s, SirStmt::Expr(SirExpr::StdCall { func: StdFn::ScopedWordDrop, .. })))
        .expect("fixture contains a drop");
    p.funcs[0].body.insert(drop_position, create);
    let err = verify_program(&p)
        .expect_err("run before create must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    let message = format!("{err:?}");
    assert!(
        message.contains("read before definite initialization")
            || message.contains("use before acquisition"),
        "{err:?}"
    );
}

#[test]
fn double_drop_is_rejected_by_lifetime_dataflow() {
    let mut p = owner_program();
    let drop_position = p
        .funcs[0]
        .body
        .iter()
        .position(|s| matches!(s, SirStmt::Expr(SirExpr::StdCall { func: StdFn::ScopedWordDrop, .. })))
        .expect("fixture contains a drop");
    let second = p.funcs[0].body[drop_position].clone();
    p.funcs[0].body.insert(drop_position + 1, second);
    let err = verify_program(&p)
        .expect_err("second drop must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    let message = format!("{err:?}");
    assert!(
        message.contains("double consume")
            || message.contains("use before acquisition")
            || message.contains("use after move"),
        "{err:?}"
    );
}

#[test]
fn use_after_drop_is_rejected_by_lifetime_dataflow() {
    let mut p = owner_program();
    let drop_position = p
        .funcs[0]
        .body
        .iter()
        .position(|s| matches!(s, SirStmt::Expr(SirExpr::StdCall { func: StdFn::ScopedWordDrop, .. })))
        .expect("fixture contains a drop");
    p.funcs[0]
        .body
        .insert(drop_position + 1, check(run(0), 0));
    let err = verify_program(&p)
        .expect_err("run after drop must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    let message = format!("{err:?}");
    assert!(
        message.contains("use after move") || message.contains("use before acquisition"),
        "{err:?}"
    );
}

#[test]
fn live_owner_at_exit_is_rejected() {
    let mut p = owner_program();
    let drop_position = p
        .funcs[0]
        .body
        .iter()
        .position(|s| matches!(s, SirStmt::Expr(SirExpr::StdCall { func: StdFn::ScopedWordDrop, .. })))
        .expect("fixture contains a drop");
    p.funcs[0].body.remove(drop_position);
    let err = verify_program(&p)
        .expect_err("missing drop must be rejected at exit");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("not consumed at exit"),
        "{err:?}"
    );
}

#[test]
fn unbound_run_worker_stays_rejected() {
    let mut p = owner_program();
    // Remove the worker function and its symbol together: with no
    // participant-parameter function present the policy sweep stays
    // quiet, and the run site itself must report the unresolvable
    // symbol — binding a target by name is the site's job, not a
    // fallback.
    p.funcs.pop();
    p.strings.clear();
    let err = verify_program(&p)
        .expect_err("unresolvable run worker must be rejected");
    assert_eq!(err.code, "E0901", "{err:?}");
    assert!(
        format!("{err:?}").contains("invalid scoped worker symbol"),
        "{err:?}"
    );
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
                Err(e) => panic!("cannot spawn owner-form fixture: {e}"),
            }
        }
    }

    #[test]
    fn owner_form_survives_every_tier_and_runs_natively() {
        for tier in TIERS {
            let mut p = owner_program();
            verify_program(&p).unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let snapshot = p.funcs.clone();
            golda::tiers::optimize_program_with_tier(
                &mut p,
                tier,
                &CpuFeatures::baseline(),
                None,
            )
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            // Reserved metadata trips the independent optimizer fence, so
            // the owner form is preserved by identity at every tier: no
            // transformation, inlining, string rewrite or cache insert may
            // touch the snapshot, and the worker symbol binding survives by
            // construction. Final verification repeats every check.
            assert_eq!(p.funcs, snapshot, "{tier:?} must preserve the snapshot");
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
                "golda-futex-owner-{}-{}",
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
                    panic!("{tier:?}: owner-form fixture timed out");
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            let _ = fs::remove_file(&path);
            assert_eq!(
                status.code(),
                Some(0),
                "{tier:?}: owner-form fixture failed ({status:?})"
            );
        }
    }
}
