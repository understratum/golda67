#![forbid(unsafe_code)]
//! P1 Host ByteSlice slice: the 68 Host members that are not in `HOST_SCALAR_FAMILIES` (list:
//! `HOST_NON_SCALAR_FAMILIES` in intrinsic_contracts.rs). 67 have a `ByteSlice` operand; `HostIdentity`
//! is Int -> Int and is included so that the non-scalar Host set is complete.
//!
//! Schema: `operands` and `result` equal `signature()`; `arity` equals `sir_arity()`;
//! `writes_operand0` is true exactly for the eight members whose operand 0 is a mutable `ByteSlice`
//! (the output buffer of getcpu/getcwd/pollmany/pselect/sigpending/sysinfo/times/uname; the source is
//! `signature()` together with `intrinsic_may_write` in sir_effects.rs); `cross_target` is false (no
//! AArch64/RISC-V arm, checked by grep); `x86_native` equals `x86_runtime_supported()`; `pure` is
//! `!writes_operand0 && is_pure()`.
//!
//! Verifier effect: the only new rule is "write through an immutable slice" at operand 0 of the eight
//! writers (sir_verify.rs). Every other operand check is the existing `accepts` check, which does not
//! look at mutability. Cross targets reject each member by name (E0902, "group member").
//!
//! Buffers: `v1`..`v3` are mutable `[u8]` locals from arrays (as in buf_mapped_schema_tests.rs);
//! `ro` is an immutable `[u8]` parameter (as in fat_ptr_schema_tests.rs). Verify-only: no program runs.

use golda::ast::{CompiledProgram, LocalSlot, OptTier, SirExpr, SirStmt, TargetOs, Type};
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

/// (name, member) for every member of the Host non-scalar slice.
const MEMBERS: &[(&str, StdFn)] = &[
    ("HostCapget", StdFn::HostCapget),
    ("HostClockRead", StdFn::HostClockRead),
    ("HostClockRes", StdFn::HostClockRes),
    ("HostEpollPwait", StdFn::HostEpollPwait),
    ("HostEpollPwait2", StdFn::HostEpollPwait2),
    ("HostEpollWait", StdFn::HostEpollWait),
    ("HostFstat", StdFn::HostFstat),
    ("HostFstatat", StdFn::HostFstatat),
    ("HostFstatfs", StdFn::HostFstatfs),
    ("HostGetcpu", StdFn::HostGetcpu),
    ("HostGetcwd", StdFn::HostGetcwd),
    ("HostGetrandom", StdFn::HostGetrandom),
    ("HostGroups", StdFn::HostGroups),
    ("HostLstat", StdFn::HostLstat),
    ("HostPollMany", StdFn::HostPollMany),
    ("HostPread", StdFn::HostPread),
    ("HostPreadv", StdFn::HostPreadv),
    ("HostPreadv2", StdFn::HostPreadv2),
    ("HostPselect", StdFn::HostPselect),
    ("HostPwrite", StdFn::HostPwrite),
    ("HostPwritev", StdFn::HostPwritev),
    ("HostPwritev2", StdFn::HostPwritev2),
    ("HostRead", StdFn::HostRead),
    ("HostReadDir", StdFn::HostReadDir),
    ("HostReadlink", StdFn::HostReadlink),
    ("HostReadv2", StdFn::HostReadv2),
    ("HostResIds", StdFn::HostResIds),
    ("HostRlimit", StdFn::HostRlimit),
    ("HostRun", StdFn::HostRun),
    ("HostRunAt", StdFn::HostRunAt),
    ("HostRusage", StdFn::HostRusage),
    ("HostSchedGetattr", StdFn::HostSchedGetattr),
    ("HostSchedGetparam", StdFn::HostSchedGetparam),
    ("HostSchedRrGetInterval", StdFn::HostSchedRrGetInterval),
    ("HostSchedSetattr", StdFn::HostSchedSetattr),
    ("HostSigProcmask", StdFn::HostSigProcmask),
    ("HostSigpending", StdFn::HostSigpending),
    ("HostSocketLocal", StdFn::HostSocketLocal),
    ("HostSocketPeer", StdFn::HostSocketPeer),
    ("HostSocketRecv", StdFn::HostSocketRecv),
    ("HostSocketRecvFrom", StdFn::HostSocketRecvFrom),
    ("HostSocketRecvMmsg", StdFn::HostSocketRecvMmsg),
    ("HostSocketRecvMsg", StdFn::HostSocketRecvMsg),
    ("HostSocketSend", StdFn::HostSocketSend),
    ("HostSocketSendMmsg", StdFn::HostSocketSendMmsg),
    ("HostSocketSendMsg", StdFn::HostSocketSendMsg),
    ("HostSocketSendTo", StdFn::HostSocketSendTo),
    ("HostStatfs", StdFn::HostStatfs),
    ("HostStatx", StdFn::HostStatx),
    ("HostSysinfo", StdFn::HostSysinfo),
    ("HostTimerfdGettime", StdFn::HostTimerfdGettime),
    ("HostTimes", StdFn::HostTimes),
    ("HostUname", StdFn::HostUname),
    ("HostUtimensat", StdFn::HostUtimensat),
    ("HostVmsplice", StdFn::HostVmsplice),
    ("HostWaitid", StdFn::HostWaitid),
    ("HostWrite", StdFn::HostWrite),
    ("HostWritev2", StdFn::HostWritev2),
    ("HostXattrGet", StdFn::HostXattrGet),
    ("HostXattrList", StdFn::HostXattrList),
    ("HostXattrLpathGet", StdFn::HostXattrLpathGet),
    ("HostXattrLpathList", StdFn::HostXattrLpathList),
    ("HostXattrLpathSet", StdFn::HostXattrLpathSet),
    ("HostXattrPathGet", StdFn::HostXattrPathGet),
    ("HostXattrPathList", StdFn::HostXattrPathList),
    ("HostXattrPathSet", StdFn::HostXattrPathSet),
    ("HostXattrSet", StdFn::HostXattrSet),
    ("HostIdentity", StdFn::HostIdentity),
];

/// The eight writers: operand 0 is a mutable `ByteSlice` (output buffer).
const WRITERS: &[&str] = &[
    "HostGetcpu",
    "HostGetcwd",
    "HostPollMany",
    "HostPselect",
    "HostSigpending",
    "HostSysinfo",
    "HostTimes",
    "HostUname",
];

/// Recorded, not corrected: `is_pure()` marks these pure, so `pure` is true. Two of them write an
/// output buffer at operand 1 (getsockname/getpeername), which `writes_operand0` does not cover; two
/// touch OS state without a buffer. See benchmarks/p1_schemas_host_non_scalar.md.
const PURE_DESPITE_OUTPUT_OR_OS_STATE: &[&str] = &[
    "HostSocketLocal",
    "HostSocketPeer",
    "HostRunAt",
    "HostUtimensat",
];

// Local slots of `main`.
const RO: usize = 0; // param: immutable [u8] (ByteSlice, mutable: false)
const A1: usize = 1; // [u8; 1]
const V1: usize = 2; // mutable [u8] from A1
const A2: usize = 3;
const V2: usize = 4;
const A3: usize = 5;
const V3: usize = 6;

fn byte() -> Type {
    Type::BitInt { signed: false, bits: 8 }
}

fn local(name: &str, ty: Type) -> LocalSlot {
    let qword_count = if matches!(ty, Type::Slice { .. }) { 2 } else { 1 };
    LocalSlot { name: name.into(), ty, qword_count }
}

fn locals() -> Vec<LocalSlot> {
    let arr = || Type::Array(Box::new(byte()), 1);
    let mut_slice = || Type::Slice { elem: Box::new(byte()), mutable: true };
    vec![
        local("ro", Type::Slice { elem: Box::new(byte()), mutable: false }),
        local("a1", arr()),
        local("v1", mut_slice()),
        local("a2", arr()),
        local("v2", mut_slice()),
        local("a3", arr()),
        local("v3", mut_slice()),
    ]
}

/// A `main` with the immutable parameter `ro` (slot 0), the given locals and body, and `return 0`.
fn program(body: Vec<SirStmt>) -> CompiledProgram {
    let mut p = golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles");
    if p.strings.is_empty() {
        p.strings.push("x".to_string());
    }
    let ls = locals();
    p.funcs[0].params = vec![("ro".to_string(), ls[RO].ty.clone(), RO)];
    p.funcs[0].locals = ls;
    let mut full = prefix();
    full.extend(body);
    full.push(SirStmt::Return(Some(SirExpr::Int(0))));
    p.funcs[0].body = full;
    p
}

/// Initializes the three mutable slices so that the call under test sees well-typed values.
fn prefix() -> Vec<SirStmt> {
    let mut out = Vec::new();
    for (a, v) in [(A1, V1), (A2, V2), (A3, V3)] {
        out.push(SirStmt::Let { slot: a, init: SirExpr::ArrayLit { slot: a, elems: vec![SirExpr::Int(0)] } });
        out.push(SirStmt::Let {
            slot: v,
            init: SirExpr::StdCall { func: StdFn::SliceFromArray, args: vec![SirExpr::Var(a), SirExpr::Int(1)] },
        });
    }
    out
}

fn call(func: StdFn, args: Vec<SirExpr>) -> SirStmt {
    SirStmt::Expr(SirExpr::StdCall { func, args })
}

/// Well-typed operands for the member's schema. Mutable slices take v1, v2, v3 in order.
fn right_args(ops: &[ArgKind]) -> Vec<SirExpr> {
    let mut mut_slots = [V1, V2, V3].into_iter();
    ops.iter()
        .map(|&k| match k {
            ArgKind::Int => SirExpr::Int(1),
            ArgKind::Str => SirExpr::StrId(0),
            ArgKind::ByteSlice { mutable: true } => SirExpr::Var(mut_slots.next().expect("at most three mutable buffers")),
            ArgKind::ByteSlice { mutable: false } => SirExpr::Var(RO),
            other => panic!("no well-typed operand is defined for {other:?}"),
        })
        .collect()
}

/// An operand of a kind the position does not accept.
fn wrong(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Int => SirExpr::Bool(true),
        _ => SirExpr::Int(1),
    }
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// Program with no locals, for the cross-target gate test (the member gate runs first).
fn bare(body: Vec<SirStmt>) -> CompiledProgram {
    let mut p = golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles");
    p.funcs[0].locals = Vec::new();
    p.funcs[0].body = body;
    p
}

fn main_with(func: StdFn, args: Vec<SirExpr>) -> CompiledProgram {
    program(vec![call(func, args)])
}

#[test]
fn schema_flags_follow_the_rules() {
    for &(name, func) in MEMBERS {
        let s = func.group_schema().unwrap_or_else(|| panic!("{name}: no group schema"));
        assert_eq!(s.writes_operand0, WRITERS.contains(&name), "{name}: writes_operand0");
        assert!(!s.cross_target, "{name}: no AArch64/RISC-V arm");
        assert_eq!(s.x86_native, func.x86_runtime_supported(), "{name}: x86_native");
        assert_eq!(s.pure, !s.writes_operand0 && func.is_pure(), "{name}: pure");
        assert_eq!(s.arity, func.sir_arity(), "{name}: arity");
        assert_eq!(s.operands, func.signature().arguments, "{name}: operands");
        assert_eq!(s.result, func.signature().result, "{name}: result");
    }
    assert_eq!(MEMBERS.len(), 68);
    assert_eq!(WRITERS.len(), 8);
}

#[test]
fn recorded_pure_flags_are_the_is_pure_table() {
    // Recorded findings, not claims of correctness: is_pure() marks these pure.
    for &name in PURE_DESPITE_OUTPUT_OR_OS_STATE {
        let (_, func) = MEMBERS.iter().find(|(n, _)| *n == name).expect("member");
        assert!(func.group_schema().expect("schema").pure, "{name}: pure follows is_pure()");
    }
}

#[test]
fn well_typed_calls_verify_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let p = main_with(func, right_args(schema.operands));
        verify(&p).unwrap_or_else(|e| panic!("{name}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let len = schema.operands.len();
        for n in [if len == 0 { 1 } else { 0 }, len + 1] {
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let e = verify(&main_with(func, args)).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}: {}", e.title);
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn wrong_operand_kind_is_rejected_at_every_position() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let right = right_args(schema.operands);
        for pos in 0..schema.operands.len() {
            let mut args = right.clone();
            args[pos] = wrong(schema.operands[pos]);
            let e = verify(&main_with(func, args)).expect_err(&format!("{name}: wrong kind at operand {}", pos + 1));
            assert_eq!(e.code, "E0901", "{name}/{}: {}", pos + 1, e.title);
            assert!(e.title.contains("argument") && e.title.contains("expected"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("resource lifetime"), "{name}/{}: {}", pos + 1, e.title);
        }
    }
}

#[test]
fn writer_with_immutable_operand0_is_rejected() {
    // New rule for the eight writers (writes_operand0): an immutable slice at operand 0 is rejected.
    for &name in WRITERS {
        let (_, func) = MEMBERS.iter().find(|(n, _)| *n == name).expect("member");
        let schema = func.group_schema().expect("schema");
        let mut args = right_args(schema.operands);
        args[0] = SirExpr::Var(RO);
        let e = verify(&main_with(*func, args)).expect_err(&format!("{name}: immutable operand 0 must be rejected"));
        assert_eq!(e.code, "E0901", "{name}: {}", e.title);
        // sir_types.rs rejects an immutable operand 0 for some writers first (host output buffer
        // requires a checked mutable u8 slice); the rest reach the writes_operand0 rule in sir_verify.rs.
        assert!(
            e.title.contains("write through an immutable slice") || e.title.contains("requires a checked mutable u8 slice"),
            "{name}: {}",
            e.title
        );
    }
}

/// Members in the `!matches!(func, ..) || mutable` guard of src/sir_types.rs (bulk-I/O arm): these
/// REQUIRE a mutable u8 buffer at operand 1..n; an immutable slice is rejected there.
const IMMUTABLE_REJECTED_AT_OUTPUT: &[&str] = &[
    "HostCapget",
    "HostClockRead",
    "HostClockRes",
    "HostEpollPwait",
    "HostEpollPwait2",
    "HostEpollWait",
    "HostFstat",
    "HostFstatat",
    "HostFstatfs",
    "HostGetrandom",
    "HostGroups",
    "HostLstat",
    "HostRead",
    "HostReadDir",
    "HostReadlink",
    "HostResIds",
    "HostRlimit",
    "HostRusage",
    "HostSchedGetattr",
    "HostSchedGetparam",
    "HostSchedRrGetInterval",
    "HostSocketLocal",
    "HostSocketPeer",
    "HostSocketRecv",
    "HostSocketRecvFrom",
    "HostStatfs",
    "HostStatx",
    "HostTimerfdGettime",
];

#[test]
fn immutable_output_buffers_at_other_positions_follow_sir_types() {
    // Pinned to src/sir_types.rs, bulk-I/O arm guard `!matches!(func, LIST) || mutable`:
    // for LIST members an immutable u8 slice at operand 1..n is rejected with E0901
    // "host bulk I/O requires a checked u8 slice with matching mutability". Other members: verdict
    // recorded (printed), not asserted here; writes_operand0 covers operand 0 only.
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("schema");
        for pos in 1..schema.operands.len() {
            if !matches!(schema.operands[pos], ArgKind::ByteSlice { mutable: true }) {
                continue;
            }
            let mut args = right_args(schema.operands);
            args[pos] = SirExpr::Var(RO);
            let required = IMMUTABLE_REJECTED_AT_OUTPUT.contains(&name);
            match verify(&main_with(func, args)) {
                Ok(()) => {
                    eprintln!("POS_VERDICT {name} operand {} required={required} accepted", pos + 1);
                    assert!(!required, "{name} operand {} accepted an immutable slice but is in the mutable-required list", pos + 1);
                }
                Err(e) => {
                    eprintln!("POS_VERDICT {name} operand {} required={required} code={} title={}", pos + 1, e.code, e.title);
                    if required {
                        assert_eq!(e.code, "E0901", "{name}/{}: {}", pos + 1, e.title);
                        assert!(e.title.contains("host bulk I/O requires a checked u8 slice"), "{name}/{}: {}", pos + 1, e.title);
                    }
                }
            }
        }
    }
}

#[test]
fn cross_target_members_are_rejected_by_name() {
    // Literal operands: the member gate runs before the page-ABI check on the cross path.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for &(name, func) in MEMBERS {
            let schema = func.group_schema().expect("group member");
            let args: Vec<SirExpr> = schema.operands.iter().map(|_| SirExpr::Int(1)).collect();
            let body = vec![call(func, args), SirStmt::Return(Some(SirExpr::Int(0)))];
            let e = verify_target(&bare(body), target).expect_err(&format!("{name} on {target:?} must be E0902"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains(name), "{name} on {target:?}: {}", e.title);
        }
    }
}
