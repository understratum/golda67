#![forbid(unsafe_code)]
//! Raw-SIR pins for parallel operand order, recovery, and admission.

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, ReduceOp, SirExpr, SirFunc, SirStmt, TargetOs,
    Type,
};
use golda::span::Span;
use golda::stdlib::StdFn;

fn i(value: i64) -> SirExpr { SirExpr::Int(value) }
fn v(slot: usize) -> SirExpr { SirExpr::Var(slot) }
fn ret(value: SirExpr) -> SirStmt { SirStmt::Return(Some(value)) }
fn expr(value: SirExpr) -> SirStmt { SirStmt::Expr(value) }
fn bind(slot: usize, value: SirExpr) -> SirStmt { SirStmt::Let { slot, init: value } }
fn call(name: &str, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::Call { func_name: name.into(), args }
}
fn binary(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}
fn local_slots(types: Vec<Type>) -> Vec<LocalSlot> {
    types.into_iter().enumerate().map(|(index, ty)| LocalSlot {
        name: format!("v{index}"),
        qword_count: ty.byte_size(&[]).div_ceil(8).max(1),
        ty,
    }).collect()
}
fn function(
    name: &str,
    params: Vec<Type>,
    extra_locals: Vec<Type>,
    result: Type,
    body: Vec<SirStmt>,
) -> SirFunc {
    let mut local_types = params.clone();
    local_types.extend(extra_locals);
    let params = params.into_iter().enumerate()
        .map(|(slot, ty)| (format!("p{slot}"), ty, slot)).collect();
    SirFunc {
        name: name.into(), params, ret_ty: result, locals: local_slots(local_types), body,
        is_pure: false, is_async: false, span: Span::new(0, 0),
    }
}
fn program(funcs: Vec<SirFunc>) -> CompiledProgram {
    CompiledProgram { funcs, strings: vec![], structs: vec![], enums: vec![], report: Default::default() }
}

// The public compatibility helper is wait4(-1, NULL, 0, NULL).  The parallel
// worker/join lowering must not contain even this prefix; explicit public
// SchedWait calls are pinned separately and retain their normal behavior.
const ANY_CHILD_WAIT_PREFIX: &[u8] = &[
    0xB8, 0x3D, 0, 0, 0, 0x0F, 0x05,
    0x48, 0xC7, 0xC7, 0xFF, 0xFF, 0xFF, 0xFF,
    0x31, 0xF6, 0x31, 0xD2,
];
const ANY_CHILD_WAIT: &[u8] = &[
    0xB8, 0x3D, 0, 0, 0, 0x0F, 0x05,
    0x48, 0xC7, 0xC7, 0xFF, 0xFF, 0xFF, 0xFF,
    0x31, 0xF6, 0x31, 0xD2,
    0x49, 0xC7, 0xC2, 0, 0, 0, 0,
    0x0F, 0x05, 0xC3,
];

fn trace_function() -> SirFunc {
    function(
        "trace", vec![Type::int()], vec![], Type::int(),
        vec![
            expr(SirExpr::StdCall { func: StdFn::Println, args: vec![i(0), v(0)] }),
            ret(v(0)),
        ],
    )
}

/// Effectful operands print when evaluated. The reduction body is constant,
/// so the expected result is init + (end - start).
fn par_reduce_program_with_body(start: i64, end: i64, init: i64, body: SirExpr) -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int(), Type::int()], Type::int(),
        vec![
            bind(0, SirExpr::ParReduce {
                iter_slot: 1,
                start: Box::new(call("trace", vec![i(start)])),
                end: Box::new(call("trace", vec![i(end)])),
                init: Box::new(call("trace", vec![i(init)])),
                op: ReduceOp::Add,
                body_expr: Box::new(SirExpr::Binary {
                op: BinOp::Add, lhs: Box::new(body), rhs: Box::new(i(0)),
                lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64(),
            }),
            }),
            ret(v(0)),
        ],
    );
    program(vec![main, trace_function()])
}
fn par_reduce_order_program(start: i64, end: i64, init: i64) -> CompiledProgram {
    par_reduce_program_with_body(start, end, init, i(1))
}
fn par_reduce_order_print_program(start: i64, end: i64, init: i64) -> CompiledProgram {
    let mut program = par_reduce_order_program(start, end, init);
    let main = &mut program.funcs[0];
    let _ = main.body.pop(); // replace the result return with print + return 0
    main.body.push(expr(SirExpr::StdCall {
        func: StdFn::Println, args: vec![i(0), v(0)],
    }));
    main.body.push(ret(i(0)));
    program
}
fn specialized_par_reduce_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::Array(Box::new(Type::int()), 4), Type::int(), Type::int()],
        Type::int(),
        vec![
            bind(0, SirExpr::ArrayRepeat { slot: 0, val: Box::new(i(1)), len: 4 }),
            bind(1, SirExpr::ParReduce {
                iter_slot: 2,
                start: Box::new(call("trace", vec![i(0)])),
                end: Box::new(call("trace", vec![i(4)])),
                init: Box::new(call("trace", vec![i(1)])),
                op: ReduceOp::Add,
                body_expr: Box::new(SirExpr::Index {
                    base_slot: 0, idx: Box::new(v(2)), elem_size: 8,
                }),
            }),
            ret(v(1)),
        ],
    );
    program(vec![main, trace_function()])
}
fn par_for_order_program(start: i64, end: i64) -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int()], Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: call("trace", vec![i(start)]),
                end: call("trace", vec![i(end)]),
                body: vec![],
                is_parallel: true,
            },
            ret(i(0)),
        ],
    );
    program(vec![main, trace_function()])
}
fn par_for_order_print_program(start: i64, end: i64) -> CompiledProgram {
    let mut program = par_for_order_program(start, end);
    let main = &mut program.funcs[0];
    let _ = main.body.pop();
    main.body.push(expr(SirExpr::StdCall {
        func: StdFn::Println, args: vec![i(0), i(7)],
    }));
    main.body.push(ret(i(0)));
    program
}
fn par_for_impure_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int()], Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: i(0), end: i(2),
                body: vec![expr(call("trace", vec![v(0)]))],
                is_parallel: true,
            },
            ret(i(0)),
        ],
    );
    program(vec![main, trace_function()])
}
fn par_for_intrinsic_impure_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int()], Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: i(0), end: i(2),
                body: vec![expr(SirExpr::StdCall {
                    func: StdFn::Println, args: vec![i(0), v(0)],
                })],
                is_parallel: true,
            },
            ret(i(0)),
        ],
    );
    program(vec![main])
}
fn par_for_local_mutation_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int(), Type::int()], Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: i(0), end: i(2),
                body: vec![
                    bind(1, v(0)),
                    SirStmt::Assign { slot: 1, val: binary(BinOp::Add, v(1), i(1)) },
                ],
                is_parallel: true,
            },
            ret(i(0)),
        ],
    );
    program(vec![main])
}
fn par_for_outer_mutation_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int(), Type::int()], Type::int(),
        vec![
            bind(1, i(0)),
            SirStmt::ForRange {
                iter_slot: 0,
                start: i(0), end: i(2),
                body: vec![SirStmt::Assign { slot: 1, val: binary(BinOp::Add, v(1), v(0)) }],
                is_parallel: true,
            },
            ret(v(1)),
        ],
    );
    program(vec![main])
}
fn local_mut_callee_function() -> SirFunc {
    let mut function = function(
        "local_mut", vec![Type::int()], vec![Type::int()], Type::int(),
        vec![
            bind(1, v(0)),
            SirStmt::Assign { slot: 1, val: binary(BinOp::Add, v(1), i(1)) },
            ret(v(1)),
        ],
    );
    function.is_pure = true;
    function
}
fn impure_wrapper_function() -> SirFunc {
    let mut function = function(
        "wrapper", vec![], vec![], Type::int(), vec![ret(call("trace", vec![i(7)]))],
    );
    // Deliberately forge the metadata: final-SIR analysis must inspect bodies.
    function.is_pure = true;
    function
}
fn twice_function() -> SirFunc {
    let mut function = function(
        "twice", vec![Type::int()], vec![], Type::int(),
        vec![ret(binary(BinOp::Mul, v(0), i(2)))],
    );
    function.is_pure = true;
    function
}
fn cross_target_par_reduce_program() -> CompiledProgram {
    par_reduce_order_program(0, 1, 0)
}
fn cross_target_par_for_program() -> CompiledProgram {
    let main = function(
        "main", vec![], vec![Type::int()], Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0, start: i(0), end: i(1), body: vec![], is_parallel: true,
            },
            ret(i(0)),
        ],
    );
    program(vec![main])
}

fn emit_target(program: &CompiledProgram, target: TargetOs) -> Vec<u8> {
    golda::sir_verify::verify_program(program).unwrap();
    match target {
        TargetOs::LinuxX86_64 => golda::codegen_x86_64::CodegenX86_64::emit_binary(program, target),
        TargetOs::LinuxAarch64 => golda::codegen_aarch64::emit_linux_aarch64_elf(program),
        TargetOs::LinuxRiscv64 => golda::codegen_riscv64::emit_linux_riscv64_elf(program),
        other => panic!("unexpected execution target {other:?}"),
    }.unwrap_or_else(|error| panic!("{target:?}: {}", error.title))
}
fn write_executable(label: &str, bytes: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "golda_parallel_order_{label}_{}_{sequence}", std::process::id(),
    ));
    std::fs::write(&path, bytes).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_x86_bytes(label: &str, bytes: &[u8]) -> std::process::Output {
    let path = write_executable(label, bytes);
    let output = crate::spawn::output_executable(&path);
    std::fs::remove_file(&path).unwrap();
    output
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_x86_bytes_with_fault_script(
    label: &str,
    bytes: &[u8],
    script: &str,
    mode: &str,
) -> (std::process::Output, String) {
    let path = write_executable(label, bytes);
    let report = path.with_extension("json");
    let mut command = std::process::Command::new("python3");
    command.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/support").join(script))
        .arg(mode).arg(&path).arg(&report);
    let output = crate::spawn::output_command(command, &path);
    let report_text = std::fs::read_to_string(&report).unwrap_or_else(|error| {
        panic!("missing fault report {report:?}: {error}; stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    });
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&report).unwrap();
    (output, report_text)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_x86_bytes_with_parallel_fault(
    label: &str,
    bytes: &[u8],
    mode: &str,
) -> (std::process::Output, String) {
    run_x86_bytes_with_fault_script(label, bytes, "linux_parallel_fault.py", mode)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_x86_bytes_with_live_stop(
    label: &str,
    bytes: &[u8],
) -> (std::process::Output, String) {
    run_x86_bytes_with_fault_script(
        label, bytes, "linux_parallel_live_stop.py", "live_stopped",
    )
}

#[test]
fn raw_parallel_admission_distinguishes_bounds_from_workers() {
    golda::sir_verify::verify_program(&par_reduce_order_program(0, 4, 1)).unwrap();
    golda::sir_verify::verify_program(&par_for_order_program(2, 5)).unwrap();
    golda::sir_verify::verify_program(&specialized_par_reduce_program()).unwrap();
    golda::sir_verify::verify_program(&par_for_local_mutation_program()).unwrap();
    let mut local_callee = par_reduce_program_with_body(0, 2, 0, call("local_mut", vec![v(1)]));
    local_callee.funcs.push(local_mut_callee_function());
    golda::sir_verify::verify_program(&local_callee).unwrap();

    let mut impure_callee = par_reduce_program_with_body(0, 2, 0, call("wrapper", vec![]));
    impure_callee.funcs.push(impure_wrapper_function());
    for (label, program) in [
        ("par_reduce_body", par_reduce_program_with_body(0, 2, 0, call("trace", vec![v(1)]))),
        ("par_for_body", par_for_impure_program()),
        ("par_for_intrinsic", par_for_intrinsic_impure_program()),
        ("transitive_callee", impure_callee),
        ("captured_mutation", par_for_outer_mutation_program()),
    ] {
        let result = golda::sir_verify::verify_program(&program);
        assert!(result.is_err(), "{label}: effectful worker was admitted: {result:?}");
        let error = result.unwrap_err();
        assert_eq!(error.code, "E0902", "{label}: {error:?}");
    }
}

#[test]
fn cross_target_parallel_forms_remain_e0902() {
    for (label, program) in [
        ("par_reduce", cross_target_par_reduce_program()),
        ("par_for", cross_target_par_for_program()),
    ] {
        golda::sir_verify::verify_program(&program).unwrap();
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let result = match target {
                TargetOs::LinuxAarch64 => golda::codegen_aarch64::emit_linux_aarch64_elf(&program),
                TargetOs::LinuxRiscv64 => golda::codegen_riscv64::emit_linux_riscv64_elf(&program),
                _ => unreachable!(),
            };
            assert_eq!(result.unwrap_err().code, "E0902", "{label} {target:?}");
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_parallel_bound_order_and_multiplicity() {
    for (label, start, end, init, expected) in [
        ("par_reduce_order", 0, 4, 1, 5),
        ("par_reduce_nonzero_start_order", 2, 5, 1, 4),
        ("par_reduce_empty_order", 4, 0, 1, 1),
    ] {
        let bytes = emit_target(&par_reduce_order_program(start, end, init), TargetOs::LinuxX86_64);
        let output = run_x86_bytes(label, &bytes);
        assert_eq!(output.status.code(), Some(expected), "{label}: {:?}", output.status);
        assert_eq!(output.stdout, format!("{start}\n{end}\n{init}\n").as_bytes(), "{label}");
    }
    let bytes = emit_target(&par_for_order_program(2, 5), TargetOs::LinuxX86_64);
    let output = run_x86_bytes("par_for_order", &bytes);
    assert_eq!(output.status.code(), Some(0), "{:?}", output.status);
    assert_eq!(output.stdout, b"2\n5\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_array_body_and_pure_callee_preserve_order() {
    let bytes = emit_target(&specialized_par_reduce_program(), TargetOs::LinuxX86_64);
    let output = run_x86_bytes("par_reduce_array_body", &bytes);
    assert_eq!(output.status.code(), Some(5), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n4\n1\n");

    let mut pure = par_reduce_program_with_body(0, 4, 1, call("twice", vec![v(1)]));
    pure.funcs.push(twice_function());
    let bytes = emit_target(&pure, TargetOs::LinuxX86_64);
    let output = run_x86_bytes("par_reduce_pure_callee", &bytes);
    assert_eq!(output.status.code(), Some(13), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n4\n1\n");

    let mut local = par_reduce_program_with_body(0, 2, 0, call("local_mut", vec![v(1)]));
    local.funcs.push(local_mut_callee_function());
    let bytes = emit_target(&local, TargetOs::LinuxX86_64);
    let output = run_x86_bytes("par_reduce_local_mutation", &bytes);
    assert_eq!(output.status.code(), Some(3), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n2\n0\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_clean_trace_reaps_registered_children() {
    let bytes = emit_target(&par_reduce_order_print_program(0, 16, 1), TargetOs::LinuxX86_64);
    let (output, report) = run_x86_bytes_with_parallel_fault("par_reduce_clean", &bytes, "none");
    assert_eq!(output.status.code(), Some(0), "status={:?} stderr={} report={report}",
        output.status, String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"0\n16\n1\n17\n");
    assert!(report.contains("\"injected\": false") && report.contains("\"exit\": 0"), "{report}");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_process_faults_recover_with_cached_operands() {
    let bytes = emit_target(&par_reduce_order_print_program(0, 16, 1), TargetOs::LinuxX86_64);
    for mode in [
        "mmap", "fork", "fork2", "fork3", "fork5", "fork10", "wait_eintr",
        "nonzero_exit", "signaled",
    ] {
        let (output, report) = run_x86_bytes_with_parallel_fault(mode, &bytes, mode);
        assert_eq!(output.status.code(), Some(0), "{mode}: status={:?} stderr={} report={report}",
            output.status, String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"0\n16\n1\n17\n", "{mode}: wrong operands or result");
        assert!(report.contains("\"injected\": true") && report.contains("\"exit\": 0"),
            "{mode}: {report}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_for_process_faults_recover_with_cached_bounds() {
    let bytes = emit_target(&par_for_order_print_program(0, 16), TargetOs::LinuxX86_64);
    for mode in [
        "mmap", "fork", "fork2", "fork10", "wait_eintr", "wait_echild",
        "wait_mismatch", "wide", "bad_exit", "nonzero_exit", "signaled",
    ] {
        let (output, report) = run_x86_bytes_with_parallel_fault(mode, &bytes, mode);
        assert_eq!(output.status.code(), Some(0), "{mode}: status={:?} stderr={} report={report}",
            output.status, String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"0\n16\n7\n", "{mode}: bounds were not cached exactly once");
        assert!(report.contains("\"injected\": true") && report.contains("\"exit\": 0"),
            "{mode}: {report}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_wait_failures_recover_with_cached_operands() {
    let bytes = emit_target(&par_reduce_order_print_program(0, 16, 1), TargetOs::LinuxX86_64);
    for mode in ["wait_echild", "wait_mismatch", "wide", "bad_exit"] {
        let (output, report) = run_x86_bytes_with_parallel_fault(mode, &bytes, mode);
        // Wait errors and malformed/abnormal statuses are lost chunks, so the
        // parent must recover serially instead of failing stop.
        assert_eq!(output.status.code(), Some(0), "{mode}: status={:?} stderr={} report={report}",
            output.status, String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"0\n16\n1\n17\n", "{mode}: lost chunk was not recovered from cached operands");
        assert!(report.contains("\"injected\": true") && report.contains("\"exit\": 0"),
            "{mode}: {report}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_live_sigstop_recovers_from_cached_operands_and_joins_once() {
    let bytes = emit_target(&par_reduce_order_print_program(0, 16, 1), TargetOs::LinuxX86_64);
    let serial = run_x86_bytes("par_reduce_live_serial", &bytes);
    assert_eq!(serial.status.code(), Some(0), "serial baseline: {:?}", serial.status);
    assert_eq!(serial.stdout, b"0\n16\n1\n17\n");

    // The harness stops a real worker at payload publication, before either
    // shared qword is written.  Its actual parent must observe a kernel
    // SIGSTOP status, classify that chunk as lost, and finish with the same
    // cached-operand serial result.  The harness also checks every recorded
    // PID's terminal reap exactly once and cleans up the stopped child.
    let (output, report) = run_x86_bytes_with_live_stop("par_reduce_live_sigstop", &bytes);
    assert_eq!(output.status.code(), Some(0), "live SIGSTOP: status={:?} stderr={} report={report}",
        output.status, String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, serial.stdout, "live result differs from serial baseline: {report}");
    for evidence in [
        "\"accounting_ok\": true",
        "\"stopped_status\"",
        "\"signal\": 19",
        "\"payload_at_stop\": 0",
        "\"marker_at_stop\": 0",
        "\"payload_after_stopped_wait\": 0",
        "\"marker_after_stopped_wait\": 0",
        "\"error\": null",
    ] {
        assert!(report.contains(evidence), "missing live-SIGSTOP evidence {evidence}: {report}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_for_live_sigstop_preserves_cached_bounds_and_joins_once() {
    let bytes = emit_target(&par_for_order_print_program(0, 16), TargetOs::LinuxX86_64);
    let serial = run_x86_bytes("par_for_live_serial", &bytes);
    assert_eq!(serial.status.code(), Some(0), "serial baseline: {:?}", serial.status);
    assert_eq!(serial.stdout, b"0\n16\n7\n");

    // par_for's restricted-pure body has no observable index trace.  This
    // live case therefore proves the same cached-bounds and stopped-as-lost
    // behavior as the old synthetic case, not body recomputation; par_reduce
    // above proves the latter with an observable result.
    let (output, report) = run_x86_bytes_with_live_stop("par_for_live_sigstop", &bytes);
    assert_eq!(output.status.code(), Some(0), "live SIGSTOP: status={:?} stderr={} report={report}",
        output.status, String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, serial.stdout, "live result differs from serial baseline: {report}");
    for evidence in [
        "\"accounting_ok\": true",
        "\"stopped_status\"",
        "\"signal\": 19",
        "\"payload_at_stop\": 0",
        "\"marker_at_stop\": 0",
        "\"payload_after_stopped_wait\": 0",
        "\"marker_after_stopped_wait\": 0",
        "\"error\": null",
    ] {
        assert!(report.contains(evidence), "missing live-SIGSTOP evidence {evidence}: {report}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn invalid_valid_marker_uses_cached_serial_recovery() {
    let mut bytes = emit_target(&par_reduce_order_program(0, 4, 1), TargetOs::LinuxX86_64);
    let marker = [0x48, 0xC7, 0x07, 0x01, 0, 0, 0];
    let positions: Vec<usize> = bytes.windows(marker.len())
        .enumerate().filter_map(|(index, window)| (window == marker).then_some(index)).collect();
    assert_eq!(positions.len(), 1, "expected one child valid-marker store");
    bytes[positions[0] + 3] = 0;
    let output = run_x86_bytes("par_reduce_bad_marker", &bytes);
    assert_eq!(output.status.code(), Some(5), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n4\n1\n");
}

/// Emission-only protocol pin: a restricted-pure `par_for` body has no
/// observable index trace, so this test does not claim a runtime multiplicity
/// assertion. It does pin the shared marker store and exclusion of the legacy
/// any-child wait helper from both emitted parallel forms.
#[test]
fn parallel_marker_protocol_excludes_any_child_wait() {
    let marker_store = [0x48, 0xC7, 0x07, 0x01, 0, 0, 0];
    for (label, program) in [
        ("par_for", par_for_order_program(0, 4)),
        ("par_reduce", par_reduce_order_program(0, 4, 1)),
    ] {
        let bytes = emit_target(&program, TargetOs::LinuxX86_64);
        let markers = bytes.windows(marker_store.len())
            .filter(|window| *window == marker_store).count();
        assert_eq!(markers, 1, "{label}: expected one child valid-marker store");
        assert!(!bytes.windows(ANY_CHILD_WAIT_PREFIX.len())
            .any(|window| window == ANY_CHILD_WAIT_PREFIX),
            "{label}: legacy wait4(-1) syscall prefix was emitted");
        assert!(!bytes.windows(ANY_CHILD_WAIT.len())
            .any(|window| window == ANY_CHILD_WAIT),
            "{label}: legacy wait4(-1) helper was emitted");
    }
}

/// Permanent compatibility is intentional: the public source intrinsic still
/// lowers to the any-child helper even though parallel worker/join lowering
/// never does.
#[test]
fn public_sched_wait_keeps_permanent_compatibility_lowering() {
    let main = function(
        "main", vec![], vec![], Type::int(),
        vec![ret(SirExpr::StdCall { func: StdFn::SchedWait, args: vec![] })],
    );
    let bytes = emit_target(&program(vec![main]), TargetOs::LinuxX86_64);
    assert!(bytes.windows(ANY_CHILD_WAIT_PREFIX.len())
        .any(|window| window == ANY_CHILD_WAIT_PREFIX),
        "public SchedWait lost its wait4(-1) compatibility lowering");
    assert!(bytes.windows(ANY_CHILD_WAIT.len())
        .any(|window| window == ANY_CHILD_WAIT),
        "public SchedWait lost its compatibility helper");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn missing_valid_marker_uses_cached_serial_recovery() {
    let mut bytes = emit_target(&par_reduce_order_program(0, 4, 1), TargetOs::LinuxX86_64);
    let marker = [0x48, 0xC7, 0x07, 0x01, 0, 0, 0];
    let position = bytes.windows(marker.len())
        .position(|window| window == marker)
        .expect("one child valid-marker store");
    // Keep the child exit successful but omit its publication store. The
    // zero-initialized record must therefore be treated as a lost chunk.
    bytes[position..position + marker.len()].fill(0x90);
    let output = run_x86_bytes("par_reduce_missing_marker", &bytes);
    assert_eq!(output.status.code(), Some(5), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n4\n1\n");
}

#[test]
fn specialized_par_reduce_fallback_emits_for_windows() {
    let program = specialized_par_reduce_program();
    golda::sir_verify::verify_program(&program).unwrap();
    let bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary(&program, TargetOs::WindowsX86_64).unwrap();
    assert!(bytes.starts_with(b"MZ"), "expected a PE32+ image");
}

#[path = "support/spawn.rs"]
mod spawn;
