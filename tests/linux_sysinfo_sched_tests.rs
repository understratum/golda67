#![forbid(unsafe_code)]
//! Read-only system information and process/scheduler queries (stage 11):
//! `std.os.getcpu`, `sysinfo`, `times`, `getpriority`, `ioprio_get`,
//! `sched_getscheduler`, `sched_getparam`, `sched_get_priority_min`,
//! `sched_get_priority_max`, `sched_rr_get_interval`, `sched_getattr` and
//! `capget` — twelve pure queries, no setters, no raw syscall escape hatch.
//!
//! Every PID/ID argument is validated on the full 64-bit Golda int
//! (domain `0..=INT_MAX`, 0 = caller) before any narrowing, so no silent
//! truncation to the kernel `int` can alias another process; unknown
//! policy/class/which encodings are closed Golda enums, and at the raw
//! intrinsic layer the host helpers reject out-of-set codes/errors-shaped
//! successes with `-EINVAL`/`-EIO` before the kernel or the caller is
//! touched. Fixed-size kernel records are staged privately by the host
//! helpers and decoded from initialized local bytes by the facades.
//!
//! Coverage: catalog exports, target gate (Linux x86-64 only, E0902),
//! source-level type/arity rejection, irq_safe/pure gates, raw-SIR
//! intrinsic contracts (arity, argument types, target, freed-owner
//! lifetime, forged descriptors, frozen buffers), native O0-O3 value and
//! error-path contracts against the real kernel, injected `-EINTR`
//! retry (the declared policy for idempotent queries), count-only proof
//! that locally rejected arguments issue no syscall, and anomalous
//! results (out-of-range getpriority, unknown scheduler policy code,
//! corrupted sched_attr size, poked capability words).

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

const FACADES: [(&str, &str); 12] = [
    ("getcpu", "std.os.getcpu()"),
    ("sysinfo", "std.os.sysinfo()"),
    ("times", "std.os.times()"),
    ("getpriority", "std.os.getpriority(std.os.PriorityWhich::Process, 0)"),
    ("ioprio_get", "std.os.ioprio_get(std.os.IoPrioWhich::Process, 0)"),
    ("sched_getscheduler", "std.os.sched_getscheduler(0)"),
    ("sched_getparam", "std.os.sched_getparam(0)"),
    ("sched_get_priority_min", "std.os.sched_get_priority_min(std.os.SchedPolicy::Fifo)"),
    ("sched_get_priority_max", "std.os.sched_get_priority_max(std.os.SchedPolicy::Fifo)"),
    ("sched_rr_get_interval", "std.os.sched_rr_get_interval(0)"),
    ("sched_getattr", "std.os.sched_getattr(0)"),
    ("capget", "std.os.capget(0)"),
];

#[test]
fn catalog_exports_stage11_surfaces() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for (name, _) in FACADES {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name} export");
        assert!(golda::std_catalog::catalog_mangled_fn("os", name).is_some(), "missing resolver for std.os.{name}");
    }
    for ty in ["CpuLocation", "SysInfo", "ProcessTimes", "PriorityWhich", "IoPrioWhich", "IoPrioClass", "IoPrioInfo", "SchedPolicy", "SchedPolicyInfo", "SchedAttr", "Capabilities"] {
        assert!(os.exported_types.contains(&ty), "missing std.os type {ty}");
    }
}

/// The facade guard and the Linux host intrinsic gate reject every
/// non-Linux-x86-64 target with E0902 before any code is emitted.
#[test]
fn stage11_facades_are_linux_x86_64_only() {
    for (name, expr) in FACADES {
        let source = format!("fn main()->int {{ let r={expr}\nreturn 0 }}");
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
/// parse_std_call; argument type mismatches (including a bare int where a
/// closed enum is required) surface as E0100.
#[test]
fn facade_type_and_arity_rejections() {
    for (expr, needle) in [
        ("std.os.getcpu(1)", "E0113"),
        ("std.os.sysinfo(0)", "E0113"),
        ("std.os.times(1, 2)", "E0113"),
        ("std.os.getpriority(std.os.PriorityWhich::Process)", "E0113"),
        ("std.os.getpriority(0, 0)", "E0100"),
        ("std.os.ioprio_get(1, 0)", "E0100"),
        ("std.os.sched_get_priority_min(1)", "E0100"),
        ("std.os.sched_getscheduler(true)", "E0100"),
        ("std.os.capget(0, 0)", "E0113"),
        ("std.os.sched_getattr()", "E0113"),
    ] {
        let source = format!("fn main()->int {{ let r={expr}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expr}"));
        assert_eq!(error.code, needle, "{expr}: {error:?}");
    }
}

/// None of the stage-11 queries may run in interrupt context (E0509) or
/// inside a pure function (the intrinsics are impure host effects).
#[test]
fn facades_are_rejected_in_irq_safe_and_pure_functions() {
    for (name, expr) in FACADES {
        let irq = format!("irq_safe fn f()->int {{ let r={expr}\nreturn 0 }}\nfn main()->int {{ return 0 }}");
        let error = compile(&irq, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("{name}: irq_safe accepted"));
        assert_eq!(error.code, "E0509", "{name} irq_safe: {error:?}");
        let pure = format!("pure fn f()->int {{ let r={expr}\nreturn 0 }}\nfn main()->int {{ return 0 }}");
        assert!(compile(&pure, OptTier::O0, TargetOs::LinuxX86_64).is_err(), "{name}: pure accepted");
    }
}

/// Raw-SIR negative tests: intrinsic contracts are enforced by
/// verify_program (E0901), the target gate by verify_target (E0902).
mod raw_sir {
    use golda::{ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn};

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn expr_stmt(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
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

    const SLICE_ONLY: [StdFn; 3] = [StdFn::HostGetcpu, StdFn::HostSysinfo, StdFn::HostTimes];
    const INT_SLICE: [StdFn; 4] = [StdFn::HostSchedGetparam, StdFn::HostSchedRrGetInterval, StdFn::HostSchedGetattr, StdFn::HostCapget];
    const INT_ONLY: [StdFn; 5] = [StdFn::HostGetpriority, StdFn::HostIoprioGet, StdFn::HostSchedGetscheduler, StdFn::HostSchedGetPriorityMin, StdFn::HostSchedGetPriorityMax];

    #[test]
    fn arity_is_checked_for_every_stage11_intrinsic() {
        let mut cases: Vec<(StdFn, Vec<SirExpr>)> = vec![];
        for f in SLICE_ONLY { cases.push((f, vec![])); cases.push((f, vec![i(0), i(0)])); }
        for f in INT_SLICE { cases.push((f, vec![i(0)])); cases.push((f, vec![i(0), i(0), i(0)])); }
        for f in INT_ONLY { cases.push((f, vec![])); cases.push((f, vec![i(0), i(0), i(0)])); }
        // The two-intrinsic queries take exactly two ints.
        cases.push((StdFn::HostGetpriority, vec![i(0)]));
        cases.push((StdFn::HostIoprioGet, vec![i(0)]));
        for (func, args) in cases {
            let program = p(vec![], vec![expr_stmt(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn argument_types_are_checked() {
        // Slice-only intrinsics reject an int buffer.
        for f in SLICE_ONLY {
            let program = p(vec![], vec![expr_stmt(c(f, vec![i(0)])), ret()]);
            let error = verify_program(&program).expect_err("int buffer accepted");
            assert_eq!(error.code, "E0901", "{f:?}: {error:?}");
        }
        // Int+slice intrinsics reject a slice pid / int buffer.
        for f in INT_SLICE {
            let program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![v(0), v(0)])), ret()]);
            assert_eq!(verify_program(&program).expect_err("slice pid accepted").code, "E0901", "{f:?}");
            let program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![i(0), i(0)])), ret()]);
            assert_eq!(verify_program(&program).expect_err("int buffer accepted").code, "E0901", "{f:?}");
        }
        // Scalar intrinsics reject slice arguments.
        for f in INT_ONLY {
            let program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![v(0)])), ret()]);
            assert_eq!(verify_program(&program).expect_err("slice scalar accepted").code, "E0901", "{f:?}");
        }
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // Buffers arrive as caller parameters, so the programs are
        // structurally valid and only the target gate can reject them.
        let mut programs: Vec<(StdFn, CompiledProgram)> = vec![];
        for f in SLICE_ONLY {
            let mut program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![v(0)])), ret()]);
            program.funcs[0].params.push(("s".into(), u8_slice(), 0));
            programs.push((f, program));
        }
        for f in INT_SLICE {
            let mut program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![i(0), v(0)])), ret()]);
            program.funcs[0].params.push(("s".into(), u8_slice(), 0));
            programs.push((f, program));
        }
        for f in INT_ONLY {
            let args = if matches!(f, StdFn::HostGetpriority | StdFn::HostIoprioGet) { vec![i(0), i(0)] } else { vec![i(0)] };
            let program = p(vec![], vec![expr_stmt(c(f, args)), ret()]);
            programs.push((f, program));
        }
        for (func, program) in programs {
            verify_program(&program).expect("linux program must verify");
            verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
            for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
                let error = verify_target(&program, target).expect_err("non-linux host accepted");
                assert_eq!(error.code, "E0902", "{func:?} {target:?}: {error:?}");
            }
        }
    }

    #[test]
    fn writing_through_a_freed_owner_is_a_lifetime_error() {
        fn slice() -> Type {
            Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
        }
        fn view(slot: usize) -> SirExpr { c(StdFn::SliceFromBuf, vec![v(slot), i(8)]) }
        fn alloc() -> SirExpr { c(StdFn::AllocBuf, vec![i(8)]) }
        fn free(slot: usize) -> SirStmt { expr_stmt(c(StdFn::FreeBuf, vec![v(slot)])) }
        for f in SLICE_ONLY {
            let program = p(vec![Type::OwnedBuf, slice()], vec![
                bind(0, alloc()), bind(1, view(0)), free(0),
                expr_stmt(c(f, vec![v(1)])), ret(),
            ]);
            let error = verify_program(&program).expect_err("freed buffer accepted");
            assert_eq!(error.code, "E0901", "{f:?}: {error:?}");
            assert!(error.title.contains("lifetime") || error.title.contains("ownership"), "{f:?}: {error:?}");
        }
        for f in INT_SLICE {
            let program = p(vec![Type::OwnedBuf, slice()], vec![
                bind(0, alloc()), bind(1, view(0)), free(0),
                expr_stmt(c(f, vec![i(0), v(1)])), ret(),
            ]);
            let error = verify_program(&program).expect_err("freed buffer accepted");
            assert_eq!(error.code, "E0901", "{f:?}: {error:?}");
        }
    }

    #[test]
    fn forged_descriptors_are_rejected() {
        // A fat pointer forged from a raw integer must not be usable as a
        // host output buffer for any slice-taking stage-11 intrinsic.
        let forged = || c(StdFn::FatPtrMake, vec![i(4096), i(8)]);
        for f in SLICE_ONLY {
            let program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![forged()])), ret()]);
            assert_eq!(verify_program(&program).expect_err("forged buffer accepted").code, "E0901", "{f:?}");
        }
        for f in INT_SLICE {
            let program = p(vec![u8_slice()], vec![expr_stmt(c(f, vec![i(0), forged()])), ret()]);
            assert_eq!(verify_program(&program).expect_err("forged buffer accepted").code, "E0901", "{f:?}");
        }
    }

    #[test]
    fn writing_a_frozen_shared_buffer_is_rejected() {
        // While a shared borrow of the buffer object is live, a host query
        // must not write through an alias of the same object.
        for (f, args) in SLICE_ONLY.iter().map(|f| (*f, vec![v(1)]))
            .chain(INT_SLICE.iter().map(|f| (*f, vec![i(0), v(1)])))
        {
            let program = p(vec![Type::OwnedBuf, u8_slice(), u8_slice(), Type::int()], vec![
                bind(0, c(StdFn::AllocBuf, vec![i(8)])),
                bind(1, c(StdFn::SliceFromBuf, vec![v(0), i(8)])),
                bind(2, c(StdFn::SharedBorrow, vec![v(1)])),
                expr_stmt(c(f, args)),
                bind(3, c(StdFn::SliceLen, vec![v(2)])),
                ret(),
            ]);
            let error = verify_program(&program).expect_err("frozen buffer accepted");
            assert_eq!(error.code, "E0901", "{f:?}: {error:?}");
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{compile, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        os::unix::fs::PermissionsExt,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-stage11-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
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
        output.status.code().unwrap_or_else(|| panic!("{tier:?}: signal {:?}", output.status))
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

    /// Value contract against the real kernel at every tier: range and
    /// cross-query consistency invariants that hold for any process, plus
    /// per-policy static priority bounds. Distinct return codes locate the
    /// failing check; 1000-errno surfaces an unexpected Err.
    #[test]
    fn values_are_consistent_with_the_kernel_all_tiers() {
        // Part 1: system information (getcpu/sysinfo/times).
        let info = r#"
fn main() -> int {
    match std.os.getcpu() {
        Result::Err(e) => return 1000 - e,
        Result::Ok(loc) => {
            if loc.cpu < 0 or loc.cpu > 65535 { return 10 }
            if loc.node < 0 or loc.node > 1023 { return 11 }
        }
    }
    match std.os.sysinfo() {
        Result::Err(e) => return 1000 - e,
        Result::Ok(s) => {
            if s.total_ram <= 0 { return 20 }
            if s.free_ram < 0 or s.free_ram > s.total_ram { return 21 }
            if s.memory_unit < 1 { return 22 }
            if s.processes <= 0 { return 23 }
            if s.load1 < 0 or s.load5 < 0 or s.load15 < 0 { return 24 }
            if s.uptime_seconds < 0 { return 25 }
            if s.total_swap < 0 or s.free_swap < 0 or s.free_swap > s.total_swap { return 26 }
            if s.shared_ram < 0 or s.buffer_ram < 0 { return 27 }
            if s.total_high_memory < 0 or s.free_high_memory < 0 { return 28 }
        }
    }
    match std.os.times() {
        Result::Err(e) => return 1000 - e,
        Result::Ok(t) => {
            if t.elapsed_ticks < 0 { return 30 }
            if t.user_ticks < 0 or t.system_ticks < 0 { return 31 }
            if t.children_user_ticks < 0 or t.children_system_ticks < 0 { return 32 }
        }
    }
    return 0
}
"#;
        run_all_tiers("values-info", info);
        // Part 2: priority queries (getpriority/ioprio_get).
        let prio = r#"
fn main() -> int {
    match std.os.getpriority(std.os.PriorityWhich::Process, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => { if n < -20 or n > 19 { return 40 } }
    }
    match std.os.getpriority(std.os.PriorityWhich::ProcessGroup, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => { if n < -20 or n > 19 { return 41 } }
    }
    match std.os.getpriority(std.os.PriorityWhich::User, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => { if n < -20 or n > 19 { return 42 } }
    }
    match std.os.ioprio_get(std.os.IoPrioWhich::Process, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => {
            if v.level < 0 or v.level > 7 { return 50 }
            if v.hint < 0 or v.hint > 1023 { return 51 }
        }
    }
    match std.os.ioprio_get(std.os.IoPrioWhich::ProcessGroup, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v.level > 7 { return 52 } }
    }
    match std.os.ioprio_get(std.os.IoPrioWhich::User, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v.level > 7 { return 53 } }
    }
    return 0
}
"#;
        run_all_tiers("values-prio", prio);
        // Part 3: scheduler queries cross-checked against each other
        // (getattr nice/policy agree with the scalar queries), capget
        // effective-subset-of-permitted invariant.
        let sched = r#"
fn main() -> int {
    let mut nice_self = 999
    match std.os.getpriority(std.os.PriorityWhich::Process, 0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(n) => { nice_self = n }
    }
    let mut policy_self = SchedPolicy::Other
    match std.os.sched_getscheduler(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(info) => {
            if info.reset_on_fork != 0 and info.reset_on_fork != 1 { return 55 }
            policy_self = info.policy
        }
    }
    match std.os.sched_getparam(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(p) => {
            if policy_self == SchedPolicy::Other and p != 0 { return 56 }
            if p < 0 { return 57 }
        }
    }
    match std.os.sched_rr_get_interval(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(ts) => {
            if ts.seconds != 0 { return 58 }
            if ts.nanoseconds < 0 or ts.nanoseconds >= 1000000000 { return 59 }
        }
    }
    match std.os.sched_getattr(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(a) => {
            if a.size != 56 { return 60 }
            if a.flags != 0 { return 61 }
            if a.nice != nice_self { return 62 }
            if a.policy != policy_self { return 63 }
            if a.util_min < 0 or a.util_min > 1024 { return 64 }
            if a.util_max < 0 or a.util_max > 1024 { return 65 }
            if a.runtime_ns < 0 or a.deadline_ns < 0 or a.period_ns < 0 { return 66 }
            if policy_self == SchedPolicy::Other and a.priority != 0 { return 67 }
        }
    }
    match std.os.capget(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(c) => {
            if c.effective0 < 0 or c.permitted0 < 0 or c.inheritable0 < 0 { return 70 }
            if c.effective1 < 0 or c.permitted1 < 0 or c.inheritable1 < 0 { return 71 }
            if (c.effective0 & c.permitted0) != c.effective0 { return 72 }
            if (c.effective1 & c.permitted1) != c.effective1 { return 73 }
        }
    }
    return 0
}
"#;
        run_all_tiers("values-sched", sched);
    }

    /// Per-policy static bounds: OTHER/BATCH/IDLE are exactly 0..0,
    /// FIFO/RR are 1..99, DEADLINE spans the full int range. These values
    /// are kernel constants, compared here against the documented table.
    #[test]
    fn priority_bounds_match_the_policy_table_all_tiers() {
        let source = r#"
fn check(policy: SchedPolicy, want_min: int, want_max: int) -> int {
    match std.os.sched_get_priority_min(policy) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v != want_min { return 10 } }
    }
    match std.os.sched_get_priority_max(policy) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v != want_max { return 11 } }
    }
    return 0
}
fn main() -> int {
    let r = check(std.os.SchedPolicy::Other, 0, 0)
    if r != 0 { return 10 + r }
    let r = check(std.os.SchedPolicy::Batch, 0, 0)
    if r != 0 { return 20 + r }
    let r = check(std.os.SchedPolicy::Idle, 0, 0)
    if r != 0 { return 30 + r }
    let r = check(std.os.SchedPolicy::Fifo, 1, 99)
    if r != 0 { return 40 + r }
    let r = check(std.os.SchedPolicy::RoundRobin, 1, 99)
    if r != 0 { return 50 + r }
    match std.os.sched_get_priority_min(std.os.SchedPolicy::Deadline) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v != 0 { return 70 } }
    }
    match std.os.sched_get_priority_max(std.os.SchedPolicy::Deadline) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(v) => { if v != 0 and v != 2147483647 { return 71 } }
    }
    return 0
}
"#;
        run_all_tiers("bounds", source);
    }

    /// Error paths: out-of-domain PID/IO arguments are rejected locally
    /// with -EINVAL before any syscall (traced separately in count-only
    /// mode); in-domain but nonexistent targets surface the kernel's
    /// -ESRCH; raw intrinsics reject unknown which/policy codes with
    /// -EINVAL in the helper instead of truncating them to a kernel int.
    #[test]
    fn error_paths_all_tiers() {
        // Part 1: facade range checks (-EINVAL locally) and kernel
        // -ESRCH for in-domain nonexistent targets.
        let facade = r#"
fn main() -> int {
    match std.os.getpriority(std.os.PriorityWhich::Process, -1) {
        Result::Ok(_) => return 10,
        Result::Err(e) => { if e != -22 { return 11 } }
    }
    match std.os.getpriority(std.os.PriorityWhich::User, 2147483648) {
        Result::Ok(_) => return 12,
        Result::Err(e) => { if e != -22 { return 13 } }
    }
    match std.os.getpriority(std.os.PriorityWhich::Process, 2147483647) {
        Result::Ok(_) => return 14,
        Result::Err(e) => { if e != -3 { return 15 } }
    }
    match std.os.ioprio_get(std.os.IoPrioWhich::Process, -1) {
        Result::Ok(_) => return 20,
        Result::Err(e) => { if e != -22 { return 21 } }
    }
    match std.os.ioprio_get(std.os.IoPrioWhich::Process, 2147483647) {
        Result::Ok(_) => return 22,
        Result::Err(e) => { if e != -3 { return 23 } }
    }
    match std.os.sched_getscheduler(-1) {
        Result::Ok(_) => return 30,
        Result::Err(e) => { if e != -22 { return 31 } }
    }
    match std.os.sched_getscheduler(2147483647) {
        Result::Ok(_) => return 32,
        Result::Err(e) => { if e != -3 { return 33 } }
    }
    match std.os.sched_getparam(-1) {
        Result::Ok(_) => return 40,
        Result::Err(e) => { if e != -22 { return 41 } }
    }
    return 0
}
"#;
        run_all_tiers("errors-facade1", facade);
        let facade2 = r#"
fn main() -> int {
    match std.os.sched_getparam(2147483647) {
        Result::Ok(_) => return 42,
        Result::Err(e) => { if e != -3 { return 43 } }
    }
    match std.os.sched_rr_get_interval(-1) {
        Result::Ok(_) => return 50,
        Result::Err(e) => { if e != -22 { return 51 } }
    }
    match std.os.sched_rr_get_interval(2147483647) {
        Result::Ok(_) => return 52,
        Result::Err(e) => { if e != -3 { return 53 } }
    }
    match std.os.sched_getattr(-1) {
        Result::Ok(_) => return 60,
        Result::Err(e) => { if e != -22 { return 61 } }
    }
    match std.os.sched_getattr(2147483647) {
        Result::Ok(_) => return 62,
        Result::Err(e) => { if e != -3 { return 63 } }
    }
    match std.os.capget(-1) {
        Result::Ok(_) => return 70,
        Result::Err(e) => { if e != -22 { return 71 } }
    }
    match std.os.capget(2147483647) {
        Result::Ok(_) => return 72,
        Result::Err(e) => { if e != -3 { return 73 } }
    }
    return 0
}
"#;
        run_all_tiers("errors-facade2", facade2);
        // Part 2: raw intrinsics reject unknown codes/negative ids with
        // -EINVAL in the helper (full 64-bit range check, no truncation).
        let raw = r#"
fn main() -> int {
    if linux_host_sched_get_priority_min(4) != -22 { return 80 }
    if linux_host_sched_get_priority_min(1099511627776) != -22 { return 81 }
    if linux_host_sched_get_priority_max(-1) != -22 { return 82 }
    if linux_host_getpriority(3, 0) != -22 { return 83 }
    if linux_host_getpriority(0, -1) != -22 { return 84 }
    if linux_host_ioprio_get(0, 0) != -22 { return 85 }
    if linux_host_ioprio_get(4, 0) != -22 { return 86 }
    if linux_host_sched_getscheduler(-1) != -22 { return 87 }
    if linux_host_sched_getscheduler(2147483648) != -22 { return 88 }
    if linux_host_ioprio_get(1, 2147483648) != -22 { return 89 }
    return 0
}
"#;
        run_all_tiers("errors-raw", raw);
    }

    /// Injected -EINTR on the first attempt: every stage-11 query is an
    /// idempotent read, so the helpers restart it and the facade succeeds;
    /// the tracer must observe exactly one injection plus the real retry.
    #[test]
    fn injected_eintr_is_retried_all_tiers() {
        let cases: [(&str, &str, &str); 8] = [
            ("309", "getcpu", "match std.os.getcpu() { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("99", "sysinfo", "match std.os.sysinfo() { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("100", "times", "match std.os.times() { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("140", "getpriority", "match std.os.getpriority(std.os.PriorityWhich::Process, 0) { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("143", "sched_getparam", "match std.os.sched_getparam(0) { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("145", "sched_getscheduler", "match std.os.sched_getscheduler(0) { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("315", "sched_getattr", "match std.os.sched_getattr(0) { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
            ("125", "capget", "match std.os.capget(0) { Result::Err(e) => return 1000 - e, Result::Ok(_) => {} }"),
        ];
        for (num, name, body) in cases {
            let source = format!("fn main() -> int {{\n    {body}\n    return 0\n}}");
            for tier in TIERS {
                let flag = format!("--syscall={num}");
                let (code, report) = traced(&format!("eintr-{name}"), tier, &source, &[&flag]);
                assert_eq!(code, 0, "{name} {tier:?}: exit={code} report={report}");
                assert_eq!(count_in(&report, "injected", name), 1, "{name} {tier:?}: {report}");
                let calls = count_in(&report, "calls", name);
                assert!(calls >= 2, "{name} {tier:?}: expected retry, calls={calls} report={report}");
            }
        }
    }

    /// Count-only: programs whose arguments are all rejected locally
    /// (facade range checks and helper closed-set checks) must not reach
    /// the kernel at all.
    #[test]
    fn locally_rejected_arguments_issue_no_syscall() {
        let source = r#"
fn main() -> int {
    match std.os.getpriority(std.os.PriorityWhich::Process, -1) { Result::Ok(_) => return 10, Result::Err(_) => {} }
    match std.os.sched_getscheduler(-1) { Result::Ok(_) => return 11, Result::Err(_) => {} }
    match std.os.sched_getparam(2147483648) { Result::Ok(_) => return 12, Result::Err(_) => {} }
    match std.os.sched_rr_get_interval(-1) { Result::Ok(_) => return 13, Result::Err(_) => {} }
    match std.os.sched_getattr(-1) { Result::Ok(_) => return 14, Result::Err(_) => {} }
    match std.os.capget(-1) { Result::Ok(_) => return 15, Result::Err(_) => {} }
    match std.os.ioprio_get(std.os.IoPrioWhich::User, -1) { Result::Ok(_) => return 16, Result::Err(_) => {} }
    if linux_host_sched_get_priority_min(4) != -22 { return 20 }
    if linux_host_sched_get_priority_max(1099511627776) != -22 { return 21 }
    if linux_host_getpriority(3, 0) != -22 { return 22 }
    if linux_host_ioprio_get(0, 0) != -22 { return 23 }
    return 0
}
"#;
        for num in [140, 252, 145, 143, 146, 147, 148, 315, 125] {
            let name = match num { 140 => "getpriority", 252 => "ioprio_get", 145 => "sched_getscheduler", 143 => "sched_getparam", 146 => "sched_get_priority_max", 147 => "sched_get_priority_min", 148 => "sched_rr_get_interval", 315 => "sched_getattr", _ => "capget" };
            for tier in [OptTier::O0, OptTier::O3] {
                let flag = format!("--syscall={num}");
                let (code, report) = traced("countonly", tier, source, &[&flag, "--count-only"]);
                assert_eq!(code, 0, "syscall {num} {tier:?}: exit={code} report={report}");
                assert_eq!(count_in(&report, "calls", name), 0, "syscall {num} {tier:?}: leaked call {report}");
            }
        }
    }

    /// Anomalous scalar results are rejected, never decoded: a raw
    /// getpriority of 41 or 0 is outside the kernel's [1,40] success
    /// range (-EIO), a sched_getscheduler word with bits above the
    /// policy+RESET_ON_FORK shape is -EIO, and policy code 4 (not a real
    /// policy) is -EIO at the facade. A plain -ESRCH passes through.
    #[test]
    fn anomalous_scalar_results_are_rejected() {
        let gp = "fn main() -> int { match std.os.getpriority(std.os.PriorityWhich::Process, 0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for fake in ["41", "0"] {
            for tier in [OptTier::O0, OptTier::O3] {
                let ret = format!("--return-n={fake}");
                let (code, report) = traced("anom-gp", tier, gp, &["--syscall=140", &ret]);
                assert_eq!(code, 0, "getpriority fake={fake} {tier:?}: exit={code} report={report}");
                assert_eq!(count_in(&report, "calls", "getpriority"), 1, "report={report}");
            }
        }
        let gs = "fn main() -> int { match std.os.sched_getscheduler(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for fake in ["1099511627777", "4", "2147483648"] {
            for tier in [OptTier::O0, OptTier::O3] {
                let ret = format!("--return-n={fake}");
                let (code, report) = traced("anom-gs", tier, gs, &["--syscall=145", &ret]);
                assert_eq!(code, 0, "getscheduler fake={fake} {tier:?}: exit={code} report={report}");
            }
        }
        let esrch = "fn main() -> int { match std.os.sched_getscheduler(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -3 { return 11 } } } return 0 }";
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("anom-esrch", tier, esrch, &["--syscall=145", "--return-n=-3"]);
            assert_eq!(code, 0, "getscheduler fake=-3 {tier:?}: exit={code} report={report}");
        }
    }

    /// Poked records: the facade decodes exactly the bytes the kernel
    /// (here the tracer) wrote into the helper's private staging — the
    /// capability words decode to the known pattern — and an inconsistent
    /// sched_attr size (outside [48, 56]) is rejected with -EIO instead
    /// of being trusted.
    #[test]
    fn poked_records_decode_or_are_rejected() {
        let caps = "fn main() -> int { match std.os.capget(0) { Result::Err(e) => return 1000 - e, Result::Ok(c) => { if c.effective0 != 67305985 { return 10 } if c.permitted0 != 134678021 { return 11 } if c.inheritable0 != 202050057 { return 12 } } } return 0 }";
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("poke-caps", tier, caps, &["--syscall=125", "--poke-bytes=24", "--return-n=0"]);
            assert_eq!(code, 0, "capget poke {tier:?}: exit={code} report={report}");
        }
        let attr = "fn main() -> int { match std.os.sched_getattr(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("poke-attr", tier, attr, &["--syscall=315", "--poke-bytes=4", "--return-n=0"]);
            assert_eq!(code, 0, "getattr poke {tier:?}: exit={code} report={report}");
        }
    }
    // ---- review regressions: errno interval, field widths, flags, NONE,
    // ---- masking, uninitialized staging (facade + raw + seccomp) ----

    fn le_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn attr_record(size: u32, policy: u32, flags: u64, nice: i32, priority: u32,
                   runtime: u64, deadline: u64, period: u64,
                   util_min: u32, util_max: u32) -> Vec<u8> {
        let mut v = vec![0u8; 56];
        v[0..4].copy_from_slice(&size.to_le_bytes());
        v[4..8].copy_from_slice(&policy.to_le_bytes());
        v[8..16].copy_from_slice(&flags.to_le_bytes());
        v[16..20].copy_from_slice(&nice.to_le_bytes());
        v[20..24].copy_from_slice(&priority.to_le_bytes());
        v[24..32].copy_from_slice(&runtime.to_le_bytes());
        v[32..40].copy_from_slice(&deadline.to_le_bytes());
        v[40..48].copy_from_slice(&period.to_le_bytes());
        v[48..52].copy_from_slice(&util_min.to_le_bytes());
        v[52..56].copy_from_slice(&util_max.to_le_bytes());
        v
    }

    /// The errno classification interval is the full Linux [-4095, -1]:
    /// -16/-17/-38/-4095 pass through verbatim (facade and raw helper),
    /// -4096 is outside every plausible success domain and becomes -EIO.
    /// The raw-times sentinel run additionally proves the caller's buffer
    /// is untouched on those errors (no staging copy on the error path).
    #[test]
    fn errno_interval_is_the_full_linux_range() {
        let gp = |expect: i64| format!(r#"fn main() -> int {{ match std.os.getpriority(std.os.PriorityWhich::Process, 0) {{ Result::Ok(_) => return 10, Result::Err(e) => {{ if e != {expect} {{ return 11 }} }} }} return 0 }}"#);
        for fake in [-16i64, -17, -38, -4095] {
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced("errno-gp", tier, &gp(fake), &["--syscall=140", &format!("--fake-return={fake}")]);
                assert_eq!(code, 0, "getpriority fake={fake} {tier:?}: exit={code} report={report}");
                assert_eq!(count_in(&report, "calls", "getpriority"), 1, "report={report}");
            }
        }
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("errno-gp4k", tier, &gp(-5), &["--syscall=140", "--fake-return=-4096"]);
            assert_eq!(code, 0, "getpriority fake=-4096 {tier:?}: exit={code} report={report}");
        }
        let io = |expect: i64| format!(r#"fn main() -> int {{ match std.os.ioprio_get(std.os.IoPrioWhich::Process, 0) {{ Result::Ok(_) => return 10, Result::Err(e) => {{ if e != {expect} {{ return 11 }} }} }} return 0 }}"#);
        for (fake, expect) in [(-38i64, -38i64), (-4096, -5)] {
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced("errno-io", tier, &io(expect), &["--syscall=252", &format!("--fake-return={fake}")]);
                assert_eq!(code, 0, "ioprio fake={fake} {tier:?}: exit={code} report={report}");
            }
        }
        let tm = |expect: i64| format!(r#"fn main() -> int {{ match std.os.times() {{ Result::Ok(_) => return 10, Result::Err(e) => {{ if e != {expect} {{ return 11 }} }} }} return 0 }}"#);
        for (fake, expect) in [(-38i64, -38i64), (-4096, -5)] {
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced("errno-times", tier, &tm(expect), &["--syscall=100", &format!("--fake-return={fake}")]);
                assert_eq!(code, 0, "times fake={fake} {tier:?}: exit={code} report={report}");
            }
        }
        // Raw helper + sentinel buffer: an errno-range return must come
        // back verbatim and must NOT copy the staging record.
        let raw_times = |fake: i64| format!(r#"
fn main() -> int {{
    let mut b: [u8; 32] = [u8(171); 32]
    let r = linux_host_times(&mut b)
    if r != {fake} {{ return 20 }}
    for i in 0..32 {{ if b[i] != u8(171) {{ return 21 }} }}
    return 0
}}
"#);
        for fake in [-16i64, -17, -38, -4095] {
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced("errno-rawtimes", tier, &raw_times(fake), &["--syscall=100", &format!("--fake-return={fake}")]);
                assert_eq!(code, 0, "raw times fake={fake} {tier:?}: exit={code} report={report}");
            }
        }
        let gs38 = "fn main() -> int { match std.os.sched_getscheduler(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -38 { return 11 } } } return 0 }";
        let (code, report) = traced("errno-gs", OptTier::O0, gs38, &["--syscall=145", "--fake-return=-38"]);
        assert_eq!(code, 0, "getscheduler fake=-38: exit={code} report={report}");
        let pmin38 = "fn main() -> int { match std.os.sched_get_priority_min(std.os.SchedPolicy::Fifo) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -38 { return 11 } } } return 0 }";
        let (code, report) = traced("errno-pmin", OptTier::O0, pmin38, &["--syscall=147", "--fake-return=-38"]);
        assert_eq!(code, 0, "priority_min fake=-38: exit={code} report={report}");
    }

    /// sched_getattr record policy: nice is the sign-extended i32 at
    /// offset 16 (priority is the separate u32 at 20, never folded into
    /// nice); legitimate UAPI flags (all of SCHED_FLAG_ALL = 0x7F) pass,
    /// unknown bits fail closed; reported sizes 48..=56 pass (48 = the
    /// pre-util kernel form), anything else fails closed.
    #[test]
    fn sched_getattr_decodes_nice_priority_flags_and_size() {
        let check = r#"
fn main() -> int {
    match std.os.sched_getattr(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(a) => {
            if a.size != 56 { return 10 }
            if a.flags != 1 { return 11 }
            if a.nice != -20 { return 12 }
            if a.priority != 99 { return 13 }
            if a.policy != std.os.SchedPolicy::Fifo { return 14 }
            if a.runtime_ns != 111 { return 15 }
            if a.deadline_ns != 222 { return 16 }
            if a.period_ns != 333 { return 17 }
            if a.util_min != 17 { return 18 }
            if a.util_max != 1024 { return 19 }
        }
    }
    return 0
}
"#;
        let rec = attr_record(56, 1, 1, -20, 99, 111, 222, 333, 17, 1024);
        let hex = format!("--poke-hex={}", le_hex(&rec));
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("attr-fields", tier, check, &["--syscall=315", &hex, "--fake-return=0"]);
            assert_eq!(code, 0, "attr record A {tier:?}: exit={code} report={report}");
        }
        let check48 = r#"
fn main() -> int {
    match std.os.sched_getattr(0) {
        Result::Err(e) => return 1000 - e,
        Result::Ok(a) => {
            if a.size != 48 { return 10 }
            if a.flags != 127 { return 11 }
            if a.nice != -1 { return 12 }
            if a.priority != 0 { return 13 }
        }
    }
    return 0
}
"#;
        let rec48 = attr_record(48, 0, 0x7F, -1, 0, 0, 0, 0, 0, 0);
        let hex48 = format!("--poke-hex={}", le_hex(&rec48));
        let (code, report) = traced("attr-48", OptTier::O0, check48, &["--syscall=315", &hex48, "--fake-return=0"]);
        assert_eq!(code, 0, "attr 48-byte record: exit={code} report={report}");
        // nice == i32::MIN edge: sign extension must not fold priority in.
        let rec_min = attr_record(56, 1, 0, i32::MIN, 7, 0, 0, 0, 0, 0);
        let hexmin = format!("--poke-hex={}", le_hex(&rec_min));
        let checkmin = "fn main() -> int { match std.os.sched_getattr(0) { Result::Err(e) => return 1000 - e, Result::Ok(a) => { if a.nice != -2147483648 { return 12 } if a.priority != 7 { return 13 } } } return 0 }";
        let (code, report) = traced("attr-nicemin", OptTier::O0, checkmin, &["--syscall=315", &hexmin, "--fake-return=0"]);
        assert_eq!(code, 0, "attr nice=INT32_MIN: exit={code} report={report}");
        // Rejected shapes: unknown flag bit, saturated flags, size 47, size 0.
        let err5 = "fn main() -> int { match std.os.sched_getattr(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for (tag, rec) in [
            ("attr-flag80", attr_record(56, 1, 0x80, 0, 99, 0, 0, 0, 0, 0)),
            ("attr-flagall", attr_record(56, 1, u64::MAX, 0, 99, 0, 0, 0, 0, 0)),
            ("attr-size47", attr_record(47, 1, 0, 0, 99, 0, 0, 0, 0, 0)),
            ("attr-size0", attr_record(0, 1, 0, 0, 99, 0, 0, 0, 0, 0)),
        ] {
            let hex = format!("--poke-hex={}", le_hex(&rec));
            let (code, report) = traced(tag, OptTier::O0, err5, &["--syscall=315", &hex, "--fake-return=0"]);
            assert_eq!(code, 0, "{tag}: exit={code} report={report}");
        }
        // Real-kernel cross-check (the review reproducer): sched_getattr
        // nice of pid 3 must equal getpriority(Process, 3); skipped only
        // when pid 3 does not exist in this namespace (-ESRCH).
        let cross = r#"
fn main() -> int {
    let mut nice3 = 777
    match std.os.getpriority(std.os.PriorityWhich::Process, 3) {
        Result::Err(e) => { if e != -3 { return 10 } }
        Result::Ok(n) => { nice3 = n }
    }
    match std.os.sched_getattr(3) {
        Result::Err(e) => { if e != -3 { return 11 } }
        Result::Ok(a) => {
            if nice3 != 777 and a.nice != nice3 { return 12 }
            if a.nice < -20 or a.nice > 19 { return 13 }
        }
    }
    return 0
}
"#;
        run_all_tiers("attr-cross3", cross);
    }

    /// sysinfo 64-bit fields keep their full width: uptime (__kernel_long_t)
    /// and the loads (__kernel_ulong_t) are not masked to 32 bits. The
    /// alignment padding after mem_unit is never published (reserved == 0).
    #[test]
    fn sysinfo_fields_keep_full_width() {
        let mut rec = vec![0u8; 112];
        let put = |rec: &mut Vec<u8>, off: usize, v: u64| rec[off..off + 8].copy_from_slice(&v.to_le_bytes());
        put(&mut rec, 0, 4294967301);          // uptime = 0x1_0000_0005
        put(&mut rec, 8, 8589934599);          // load1  = 0x2_0000_0007
        put(&mut rec, 16, 66);                 // load5
        put(&mut rec, 24, 0x1_0000_0009);      // load15 = 8589934601? (0x100000009)
        put(&mut rec, 32, 4294967296);         // totalram = 0x1_0000_0000
        put(&mut rec, 40, 1);
        put(&mut rec, 48, 2);
        put(&mut rec, 56, 3);
        put(&mut rec, 64, 4);
        put(&mut rec, 72, 4);
        rec[80..82].copy_from_slice(&4660u16.to_le_bytes()); // procs 0x1234
        put(&mut rec, 88, 9);
        put(&mut rec, 96, 9);
        rec[104..108].copy_from_slice(&1u32.to_le_bytes()); // mem_unit
        rec[108..112].copy_from_slice(&0xDEADBEEFu32.to_le_bytes()); // padding junk
        let hex = format!("--poke-hex={}", le_hex(&rec));
        let prog = r#"
fn main() -> int {
    match std.os.sysinfo() {
        Result::Err(e) => return 1000 - e,
        Result::Ok(s) => {
            if s.uptime_seconds != 4294967301 { return 10 }
            if s.load1 != 8589934599 { return 11 }
            if s.load5 != 66 { return 12 }
            if s.load15 != 4294967305 { return 13 }
            if s.total_ram != 4294967296 { return 14 }
            if s.processes != 4660 { return 15 }
            if s.memory_unit != 1 { return 16 }
            if s.reserved != 0 { return 17 }
        }
    }
    return 0
}
"#;
        for tier in [OptTier::O0, OptTier::O3] {
            let (code, report) = traced("sysinfo-wide", tier, prog, &["--syscall=99", &hex, "--fake-return=0"]);
            assert_eq!(code, 0, "sysinfo wide fields {tier:?}: exit={code} report={report}");
        }
    }

    /// ioprio shapes: raw 0 is the legitimate IOPRIO_CLASS_NONE success
    /// (unset PROCESS target); NONE with nonzero data, classes 4..7, a
    /// nonzero hint for non-Idle classes and bits above 15 are -EIO;
    /// Idle may carry a hint.
    #[test]
    fn ioprio_none_and_shape_rules() {
        let ok = |class: &str, level: i64, hint: i64| format!(r#"fn main() -> int {{ match std.os.ioprio_get(std.os.IoPrioWhich::Process, 0) {{ Result::Err(e) => return 1000 - e, Result::Ok(v) => {{ if v.class != std.os.IoPrioClass::{class} {{ return 10 }} if v.level != {level} {{ return 11 }} if v.hint != {hint} {{ return 12 }} }} }} return 0 }}"#);
        let err5 = "fn main() -> int { match std.os.ioprio_get(std.os.IoPrioWhich::Process, 0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for (fake, prog) in [
            (0i64, ok("None", 0, 0)),
            (8199, ok("RealTime", 7, 0)),
            (24652, ok("Idle", 4, 9)),
            (5, err5.to_string()),
            (32772, err5.to_string()),
            (16460, err5.to_string()),
            (70000, err5.to_string()),
        ] {
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced("ioprio-shape", tier, &prog, &["--syscall=252", &format!("--fake-return={fake}")]);
                assert_eq!(code, 0, "ioprio fake={fake} {tier:?}: exit={code} report={report}");
            }
        }
    }

    /// sched_getscheduler validates the FULL returned word: only bit 30
    /// (SCHED_RESET_ON_FORK) may accompany the policy code. Raw 65536
    /// must not mask down to policy 0.
    #[test]
    fn sched_getscheduler_validates_the_full_mask() {
        let err5 = "fn main() -> int { match std.os.sched_getscheduler(0) { Result::Ok(_) => return 10, Result::Err(e) => { if e != -5 { return 11 } } } return 0 }";
        for fake in [65536i64, 1073741831, 2147483648, 1099511627777] {
            let (code, report) = traced("gs-mask", OptTier::O0, err5, &["--syscall=145", &format!("--fake-return={fake}")]);
            assert_eq!(code, 0, "getscheduler fake={fake}: exit={code} report={report}");
        }
        let ok_prog = "fn main() -> int { match std.os.sched_getscheduler(0) { Result::Err(e) => return 1000 - e, Result::Ok(info) => { if info.policy != std.os.SchedPolicy::Fifo { return 10 } if info.reset_on_fork != 1 { return 11 } } } return 0 }";
        let (code, report) = traced("gs-mask-ok", OptTier::O0, ok_prog, &["--syscall=145", "--fake-return=1073741825"]);
        assert_eq!(code, 0, "getscheduler FIFO|RESET_ON_FORK: exit={code} report={report}");
    }

    /// Fabricated no-write success (real seccomp filter returning
    /// ERRNO|0, so the syscall reports success but executes nothing and
    /// writes nothing): facades whose records carry a kernel-written
    /// invariant fail closed with -EIO (sysinfo: mem_unit/total_ram are
    /// never zero; sched_getattr: reported size 0; getcpu: sentinel
    /// words; rr: zero quantum). Raw helpers publish only DEFINED bytes
    /// (zeroed staging) — never uninitialized stack — pinned here with
    /// sentinel-prefilled caller buffers. Initialized zeros do not prove
    /// the kernel wrote; that residual trust boundary is documented in
    /// STD_OS_LINUX.md (times/getparam/capget have no stronger invariant).
    #[test]
    fn fabricated_success_never_discloses_uninitialized_staging() {
        let facade_err5 = |body: &str| format!("fn main() -> int {{ match {body} {{ Result::Ok(_) => return 10, Result::Err(e) => {{ if e != -5 {{ return 11 }} }} }} return 0 }}");
        for (tag, num, body) in [
            ("seccomp-sysinfo", "99", "std.os.sysinfo()"),
            ("seccomp-getattr", "315", "std.os.sched_getattr(0)"),
            ("seccomp-getcpu", "309", "std.os.getcpu()"),
            ("seccomp-rr", "148", "std.os.sched_rr_get_interval(0)"),
        ] {
            let arg = format!("--seccomp-syscall={num}");
            for tier in [OptTier::O0, OptTier::O3] {
                let (code, report) = traced(tag, tier, &facade_err5(body), &[&arg]);
                assert_eq!(code, 0, "{tag} {tier:?}: exit={code} report={report}");
                assert_eq!(count_in(&report, "injected", body.split('(').next().unwrap().rsplit('.').next().unwrap_or(body)), 1, "report={report}");
            }
        }
        // Raw times: fabricated success returns elapsed 0 and publishes
        // the zeroed staging record (all 32 bytes defined zero).
        let raw_times = r#"
fn main() -> int {
    let mut b: [u8; 32] = [u8(171); 32]
    let r = linux_host_times(&mut b)
    if r != 0 { return 20 }
    for i in 0..32 { if b[i] != u8(0) { return 21 } }
    return 0
}
"#;
        let (code, report) = traced("seccomp-rawtimes", OptTier::O0, raw_times, &["--seccomp-syscall=100"]);
        assert_eq!(code, 0, "raw times seccomp: exit={code} report={report}");
        // Raw sysinfo: all 112 published bytes are defined zeros.
        let raw_sysinfo = r#"
fn main() -> int {
    let mut b: [u8; 112] = [u8(171); 112]
    let r = linux_host_sysinfo(&mut b)
    if r != 0 { return 20 }
    for i in 0..112 { if b[i] != u8(0) { return 21 } }
    return 0
}
"#;
        let (code, report) = traced("seccomp-rawsysinfo", OptTier::O0, raw_sysinfo, &["--seccomp-syscall=99"]);
        assert_eq!(code, 0, "raw sysinfo seccomp: exit={code} report={report}");
        // Raw capget: header version is the helper's preset, data words
        // are defined zeros (no sentinel survives, nothing stale leaks).
        let raw_capget = r#"
fn main() -> int {
    let mut b: [u8; 32] = [u8(171); 32]
    let r = linux_host_capget(0, &mut b)
    if r != 0 { return 20 }
    if b[0] != u8(34) { return 21 }
    if b[1] != u8(5) { return 22 }
    if b[2] != u8(8) { return 23 }
    if b[3] != u8(32) { return 24 }
    for i in 4..32 { if b[i] != u8(0) { return 25 } }
    return 0
}
"#;
        let (code, report) = traced("seccomp-rawcapget", OptTier::O0, raw_capget, &["--seccomp-syscall=125"]);
        assert_eq!(code, 0, "raw capget seccomp: exit={code} report={report}");
    }
}

#[path = "support/spawn.rs"]
mod spawn;
