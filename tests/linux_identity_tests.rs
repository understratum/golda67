#![forbid(unsafe_code)]
//! Process identity and resource queries: `std.os.getuid`, `geteuid`,
//! `getgid`, `getegid`, `getppid`, `gettid`, `getpgrp`, `getpgid`,
//! `getsid`, `getresuid`, `getresgid`, `getgroups`, `getgroups_count`,
//! `getrlimit`, `getrusage` (read-only; no setters).
//!
//! Coverage: catalog exports, target gate (Linux x86-64 only), source-level
//! type/arity rejection, raw-SIR intrinsic contracts (arity, types, target,
//! lifetime), native O0-O3 value contracts against real kernel answers
//! (baked expectations from the harness), locally rejected raw arguments
//! returning -EINVAL, and a count-only ptrace pass proving locally
//! rejected arguments issue no syscall. Injection evidence is kept
//! strictly separate from the real-kernel runs: this file never forges a
//! syscall result.

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

/// Native value-contract program. Expectations that depend on the ambient
/// process are baked in by the caller through the `__*__` tokens:
/// `__REAPED_PID__` — a pid whose child was spawned and reaped before the
/// program runs (so the kernel must answer ESRCH), `__GROUPS_LEN__` /
/// `__GROUPS_ARR__` — the exact supplementary group list from
/// `python3 os.getgroups()` (same kernel order, set cannot change without
/// privileged setgroups), `__RLIMIT_CUR__` / `__RLIMIT_MAX__` —
/// `resource.getrlimit(RLIMIT_NOFILE)`.
const NATIVE_TEMPLATE: &str = r#"
fn check_ids() -> int {
    let uid = std.os.getuid()
    if uid < 0 { return 70 }
    let euid = std.os.geteuid()
    if euid < 0 { return 71 }
    let gid = std.os.getgid()
    if gid < 0 { return 72 }
    let egid = std.os.getegid()
    if egid < 0 { return 73 }
    let ppid = std.os.getppid()
    if ppid < 1 { return 74 }
    let tid = std.os.gettid()
    if tid < 1 { return 75 }
    let pgrp = std.os.getpgrp()
    if pgrp < 1 { return 76 }
    match std.os.getresuid() {
        Result::Err(_) => return 77,
        Result::Ok(ids) => {
            // real == getuid and effective == geteuid are the same
            // kernel values by definition. saved is NOT assumed equal to
            // real: after a privilege transition the saved uid may
            // legitimately differ, so only the decode sanity (u32 never
            // negative) is checked.
            if ids.real != uid { return 78 }
            if ids.effective != euid { return 79 }
            if ids.saved < 0 { return 80 }
        }
    }
    match std.os.getresgid() {
        Result::Err(_) => return 81,
        Result::Ok(ids) => {
            if ids.real != gid { return 82 }
            if ids.effective != egid { return 83 }
        }
    }
    let mut twelve: [u8;12] = [u8(0);12]
    let bad_kind = linux_host_res_ids(7, &mut twelve)
    if bad_kind != -22 { return 84 }
    let mut wrong: [u8;16] = [u8(0);16]
    let bad_len = linux_host_res_ids(0, &mut wrong)
    if bad_len != -22 { return 85 }
    let raw_gid = linux_host_res_ids(1, &mut twelve)
    if raw_gid != 0 { return 86 }
    let decoded = i64(twelve[0]) | (i64(twelve[1]) << 8) | (i64(twelve[2]) << 16) | (i64(twelve[3]) << 24)
    if decoded != gid { return 87 }
    return 0
}

// Negative window, split out of check_session to keep each function
// within the borrow-state budget: the source-callable raw helper must
// reject every out-of-window pid locally with -EINVAL and issue no
// syscall. The kernel would silently truncate wide negatives (both
// -2^32 and -2^32+live_pid resolve through truncation) and answers
// ESRCH, not EINVAL, for in-range negatives like -1 - so none of
// these values may ever reach a syscall.
fn check_session_neg(reaped: int) -> int {
    let mut n = linux_host_session_query(0, -1)
    if n != -22 { return 211 }
    n = linux_host_session_query(1, -1)
    if n != -22 { return 212 }
    n = linux_host_session_query(0, -2147483649)
    if n != -22 { return 213 }
    n = linux_host_session_query(1, -2147483649)
    if n != -22 { return 214 }
    n = linux_host_session_query(0, -4294967296)
    if n != -22 { return 215 }
    n = linux_host_session_query(1, -4294967296)
    if n != -22 { return 216 }
    n = linux_host_session_query(0, -4294967296 + reaped)
    if n != -22 { return 217 }
    n = linux_host_session_query(1, -4294967296 + reaped)
    if n != -22 { return 218 }
    // The public facades reject the same window locally as well.
    match std.os.getpgid(-1) {
        Result::Ok(_) => return 219,
        Result::Err(e) => { if e != -22 { return 220 } }
    }
    match std.os.getsid(-1) {
        Result::Ok(_) => return 221,
        Result::Err(e) => { if e != -22 { return 222 } }
    }
    match std.os.getpgid(-2147483649) {
        Result::Ok(_) => return 223,
        Result::Err(e) => { if e != -22 { return 224 } }
    }
    match std.os.getsid(-2147483649) {
        Result::Ok(_) => return 225,
        Result::Err(e) => { if e != -22 { return 226 } }
    }
    match std.os.getpgid(-4294967296) {
        Result::Ok(_) => return 227,
        Result::Err(e) => { if e != -22 { return 228 } }
    }
    match std.os.getsid(-4294967296) {
        Result::Ok(_) => return 229,
        Result::Err(e) => { if e != -22 { return 230 } }
    }
    match std.os.getpgid(-4294967296 + reaped) {
        Result::Ok(_) => return 231,
        Result::Err(e) => { if e != -22 { return 232 } }
    }
    match std.os.getsid(-4294967296 + reaped) {
        Result::Ok(_) => return 233,
        Result::Err(e) => { if e != -22 { return 234 } }
    }
    return 0
}

fn check_session(reaped: int) -> int {
    let pgrp = std.os.getpgrp()
    match std.os.getpgid(0) {
        Result::Err(_) => return 90,
        Result::Ok(pg) => { if pg != pgrp { return 91 } }
    }
    match std.os.getsid(0) {
        Result::Err(_) => return 92,
        Result::Ok(sid) => {
            if sid < 1 { return 93 }
            match std.os.getsid(std.os.getppid()) {
                Result::Err(_) => return 94,
                Result::Ok(sid2) => { if sid2 != sid { return 95 } }
            }
        }
    }
    match std.os.getpgid(-1) {
        Result::Ok(_) => return 96,
        Result::Err(e) => { if e != -22 { return 97 } }
    }
    match std.os.getsid(-1) {
        Result::Ok(_) => return 98,
        Result::Err(e) => { if e != -22 { return 99 } }
    }
    // A reaped pid may be recycled by the kernel before these queries
    // run, so ESRCH is asserted only while the identifier stays
    // unallocated; Ok(pid) here means the pid was reused, which is legal.
    match std.os.getpgid(reaped) {
        Result::Ok(_) => { if reaped <= 0 { return 100 } },
        Result::Err(e) => { if e != -3 { return 101 } }
    }
    match std.os.getsid(reaped) {
        Result::Ok(_) => { if reaped <= 0 { return 102 } },
        Result::Err(e) => { if e != -3 { return 103 } }
    }
    let bad_kind = linux_host_session_query(7, 0)
    if bad_kind != -22 { return 104 }
    // pid_t is signed 32-bit: above INT_MAX the kernel would silently
    // truncate and could resolve a different process (2^32 ->0 = self),
    // so every form must reject locally with -EINVAL and no syscall.
    // INT_MAX itself passes the guard; pid_max <= 2^22, so the kernel
    // answers ESRCH for it.
    match std.os.getpgid(2147483647) {
        Result::Ok(_) => return 201,
        Result::Err(e) => { if e != -3 { return 202 } }
    }
    match std.os.getpgid(2147483648) {
        Result::Ok(_) => return 203,
        Result::Err(e) => { if e != -22 { return 204 } }
    }
    match std.os.getsid(4294967296) {
        Result::Ok(_) => return 205,
        Result::Err(e) => { if e != -22 { return 206 } }
    }
    match std.os.getpgid(4294967296 + reaped) {
        Result::Ok(_) => return 207,
        Result::Err(e) => { if e != -22 { return 208 } }
    }
    let raw_above = linux_host_session_query(0, 2147483648)
    if raw_above != -22 { return 209 }
    let raw_wrapped = linux_host_session_query(1, 4294967296)
    if raw_wrapped != -22 { return 210 }
    let neg = check_session_neg(reaped)
    if neg != 0 { return neg }
    return 0
}

fn check_groups(exp_count: int) -> int {
    // NGROUPS_MAX (65536) slots: the fill must succeed for any ambient
    // supplementary set, so no fixed small-count assumption is made.
    let mut out: [u8;262144] = [u8(0);262144]
    match std.os.getgroups_count() {
        Result::Err(_) => return 110,
        Result::Ok(cnt) => {
            if cnt != exp_count { return 111 }
            if cnt < 0 or cnt > 65536 { return 112 }
        }
    }
    match std.os.getgroups(&mut out) {
        Result::Err(_) => return 113,
        Result::Ok(n) => {
            if n != exp_count { return 114 }
            let exp: [int;__GROUPS_LEN__] = [__GROUPS_ARR__]
            for i in 0..n {
                let j = i * 4
                let gid = i64(get_or(out, j, u8(0))) | (i64(get_or(out, j + 1, u8(0))) << 8) | (i64(get_or(out, j + 2, u8(0))) << 16) | (i64(get_or(out, j + 3, u8(0))) << 24)
                if gid != get_or(exp, i, -1) { return 115 }
            }
        }
    }
    let over = linux_host_groups(65537, &mut out)
    if over != -22 { return 116 }
    let negative = linux_host_groups(-1, &mut out)
    if negative != -22 { return 117 }
    return 0
}

fn check_rlimit(baked_cur: int, baked_max: int) -> int {
    match std.os.getrlimit(RlimitKind::Nofile) {
        Result::Err(_) => return 120,
        Result::Ok(lim) => {
            if lim.cur != baked_cur { return 121 }
            if lim.max != baked_max { return 122 }
        }
    }
    let mut raw: [u8;16] = [u8(0);16]
    let bad_resource = linux_host_rlimit(16, &mut raw)
    if bad_resource != -22 { return 123 }
    let ok_read = linux_host_rlimit(7, &mut raw)
    if ok_read != 0 { return 124 }
    return 0
}

fn check_rusage() -> int {
    match std.os.getrusage() {
        Result::Err(_) => return 130,
        Result::Ok(first) => {
            if first.maxrss_kb < 0 { return 131 }
            if first.user_us < 0 { return 132 }
            if first.sys_us < 0 { return 133 }
            match std.os.getrusage() {
                Result::Err(_) => return 134,
                Result::Ok(second) => {
                    if second.user_us < first.user_us { return 135 }
                    if second.sys_us < first.sys_us { return 136 }
                }
            }
        }
    }
    let mut raw: [u8;144] = [u8(0);144]
    let bad_who = linux_host_rusage(1, &mut raw)
    if bad_who != -22 { return 137 }
    let mut short: [u8;16] = [u8(0);16]
    let bad_len = linux_host_rusage(0, &mut short)
    if bad_len != -22 { return 138 }
    let mut exact: [u8;144] = [u8(0);144]
    let ok_read = linux_host_rusage(0, &mut exact)
    if ok_read != 0 { return 139 }
    if exact[32] == u8(0) and exact[33] == u8(0) and exact[34] == u8(0) and exact[35] == u8(0) { return 140 }
    return 0
}

// Orphan-reparent dance roles, selected by the baked __ROLE__ literal:
//0 runs the ordinary value contracts,1 is the middle process (spawns the
// child through the synchronous run and blocks in its exact-PID wait
// until the harness kills it),2 is the orphan child (captures getppid
// while the middle is alive, signals readiness, waits for the parent's
// death, then reports the reaper pid). The harness-side protocol needs
// no sleeps: readiness and the report travel over the inherited stdout
// pipe, and the wait is a bounded spin on the observed parent changing.
fn orphan_middle() -> int {
    let child: [u8;__CHILD_LEN__] = [__CHILD_BYTES__]
    // host_run rejects an empty argument buffer (local -EINVAL) and
    // requires a NUL-terminated one, so argv[0] carries the child path.
    let mut abuf: [u8;512] = [u8(0);512]
    let end = std.os.argv_append(&mut abuf,0,&child).unwrap_or(-1)
    if end < 1 { return 44 }
    let argv: &[u8] = &abuf
    match std.os.run(&child, argv.slice(0,end),0,1,2) {
        Ok(status) => match status {
            ProcessStatus::Exited(code) => { if code != 0 { return 41 } },
            ProcessStatus::Signaled(_) => return 42,
        },
        Err(e) => { return 43 },
    }
    return 0
}
fn orphan_child() -> int {
    let before = std.os.getppid()
    if before < 1 { return 50 }
    let mut mark: [u8;1] = [u8(170)]
    match std.os.write_some(1,&mark,0,1) {
        Ok(n) => { if n != 1 { return 51 } },
        Err(e) => { return 52 },
    }
    let mut after = std.os.getppid()
    let mut spins = 0
    while after == before {
        after = std.os.getppid()
        spins = spins + 1
        if spins > 200000000 { return 54 }
    }
    let mut out: [u8;8] = [u8(0);8]
    out[0] = u8(after & 255)
    out[1] = u8((after >> 8) & 255)
    out[2] = u8((after >> 16) & 255)
    out[3] = u8((after >> 24) & 255)
    out[4] = u8((after >> 32) & 255)
    out[5] = u8((after >> 40) & 255)
    out[6] = u8((after >> 48) & 255)
    out[7] = u8((after >> 56) & 255)
    match std.os.write_some(1,&out,0,8) {
        Ok(n) => { if n != 8 { return 55 } },
        Err(e) => { return 56 },
    }
    return 0
}
fn main() -> int {
    if __ROLE__ == 1 { return orphan_middle() }
    if __ROLE__ == 2 { return orphan_child() }
    let a = check_ids()
    if a != 0 { return a }
    let b = check_session(__REAPED_PID__)
    if b != 0 { return b }
    let c = check_groups(__GROUPS_COUNT__)
    if c != 0 { return c }
    let d = check_rlimit(__RLIMIT_CUR__, __RLIMIT_MAX__)
    if d != 0 { return d }
    let e = check_rusage()
    if e != 0 { return e }
    return 0
}
"#;

/// Replace the bake tokens with concrete literal text.
fn bake(source: &str, reaped: i64, groups: &[i64], rlimit_cur: i64, rlimit_max: i64, role: u8, child: &[u8]) -> String {
    let mut padded: Vec<i64> = groups.to_vec();
    let len = padded.len().max(1);
    padded.resize(len, 0);
    let joined = padded
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    source
        .replace("__REAPED_PID__", &reaped.to_string())
        .replace("__GROUPS_LEN__", &len.to_string())
        .replace("__GROUPS_ARR__", &joined)
        .replace("__GROUPS_COUNT__", &groups.len().to_string())
        .replace("__RLIMIT_CUR__", &rlimit_cur.to_string())
        .replace("__RLIMIT_MAX__", &rlimit_max.to_string())
        .replace("__ROLE__", &role.to_string())
        .replace("__CHILD_LEN__", &child.len().to_string())
        .replace(
            "__CHILD_BYTES__",
            &child.iter().map(|b| format!("u8({b})")).collect::<Vec<_>>().join(","),
        )
}

/// The same program with harmless compile-only expectations: used for the
/// target-gate test, where nothing is executed.
fn bake_for_compile(source: &str) -> String {
    bake(source,999_999, &[3,999],1024,524_288,0,b"/nonexistent-orphan-child")
}

/// The facade guard and the Linux host intrinsic gate reject every
/// non-Linux-x86-64 target with E0902 before any code is emitted. The
/// program exercises all fifteen facades (scalar, Result, buffer and
/// resource forms) plus the raw host helpers.
#[test]
fn identity_is_linux_x86_64_only() {
    let source = bake_for_compile(NATIVE_TEMPLATE);
    compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("linux host must accept: {e:?}"));
    for target in [
        TargetOs::WindowsX86_64,
        TargetOs::BareMetalX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        let error = compile(&source, OptTier::O0, target)
            .err()
            .unwrap_or_else(|| panic!("{target:?} accepted identity fns"));
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
}

/// Facade-level rejections: wrong argument types surface as E0100 while
/// the call is typed, arity slips as E0113 from parse_std_call, and the
/// qualified struct literal without `new` is an unknown std item (E0012).
#[test]
fn identity_facade_type_and_arity_rejections() {
    for (expression, needle) in [
        ("std.os.getrlimit(0)", "E0100"),
        ("std.os.getgroups(0)", "E0100"),
        ("std.os.getpgid(true)", "E0100"),
        ("std.os.getuid(0)", "E0113"),
        ("std.os.getpgid()", "E0113"),
        ("std.os.getrusage(0)", "E0113"),
        ("std.os.getresuid(0,0)", "E0113"),
        ("std.os.ResIds { real:1, effective:1, saved:1 }", "E0012"),
        ("std.os.Rlimit { cur:1, max:1 }", "E0012"),
    ] {
        let source = format!("fn main()->int {{ let result={expression}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_identity_fns_and_types() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in [
        "getuid", "geteuid", "getgid", "getegid", "getppid", "gettid", "getpgrp",
        "getpgid", "getsid", "getresuid", "getresgid", "getgroups", "getgroups_count",
        "getrlimit", "getrusage",
    ] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}");
    }
    for ty in ["ResIds", "Rlimit", "RlimitKind", "Rusage"] {
        assert!(os.exported_types.contains(&ty), "missing std.os type {ty}");
    }
}

/// Raw-SIR negative tests: the intrinsic contracts are enforced by
/// verify_program (E0901) and the target gate by verify_target (E0902).
mod raw_sir {
    use golda::{ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn};

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn e(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
    fn bind(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }
    fn ret() -> SirStmt { SirStmt::Return(Some(i(0))) }
    fn u8_slice() -> Type {
        Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
    }

    fn p(types: Vec<Type>, body: Vec<SirStmt>) -> CompiledProgram {
        let locals = types.into_iter().enumerate().map(|(slot, ty)| {
            let size = ty.byte_size(&[]);
            LocalSlot { name: format!("v{slot}"), ty, qword_count: size.div_ceil(8).max(1) }
        }).collect();
        CompiledProgram {
            funcs: vec![SirFunc {
                name: "main".into(), params: vec![], ret_ty: Type::int(),
                is_pure: false, is_async: false, locals, body, span: Span::new(0, 0),
            }],
            strings: vec![], structs: vec![], enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostIdentity, vec![]),
            (StdFn::HostIdentity, vec![i(0), i(0)]),
            (StdFn::HostSessionQuery, vec![i(0)]),
            (StdFn::HostGroupsCount, vec![i(0)]),
            (StdFn::HostResIds, vec![i(0)]),
            (StdFn::HostRlimit, vec![i(0), i(0), i(0)]),
            (StdFn::HostRusage, vec![i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn argument_types_are_checked() {
        // getresuid wants (int kind, &mut [u8] out): an int buffer is rejected.
        let program = p(vec![], vec![e(c(StdFn::HostResIds, vec![i(0), i(0)])), ret()]);
        let error = verify_program(&program).expect_err("int buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // session query wants (int kind, int pid): a slice pid is rejected.
        let program = p(vec![u8_slice()], vec![e(c(StdFn::HostSessionQuery, vec![i(0), v(0)])), ret()]);
        let error = verify_program(&program).expect_err("slice pid accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // getrlimit wants (int resource, &mut [u8] out): an int buffer is rejected.
        let program = p(vec![], vec![e(c(StdFn::HostRlimit, vec![i(0), i(0)])), ret()]);
        let error = verify_program(&program).expect_err("int rlimit buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // getgroups wants (int slots, &mut [u8] out): a non-mutable view is not
        // expressible here, so the scalar form is the negative instead.
        let program = p(vec![], vec![e(c(StdFn::HostGroups, vec![i(0), i(0)])), ret()]);
        let error = verify_program(&program).expect_err("int groups buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // The slice arrives as a caller parameter, so the verified program is
        // structurally valid and only the target gate can reject it.
        let mut program = p(vec![u8_slice()], vec![
            e(c(StdFn::HostRusage, vec![i(0), v(0)])), ret()]);
        program.funcs[0].params.push(("s".into(), u8_slice(), 0));
        verify_program(&program).expect("linux program must verify");
        verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64] {
            let error = verify_target(&program, target).expect_err("non-linux host accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = verify_target(&program, target).expect_err("experimental abi accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
    }

    #[test]
    fn writing_through_a_freed_owner_is_a_lifetime_error() {
        fn slice() -> Type {
            Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
        }
        fn view(slot: usize) -> SirExpr { c(StdFn::SliceFromBuf, vec![v(slot), i(8)]) }
        fn alloc() -> SirExpr { c(StdFn::AllocBuf, vec![i(8)]) }
        fn free(slot: usize) -> SirStmt { e(c(StdFn::FreeBuf, vec![v(slot)])) }
        let program = p(vec![Type::OwnedBuf, slice()], vec![
            bind(0, alloc()),
            bind(1, view(0)),
            free(0),
            e(c(StdFn::HostGroups, vec![i(1), v(1)])),
            ret(),
        ]);
        let error = verify_program(&program).expect_err("freed buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        assert!(error.title.contains("lifetime") || error.title.contains("ownership"), "{error:?}");
    }
}

/// Real-kernel runs: expectations are baked from the harness (python
/// `os.getgroups()` / `resource.getrlimit`, a spawned-and-reaped child
/// pid). No ptrace injection happens in this module.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{bake, compile, NATIVE_TEMPLATE, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        io::Read,
        os::unix::fs::PermissionsExt,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-identity-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        root
    }

    fn build_and_run(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
        output.status.code().unwrap_or_else(|| panic!("{tier:?}: signal {:?}", output.status))
    }

    fn python_i64s(code: &str) -> Vec<i64> {
        let output = Command::new("python3").arg("-c").arg(code).output()
            .unwrap_or_else(|e| panic!("python3: {e}"));
        assert!(output.status.success(), "python failed: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
            .split_whitespace()
            .map(|token| token.parse().expect("integer from python"))
            .collect()
    }

    /// Bake the ambient expectations once, then run the value contracts at
    /// every tier: scalar identities, res triplets (facade + raw decode),
    /// session queries incl. local -EINVAL and baked ESRCH on a reaped
    /// child, group fill vs the exact python snapshot, rlimit vs the baked
    /// python limits, and rusage values with monotone successive reads.
    #[test]
    fn value_contracts_against_real_kernel_all_tiers() {
        let groups = python_i64s("import os; print(' '.join(map(str, os.getgroups())))");
        let nofile = python_i64s("import resource; r = resource.getrlimit(resource.RLIMIT_NOFILE); print(r[0], r[1])");
        assert_eq!(nofile.len(), 2, "rlimit bake: {nofile:?}");
        let mut child = Command::new("/bin/true").spawn().expect("spawn reaped child");
        let reaped = i64::from(child.id());
        child.wait().expect("reap child");
        let source = bake(NATIVE_TEMPLATE, reaped, &groups, nofile[0], nofile[1],0,b"/nonexistent-orphan-child");
        for tier in TIERS {
            let root = temp_root(&format!("values-{tier:?}"));
            let code = build_and_run(&source, tier, &root);
            assert_eq!(code, 0, "{tier:?}: exit={code}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Deterministic orphan/reparent contract, no sleeps anywhere: the
    /// middle process spawns the orphan child through the synchronous
    /// `run` and blocks in its exact-PID wait; the child captures
    /// `getppid` while that parent is provably alive (it cannot exit
    /// before the child does), writes a readiness byte, and spins —
    /// bounded, never sleeping — until the observed parent changes.
    /// The harness kills the middle after the readiness byte, which
    /// orphans the child into init inside the same PID namespace, and
    /// reads the child's 8-byte little-endian reaper report. Contract
    /// under test: a same-namespace orphan reports init's pid (1), not
    /// 0; 0 is reserved for a parent outside the visible namespace.
    #[test]
    fn orphan_reparent_reports_init_pid_all_tiers() {
        let dummy_child = b"/nonexistent-orphan-child";
        for tier in TIERS {
            let root = temp_root(&format!("orphan-{tier:?}"));
            let child_src = bake(NATIVE_TEMPLATE,999_999,&[3,999],1024,524_288,2,dummy_child);
            let child_art = compile(&child_src, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("orphan child {tier:?}: {e:?}"));
            let child_exe = root.join("exe-orphan-child");
            std::fs::write(&child_exe, child_art.bytes).unwrap();
            std::fs::set_permissions(&child_exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let child_path = child_exe.to_str().expect("utf8 child path").as_bytes();
            let mid_src = bake(NATIVE_TEMPLATE,999_999,&[3,999],1024,524_288,1,child_path);
            let mid_art = compile(&mid_src, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("orphan middle {tier:?}: {e:?}"));
            let mid_exe = root.join("exe-orphan-middle");
            std::fs::write(&mid_exe, mid_art.bytes).unwrap();
            std::fs::set_permissions(&mid_exe, std::fs::Permissions::from_mode(0o700)).unwrap();

            let (mut rep_r, rep_w) = std::io::pipe().expect("report pipe");
            let mut middle = crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&mid_exe)))
                .current_dir(&root)
                .stdin(std::process::Stdio::null())
                .stdout(rep_w)
                .stderr(std::process::Stdio::null())
                , std::path::Path::new(&(&mid_exe)))
                .expect("spawn orphan middle");
            let mut ready = [0u8;1];
            if rep_r.read_exact(&mut ready).is_err() {
                let status = middle.wait().expect("wait middle after eof");
                panic!("{tier:?}: no ready byte; middle status={status:?}");
            }
            assert_eq!(ready[0],170, "{tier:?}: bad ready marker");
            let middle_pid = i64::from(middle.id());
            middle.kill().expect("kill middle");
            let mut report = [0u8;8];
            rep_r.read_exact(&mut report).expect("ppid report");
            let reported = i64::from_le_bytes(report);
            let status = middle.wait().expect("wait middle");
            assert!(!status.success(), "{tier:?}: middle should die from the kill");
            assert_eq!(reported,1, "{tier:?}: orphan ppid (middle pid {middle_pid})");
            assert_ne!(reported, middle_pid, "{tier:?}: still parented to the middle");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

/// Count-only ptrace evidence, strictly separate from the real-kernel
/// runs above: the tracer never forges a result and never pokes memory,
/// it only records which identity/resource syscalls reached the kernel.
/// Locally rejected arguments (negative pid, kind/resource/who out of
/// range, wrong buffer length, oversized slot count) must produce zero
/// syscalls, while the valid raw fills in the same program must appear.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod count_only {
    use super::{compile, TIERS};
    use golda::ast::TargetOs;
    use std::{
        os::unix::fs::PermissionsExt,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    /// Exactly three syscalls reach the kernel: one getuid, one valid
    /// getresgid fill (raw, three consecutive4-byte pointers) and one
    /// getgroups count query (slots == 0, valid for any ambient set).
    /// Everything else in the program is rejected locally, including the
    /// pid_t boundary cases in both facades and the raw helper:
    /// positive (INT_MAX+1, 2^32, 2^32+live pid) and negative
    /// (-1, INT_MIN-1, -2^32, -2^32+live pid), every one rejected
    /// locally with -EINVAL before any register reaches a syscall.
    const COUNT_SOURCE: &str = r#"
fn main() -> int {
    let uid = std.os.getuid()
    if uid < 0 { return 60 }
    match std.os.getpgid(-1) {
        Result::Ok(_) => return 61,
        Result::Err(e) => { if e != -22 { return 62 } }
    }
    match std.os.getsid(-1) {
        Result::Ok(_) => return 63,
        Result::Err(e) => { if e != -22 { return 64 } }
    }
    let mut b16: [u8;16] = [u8(0);16]
    let bad_resource = linux_host_rlimit(16, &mut b16)
    if bad_resource != -22 { return 65 }
    let mut b144: [u8;144] = [u8(0);144]
    let bad_who = linux_host_rusage(1, &mut b144)
    if bad_who != -22 { return 66 }
    let mut b12: [u8;12] = [u8(0);12]
    let bad_kind = linux_host_res_ids(2, &mut b12)
    if bad_kind != -22 { return 67 }
    let mut b12b: [u8;12] = [u8(0);12]
    let ok_res = linux_host_res_ids(0, &mut b12b)
    if ok_res != 0 { return 68 }
    let mut b40: [u8;40] = [u8(0);40]
    let over = linux_host_groups(11, &mut b40)
    if over != -22 { return 69 }
    let bad_session = linux_host_session_query(7, 0)
    if bad_session != -22 { return 70 }
    let mut b16b: [u8;16] = [u8(0);16]
    let short_rusage = linux_host_rusage(0, &mut b16b)
    if short_rusage != -22 { return 71 }
    let mut b40b: [u8;40] = [u8(0);40]
    let ok_groups = linux_host_groups(0, &mut b40b)
    if ok_groups < 0 { return 72 }
    match std.os.getpgid(2147483648) {
        Result::Ok(_) => return 73,
        Result::Err(e) => { if e != -22 { return 74 } }
    }
    match std.os.getsid(4294967296) {
        Result::Ok(_) => return 75,
        Result::Err(e) => { if e != -22 { return 76 } }
    }
    match std.os.getpgid(4294967296 + __SELF__) {
        Result::Ok(_) => return 77,
        Result::Err(e) => { if e != -22 { return 78 } }
    }
    let raw_above = linux_host_session_query(0, 2147483648)
    if raw_above != -22 { return 79 }
    let raw_wrapped = linux_host_session_query(1, 4294967296)
    if raw_wrapped != -22 { return 80 }
    // Negative window, raw helper, both kinds: all local -EINVAL, no
    // syscall may be observed for any of them.
    let neg_raw = linux_host_session_query(0, -1)
    if neg_raw != -22 { return 81 }
    let neg_raw_s = linux_host_session_query(1, -1)
    if neg_raw_s != -22 { return 82 }
    let nmin_raw = linux_host_session_query(0, -2147483649)
    if nmin_raw != -22 { return 83 }
    let nmin_raw_s = linux_host_session_query(1, -2147483649)
    if nmin_raw_s != -22 { return 84 }
    let n32_raw = linux_host_session_query(0, -4294967296)
    if n32_raw != -22 { return 85 }
    let n32_raw_s = linux_host_session_query(1, -4294967296)
    if n32_raw_s != -22 { return 86 }
    let n32p_raw = linux_host_session_query(0, -4294967296 + __SELF__)
    if n32p_raw != -22 { return 87 }
    let n32p_raw_s = linux_host_session_query(1, -4294967296 + __SELF__)
    if n32p_raw_s != -22 { return 88 }
    // Same window through the public facades: still no syscall.
    match std.os.getpgid(-1) {
        Result::Ok(_) => return 89,
        Result::Err(e) => { if e != -22 { return 90 } }
    }
    match std.os.getsid(-1) {
        Result::Ok(_) => return 91,
        Result::Err(e) => { if e != -22 { return 92 } }
    }
    match std.os.getpgid(-2147483649) {
        Result::Ok(_) => return 93,
        Result::Err(e) => { if e != -22 { return 94 } }
    }
    match std.os.getsid(-2147483649) {
        Result::Ok(_) => return 95,
        Result::Err(e) => { if e != -22 { return 96 } }
    }
    match std.os.getpgid(-4294967296) {
        Result::Ok(_) => return 97,
        Result::Err(e) => { if e != -22 { return 98 } }
    }
    match std.os.getsid(-4294967296) {
        Result::Ok(_) => return 99,
        Result::Err(e) => { if e != -22 { return 100 } }
    }
    match std.os.getpgid(-4294967296 + __SELF__) {
        Result::Ok(_) => return 101,
        Result::Err(e) => { if e != -22 { return 102 } }
    }
    match std.os.getsid(-4294967296 + __SELF__) {
        Result::Ok(_) => return 103,
        Result::Err(e) => { if e != -22 { return 104 } }
    }
    return 0
}
"#;

    /// Sorted-key report so the exact JSON string is deterministic.
    const EXPECTED_CALLS: &str = concat!(
        r#"{"calls": {"getegid": 0, "geteuid": 0, "getgid": 0, "getgroups": 1, "#,
        r#""getpgid": 0, "getpgrp": 0, "getppid": 0, "getresgid": 0, "getresuid": 1, "#,
        r#""getrusage": 0, "getsid": 0, "gettid": 0, "getuid": 1, "prlimit64": 0}, "exit": 0}"#);

    #[test]
    fn local_rejections_issue_no_syscall_all_tiers() {
        // __SELF__ is this live test process:4294967296 + pid is still
        // above INT_MAX after truncation-free arithmetic, and must be
        // rejected locally like every other out-of-range pid.
        let source = COUNT_SOURCE.replace("__SELF__", &std::process::id().to_string());
        for tier in TIERS {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "golda-identity-count-{tier:?}-{}-{}",
                std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir(&root).unwrap();
            let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_identity_count_fault.py"))
                .arg(&report)
                .arg(&exe)
                .current_dir(&root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout,
                String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert_eq!(stats, EXPECTED_CALLS, "{tier:?}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
