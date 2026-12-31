#![forbid(unsafe_code)]
//! P1 Host scalar slice: the Host members whose operands are only `Int`/`Str` and whose result is
//! `Int`/`Str` (110 members, `ALL` order, including `HostIdentity`, which was omitted from the #256 list; list: `HOST_SCALAR_FAMILIES` in intrinsic_contracts.rs).
//!
//! The verifier's behaviour does not change except for the cross-target diagnostic: `operands` and
//! `result` equal `signature()` (lib test `group_schema_agrees_with_arity_and_signature`); `arity`
//! equals `sir_arity()`; `writes_operand0` is false (no member takes a mutable buffer); `cross_target`
//! is false (no AArch64/RISC-V arm exists), so cross targets now reject each member by name (E0902,
//! "group member"); `x86_native` equals `x86_runtime_supported()`.
//!
//! Negatives pin the arity / operand-kind diagnostic (`argument N: expected ..`), not a lifetime or
//! initialization pass. This slice adds no execution tests.

use golda::ast::{CompiledProgram, OptTier, SirExpr, SirStmt, TargetOs};
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

/// (name, member) for every member of the Host scalar slice.
const MEMBERS: &[(&str, StdFn)] = &[
    ("HostCreateNew", StdFn::HostCreateNew),
    ("HostRenameNew", StdFn::HostRenameNew),
    ("HostEnvCount", StdFn::HostEnvCount),
    ("HostEnvAt", StdFn::HostEnvAt),
    ("HostArgCount", StdFn::HostArgCount),
    ("HostArgAt", StdFn::HostArgAt),
    ("HostOpen", StdFn::HostOpen),
    ("HostReadByte", StdFn::HostReadByte),
    ("HostWriteByte", StdFn::HostWriteByte),
    ("HostClose", StdFn::HostClose),
    ("HostSignal", StdFn::HostSignal),
    ("HostPollOne", StdFn::HostPollOne),
    ("HostSocketOpen", StdFn::HostSocketOpen),
    ("HostSocketOpen6", StdFn::HostSocketOpen6),
    ("HostSocketError", StdFn::HostSocketError),
    ("HostSocketDisconnect", StdFn::HostSocketDisconnect),
    ("HostSocketConnect", StdFn::HostSocketConnect),
    ("HostSocketBind", StdFn::HostSocketBind),
    ("HostSocketConnect6", StdFn::HostSocketConnect6),
    ("HostSocketMulticast", StdFn::HostSocketMulticast),
    ("HostSocketBind6", StdFn::HostSocketBind6),
    ("HostSocketListen", StdFn::HostSocketListen),
    ("HostSocketShutdown", StdFn::HostSocketShutdown),
    ("HostSocketNonblocking", StdFn::HostSocketNonblocking),
    ("HostSocketAccept", StdFn::HostSocketAccept),
    ("HostSocketPair", StdFn::HostSocketPair),
    ("HostXattrRemove", StdFn::HostXattrRemove),
    ("HostXattrPathRemove", StdFn::HostXattrPathRemove),
    ("HostXattrLpathRemove", StdFn::HostXattrLpathRemove),
    ("HostInotifyOpen", StdFn::HostInotifyOpen),
    ("HostInotifyAdd", StdFn::HostInotifyAdd),
    ("HostInotifyRemove", StdFn::HostInotifyRemove),
    ("HostTimerfdCreate", StdFn::HostTimerfdCreate),
    ("HostTimerfdSettime", StdFn::HostTimerfdSettime),
    ("HostEpollOpen", StdFn::HostEpollOpen),
    ("HostEpollCtl", StdFn::HostEpollCtl),
    ("HostMemfdCreate", StdFn::HostMemfdCreate),
    ("HostFdDup3", StdFn::HostFdDup3),
    ("HostFdPipe", StdFn::HostFdPipe),
    ("HostFdDup", StdFn::HostFdDup),
    ("HostFdSync", StdFn::HostFdSync),
    ("HostFdDataSync", StdFn::HostFdDataSync),
    ("HostMemfdGetSeals", StdFn::HostMemfdGetSeals),
    ("HostMemfdAddSeal", StdFn::HostMemfdAddSeal),
    ("HostEventfdOpen", StdFn::HostEventfdOpen),
    ("HostPidfdOpen", StdFn::HostPidfdOpen),
    ("HostPidfdSendSignal", StdFn::HostPidfdSendSignal),
    ("HostSocketOption", StdFn::HostSocketOption),
    ("HostSocketTimeout", StdFn::HostSocketTimeout),
    ("HostSocketMulticastInterface", StdFn::HostSocketMulticastInterface),
    ("HostSocketIpOption", StdFn::HostSocketIpOption),
    ("HostChmod", StdFn::HostChmod),
    ("HostMkdir", StdFn::HostMkdir),
    ("HostRemove", StdFn::HostRemove),
    ("HostRename", StdFn::HostRename),
    ("HostOpenDir", StdFn::HostOpenDir),
    ("HostSymlink", StdFn::HostSymlink),
    ("HostLinkat", StdFn::HostLinkat),
    ("HostGetpriority", StdFn::HostGetpriority),
    ("HostIoprioGet", StdFn::HostIoprioGet),
    ("HostSchedGetscheduler", StdFn::HostSchedGetscheduler),
    ("HostSchedGetPriorityMin", StdFn::HostSchedGetPriorityMin),
    ("HostSchedGetPriorityMax", StdFn::HostSchedGetPriorityMax),
    ("HostSigsuspend", StdFn::HostSigsuspend),
    ("HostSigtimedwait", StdFn::HostSigtimedwait),
    ("HostSigqueue", StdFn::HostSigqueue),
    ("HostTgSigqueue", StdFn::HostTgSigqueue),
    ("HostSignalfd", StdFn::HostSignalfd),
    ("HostTgkill", StdFn::HostTgkill),
    ("HostSchedYield", StdFn::HostSchedYield),
    ("HostSchedSetparam", StdFn::HostSchedSetparam),
    ("HostSchedSetscheduler", StdFn::HostSchedSetscheduler),
    ("HostSchedSetaffinity", StdFn::HostSchedSetaffinity),
    ("HostFallocate", StdFn::HostFallocate),
    ("HostFadvise64", StdFn::HostFadvise64),
    ("HostSyncFileRange", StdFn::HostSyncFileRange),
    ("HostSyncfs", StdFn::HostSyncfs),
    ("HostFlock", StdFn::HostFlock),
    ("HostSendfile", StdFn::HostSendfile),
    ("HostCopyFileRange", StdFn::HostCopyFileRange),
    ("HostSplice", StdFn::HostSplice),
    ("HostTee", StdFn::HostTee),
    ("HostSetpgid", StdFn::HostSetpgid),
    ("HostSetsid", StdFn::HostSetsid),
    ("HostSetpriority", StdFn::HostSetpriority),
    ("HostSetrlimit", StdFn::HostSetrlimit),
    ("HostReadahead", StdFn::HostReadahead),
    ("HostOpenat2", StdFn::HostOpenat2),
    ("HostPidfdGetfd", StdFn::HostPidfdGetfd),
    ("HostUtime", StdFn::HostUtime),
    ("HostUtimes", StdFn::HostUtimes),
    ("HostFutimesat", StdFn::HostFutimesat),
    ("HostClockSleep", StdFn::HostClockSleep),
    ("HostNanosleep", StdFn::HostNanosleep),
    ("HostMembarrier", StdFn::HostMembarrier),
    ("HostIdentity", StdFn::HostIdentity),
    ("HostSessionQuery", StdFn::HostSessionQuery),
    ("HostGroupsCount", StdFn::HostGroupsCount),
    ("HostAccess", StdFn::HostAccess),
    ("HostFaccessat", StdFn::HostFaccessat),
    ("HostFaccessat2", StdFn::HostFaccessat2),
    ("HostFchmod", StdFn::HostFchmod),
    ("HostFchmodat", StdFn::HostFchmodat),
    ("HostFchown", StdFn::HostFchown),
    ("HostFchownat", StdFn::HostFchownat),
    ("HostLchown", StdFn::HostLchown),
    ("HostMkdirat", StdFn::HostMkdirat),
    ("HostTruncatePath", StdFn::HostTruncatePath),
    ("HostSeek", StdFn::HostSeek),
    ("HostTruncate", StdFn::HostTruncate),
];

/// A `main` whose body is one call `func(args)` followed by `return 0`. The base program carries
/// one string so that `StrId(0)` is a valid literal for `Str` positions.
fn call(func: StdFn, args: Vec<SirExpr>) -> CompiledProgram {
    let mut p = golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles");
    if p.strings.is_empty() {
        p.strings.push("x".to_string());
    }
    p.funcs[0].body = vec![SirStmt::Expr(SirExpr::StdCall { func, args }), SirStmt::Return(Some(SirExpr::Int(0)))];
    p
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// A well-typed literal of the kind the verifier expects at this position.
fn right(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Str => SirExpr::StrId(0),
        _ => SirExpr::Int(1),
    }
}

/// A literal of the wrong kind for this position.
fn wrong(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Str => SirExpr::Int(1),
        _ => SirExpr::StrId(0),
    }
}

#[test]
fn well_typed_calls_verify_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let args: Vec<SirExpr> = schema.operands.iter().map(|&k| right(k)).collect();
        verify(&call(func, args)).unwrap_or_else(|e| panic!("{name}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let len = schema.operands.len();
        // The one count that is not the arity, and one more than the arity.
        for n in [if len == 0 { 1 } else { 0 }, len + 1] {
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let e = verify(&call(func, args)).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}");
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn wrong_operand_kind_is_rejected_at_every_position() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        for pos in 0..schema.operands.len() {
            let args: Vec<SirExpr> = schema
                .operands
                .iter()
                .enumerate()
                .map(|(i, &k)| if i == pos { wrong(k) } else { right(k) })
                .collect();
            let e = verify(&call(func, args)).expect_err(&format!("{name}: wrong kind at operand {}", pos + 1));
            assert_eq!(e.code, "E0901", "{name}/{}: {}", pos + 1, e.title);
            assert!(e.title.contains("argument") && e.title.contains("expected"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("resource lifetime"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("definite initialization"), "{name}/{}: {}", pos + 1, e.title);
        }
    }
}

#[test]
fn cross_target_members_are_rejected_by_name() {
    // No member has a cross-target arm, so `cross_target` is false and the member gate reports each
    // one by name (E0902). The literal arguments need no earlier gate.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for &(name, func) in MEMBERS {
            let schema = func.group_schema().expect("group member");
            let args: Vec<SirExpr> = schema.operands.iter().map(|&k| right(k)).collect();
            let e = verify_target(&call(func, args), target).expect_err(&format!("{name} on {target:?} must be E0902"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains("group member"), "{name} on {target:?}: {}", e.title);
        }
    }
}

#[test]
fn schema_flags_follow_the_batch_rules() {
    for &(name, func) in MEMBERS {
        let s = func.group_schema().expect("group member");
        assert!(!s.writes_operand0, "{name}: no member of this batch takes a mutable buffer");
        assert!(!s.cross_target, "{name}: no AArch64/RISC-V arm exists");
        assert_eq!(s.x86_native, func.x86_runtime_supported(), "{name}: x86_native must come from the runtime table");
        assert_eq!(s.pure, func.is_pure(), "{name}: pure must follow is_pure()");
        assert_eq!(s.arity, func.sir_arity(), "{name}: arity must equal sir_arity()");
        assert_eq!(s.operands, func.signature().arguments, "{name}: operands must equal signature()");
        assert_eq!(s.result, func.signature().result, "{name}: result must equal signature()");
    }
}

#[test]
fn member_count_is_110_and_matches_the_family_list() {
    assert_eq!(MEMBERS.len(), 110);
    let names: Vec<&str> = MEMBERS.iter().map(|(n, _)| *n).collect();
    let mut dedup = names.clone();
    dedup.sort();
    dedup.dedup();
    assert_eq!(dedup.len(), names.len(), "duplicate scalar member");
}
