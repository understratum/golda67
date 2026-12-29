#![forbid(unsafe_code)]
//! Execution pins for backend operand evaluation and materialization.
//!
//! The raw-SIR fixtures use helper functions with `exit` statements rather
//! than using `exit` as a value: `Exit` has a `Void` result and is therefore
//! intentionally not a valid integer operand in checked SIR.

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, ReduceOp, SirExpr, SirFunc, SirStmt, TargetOs,
    Type,
};
use golda::span::Span;
use golda::stdlib::StdFn;

fn i(value: i64) -> SirExpr {
    SirExpr::Int(value)
}

fn v(slot: usize) -> SirExpr {
    SirExpr::Var(slot)
}

fn ret(value: SirExpr) -> SirStmt {
    SirStmt::Return(Some(value))
}

fn expr(value: SirExpr) -> SirStmt {
    SirStmt::Expr(value)
}

fn bind(slot: usize, value: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init: value }
}

fn call(name: &str, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::Call {
        func_name: name.into(),
        args,
    }
}

fn exit(value: SirExpr) -> SirExpr {
    SirExpr::StdCall {
        func: StdFn::Exit,
        args: vec![value],
    }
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
    types
        .into_iter()
        .enumerate()
        .map(|(index, ty)| LocalSlot {
            name: format!("v{index}"),
            qword_count: ty.byte_size(&[]).div_ceil(8).max(1),
            ty,
        })
        .collect()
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
    let params = params
        .into_iter()
        .enumerate()
        .map(|(slot, ty)| (format!("p{slot}"), ty, slot))
        .collect();
    SirFunc {
        name: name.into(),
        params,
        ret_ty: result,
        locals: local_slots(local_types),
        body,
        is_pure: false,
        is_async: false,
        span: Span::new(0, 0),
    }
}

fn program(funcs: Vec<SirFunc>) -> CompiledProgram {
    CompiledProgram {
        funcs,
        strings: vec![],
        structs: vec![],
        enums: vec![],
        report: Default::default(),
    }
}

fn main_function(value: SirExpr) -> SirFunc {
    function("main", vec![], vec![], Type::int(), vec![ret(value)])
}

fn mark_function() -> SirFunc {
    // The return is unreachable at runtime, but gives the call a valid Int
    // result type for use in arbitrary raw-SIR operand positions.
    function(
        "mark",
        vec![Type::int()],
        vec![],
        Type::int(),
        vec![expr(exit(v(0))), ret(i(0))],
    )
}

fn condition_function() -> SirFunc {
    function(
        "condition",
        vec![],
        vec![],
        Type::Bool,
        vec![expr(exit(i(43))), ret(SirExpr::Bool(true))],
    )
}

fn outer_function() -> SirFunc {
    function(
        "outer",
        vec![Type::int(), Type::int()],
        vec![],
        Type::int(),
        vec![ret(binary(BinOp::Add, v(0), v(1)))],
    )
}

fn with_main(value: SirExpr, helpers: Vec<SirFunc>) -> CompiledProgram {
    let mut funcs = vec![main_function(value)];
    funcs.extend(helpers);
    program(funcs)
}

fn argument_order_program() -> CompiledProgram {
    with_main(
        call(
            "outer",
            vec![call("mark", vec![i(41)]), call("mark", vec![i(42)])],
        ),
        vec![mark_function(), outer_function()],
    )
}

fn lea_order_program() -> CompiledProgram {
    with_main(
        SirExpr::Lea {
            base: Some(Box::new(call("mark", vec![i(41)]))),
            index: Box::new(call("mark", vec![i(42)])),
            scale: 1,
            disp: 0,
        },
        vec![mark_function()],
    )
}

fn trivial_base_lea_program() -> CompiledProgram {
    with_main(
        SirExpr::Lea {
            base: Some(Box::new(i(7))),
            index: Box::new(call("mark", vec![i(42)])),
            scale: 2,
            disp: 3,
        },
        vec![mark_function()],
    )
}

fn select_condition_program() -> CompiledProgram {
    with_main(
        SirExpr::Select {
            cond: Box::new(call("condition", vec![])),
            then_val: Box::new(call("mark", vec![i(101)])),
            else_val: Box::new(call("mark", vec![i(102)])),
        },
        vec![mark_function(), condition_function()],
    )
}

fn select_untouched_branch_program() -> CompiledProgram {
    with_main(
        SirExpr::Select {
            cond: Box::new(SirExpr::Bool(true)),
            then_val: Box::new(i(42)),
            else_val: Box::new(call("mark", vec![i(102)])),
        },
        vec![mark_function()],
    )
}

fn slice_get_oob_program() -> CompiledProgram {
    let array = Type::Array(Box::new(Type::int()), 1);
    let slice = Type::Slice {
        elem: Box::new(Type::int()),
        mutable: true,
    };
    let get = SirExpr::StdCall {
        func: StdFn::SliceGet {
            elem_size: 8,
            signed: true,
            bits: 64,
            is_f32: false,
        },
        // One element exists; index one is deliberately out of bounds.
        args: vec![v(1), i(1)],
    };
    let main = function(
        "main",
        vec![],
        vec![array, slice],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ArrayRepeat {
                    slot: 0,
                    val: Box::new(i(7)),
                    len: 1,
                },
            ),
            bind(
                1,
                SirExpr::StdCall {
                    func: StdFn::SliceFromArray,
                    args: vec![v(0), i(1)],
                },
            ),
            ret(get),
        ],
    );
    program(vec![main])
}

fn identity_function(name: &str) -> SirFunc {
    function(
        name,
        vec![Type::int()],
        vec![],
        Type::int(),
        vec![ret(v(0))],
    )
}

/// Raw-SIR arithmetic helpers deliberately contain an initialized aggregate
/// local. The range pass documents that aggregate functions are outside its
/// partial coverage; this lets the execution pins exercise runtime traps while
/// still requiring every other verifier check to pass. Operands arrive through
/// calls, never through a constant `1/0` fixture.
fn runtime_binary_function(op: BinOp) -> SirFunc {
    let array = Type::Array(Box::new(Type::int()), 1);
    function(
        "runtime_binary",
        vec![Type::int(), Type::int()],
        vec![array],
        Type::int(),
        vec![
            bind(
                2,
                SirExpr::ArrayRepeat {
                    slot: 2,
                    val: Box::new(i(0)),
                    len: 1,
                },
            ),
            ret(binary(op, v(0), v(1))),
        ],
    )
}

fn runtime_std_function(func: StdFn, fallback: SirExpr) -> SirFunc {
    let array = Type::Array(Box::new(Type::int()), 1);
    let call = SirExpr::StdCall {
        func,
        args: vec![v(0), v(1), fallback],
    };
    function(
        "runtime_std",
        vec![Type::int(), Type::int()],
        vec![array],
        Type::int(),
        vec![
            bind(
                2,
                SirExpr::ArrayRepeat {
                    slot: 2,
                    val: Box::new(i(0)),
                    len: 1,
                },
            ),
            ret(call),
        ],
    )
}

fn runtime_binary_program(op: BinOp, lhs: i64, rhs: i64, addend: i64) -> CompiledProgram {
    let value = binary(
        BinOp::Add,
        call(
            "runtime_binary",
            vec![call("value", vec![i(lhs)]), call("value", vec![i(rhs)])],
        ),
        i(addend),
    );
    with_main(
        value,
        vec![identity_function("value"), runtime_binary_function(op)],
    )
}

fn runtime_std_program(
    func: StdFn,
    lhs: i64,
    rhs: i64,
    fallback: SirExpr,
    addend: i64,
    helpers: Vec<SirFunc>,
) -> CompiledProgram {
    let value = binary(
        BinOp::Add,
        call(
            "runtime_std",
            vec![call("value", vec![i(lhs)]), call("value", vec![i(rhs)])],
        ),
        i(addend),
    );
    let mut all_helpers = vec![identity_function("value"), runtime_std_function(func, fallback)];
    all_helpers.extend(helpers);
    with_main(value, all_helpers)
}

fn slice_set_program(index: SirExpr, value: SirExpr, readback: bool) -> CompiledProgram {
    let array = Type::Array(Box::new(Type::int()), 1);
    let slice = Type::Slice {
        elem: Box::new(Type::int()),
        mutable: true,
    };
    let set = SirExpr::StdCall {
        func: StdFn::SliceSet {
            elem_size: 8,
            is_f32: false,
        },
        args: vec![v(1), index, value],
    };
    let result = if readback {
        SirExpr::StdCall {
            func: StdFn::SliceGet {
                elem_size: 8,
                signed: true,
                bits: 64,
                is_f32: false,
            },
            args: vec![v(1), i(0)],
        }
    } else {
        i(0)
    };
    let main = function(
        "main",
        vec![],
        vec![array, slice],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ArrayRepeat {
                    slot: 0,
                    val: Box::new(i(7)),
                    len: 1,
                },
            ),
            bind(
                1,
                SirExpr::StdCall {
                    func: StdFn::SliceFromArray,
                    args: vec![v(0), i(1)],
                },
            ),
            expr(set),
            ret(result),
        ],
    );
    program(vec![main])
}

fn slice_set_order_program() -> CompiledProgram {
    let mut program = slice_set_program(
        call("mark", vec![i(41)]),
        call("mark", vec![i(42)]),
        false,
    );
    program.funcs.push(mark_function());
    program
}

fn slice_set_computed_base_order_program() -> CompiledProgram {
    let array = Type::Array(Box::new(Type::int()), 1);
    let view = || SirExpr::StdCall {
        func: StdFn::SliceFromArray,
        args: vec![v(0), i(1)],
    };
    let computed_base = SirExpr::Select {
        cond: Box::new(call("condition", vec![])),
        then_val: Box::new(view()),
        else_val: Box::new(view()),
    };
    let set = SirExpr::StdCall {
        func: StdFn::SliceSet {
            elem_size: 8,
            is_f32: false,
        },
        args: vec![
            computed_base,
            call("mark", vec![i(41)]),
            call("mark", vec![i(42)]),
        ],
    };
    let main = function(
        "main",
        vec![],
        vec![array],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ArrayRepeat {
                    slot: 0,
                    val: Box::new(i(7)),
                    len: 1,
                },
            ),
            expr(set),
            ret(i(0)),
        ],
    );
    let mut program = program(vec![main]);
    program.funcs.push(condition_function());
    program.funcs.push(mark_function());
    program
}

fn range_end_counter_function() -> SirFunc {
    let slice = Type::Slice {
        elem: Box::new(Type::int()),
        mutable: true,
    };
    let get = SirExpr::StdCall {
        func: StdFn::SliceGet {
            elem_size: 8,
            signed: true,
            bits: 64,
            is_f32: false,
        },
        args: vec![v(0), i(0)],
    };
    let set = SirExpr::StdCall {
        func: StdFn::SliceSet {
            elem_size: 8,
            is_f32: false,
        },
        args: vec![v(0), i(0), binary(BinOp::Add, get, i(1))],
    };
    function(
        "end_counter",
        vec![slice, Type::int()],
        vec![],
        Type::int(),
        vec![expr(set), ret(v(1))],
    )
}

/// The helper increments the first element of the slice and returns its
/// requested bound.  The process exit status is therefore the number of times
/// the effective `end` expression actually executed.
fn for_range_end_counter_program(trip_count: i64) -> CompiledProgram {
    let array = Type::Array(Box::new(Type::int()), 1);
    let slice = Type::Slice {
        elem: Box::new(Type::int()),
        mutable: true,
    };
    let get_counter = SirExpr::StdCall {
        func: StdFn::SliceGet {
            elem_size: 8,
            signed: true,
            bits: 64,
            is_f32: false,
        },
        args: vec![v(1), i(0)],
    };
    let main = function(
        "main",
        vec![],
        vec![array, slice, Type::int()],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ArrayRepeat {
                    slot: 0,
                    val: Box::new(i(0)),
                    len: 1,
                },
            ),
            bind(
                1,
                SirExpr::StdCall {
                    func: StdFn::SliceFromArray,
                    args: vec![v(0), i(1)],
                },
            ),
            SirStmt::ForRange {
                iter_slot: 2,
                start: i(0),
                end: call("end_counter", vec![v(1), i(trip_count)]),
                body: vec![],
                is_parallel: false,
            },
            ret(get_counter),
        ],
    );
    program(vec![main, range_end_counter_function()])
}

fn trace_function() -> SirFunc {
    function(
        "trace",
        vec![Type::int()],
        vec![],
        Type::int(),
        vec![
            expr(SirExpr::StdCall {
                func: StdFn::Println,
                args: vec![i(0), v(0)],
            }),
            ret(v(0)),
        ],
    )
}

/// Effectful ParReduce operands print their values when evaluated.  The
/// result is returned as the process status, while stdout records the actual
/// evaluation order and multiplicity.
fn par_reduce_order_program(start: i64, end: i64, init: i64) -> CompiledProgram {
    let main = function(
        "main",
        vec![],
        vec![Type::int(), Type::int()],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ParReduce {
                    iter_slot: 1,
                    start: Box::new(call("trace", vec![i(start)])),
                    end: Box::new(call("trace", vec![i(end)])),
                    init: Box::new(call("trace", vec![i(init)])),
                    op: ReduceOp::Add,
                    body_expr: Box::new(i(1)),
                },
            ),
            ret(v(0)),
        ],
    );
    program(vec![main, trace_function()])
}

fn specialized_par_reduce_program() -> CompiledProgram {
    let main = function(
        "main",
        vec![],
        vec![
            Type::Array(Box::new(Type::int()), 4),
            Type::int(),
            Type::int(),
        ],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ArrayRepeat {
                    slot: 0,
                    val: Box::new(i(1)),
                    len: 4,
                },
            ),
            bind(
                1,
                SirExpr::ParReduce {
                    iter_slot: 2,
                    start: Box::new(call("trace", vec![i(0)])),
                    end: Box::new(call("trace", vec![i(4)])),
                    init: Box::new(call("trace", vec![i(1)])),
                    op: ReduceOp::Add,
                    body_expr: Box::new(SirExpr::Index {
                        base_slot: 0,
                        idx: Box::new(v(2)),
                        elem_size: 8,
                    }),
                },
            ),
            ret(v(1)),
        ],
    );
    program(vec![main, trace_function()])
}

fn fixtures() -> Vec<(&'static str, CompiledProgram, i32)> {
    vec![
        ("argument_order", argument_order_program(), 41),
        ("lea_order", lea_order_program(), 41),
        ("trivial_base_lea", trivial_base_lea_program(), 42),
        ("select_condition", select_condition_program(), 43),
        ("select_untouched_branch", select_untouched_branch_program(), 42),
        ("slice_get_oob", slice_get_oob_program(), 102),
        ("div_zero", runtime_binary_program(BinOp::Div, 1, 0, 42), 102),
        ("div_overflow", runtime_binary_program(BinOp::Div, i64::MIN, -1, 42), 102),
        ("rem_zero", runtime_binary_program(BinOp::Rem, 1, 0, 42), 102),
        ("rem_overflow", runtime_binary_program(BinOp::Rem, i64::MIN, -1, 42), 102),
        ("div_valid", runtime_binary_program(BinOp::Div, -7, 2, 42), 39),
        ("rem_valid", runtime_binary_program(BinOp::Rem, -7, 2, 42), 41),
        ("safe_div_zero", runtime_binary_program(BinOp::SafeDiv, 1, 0, 42), 42),
        ("safe_div_overflow", runtime_binary_program(BinOp::SafeDiv, i64::MIN, -1, 42), 42),
        ("safe_div_valid", runtime_binary_program(BinOp::SafeDiv, 7, 2, 42), 45),
        (
            "div_or_zero",
            runtime_std_program(
                StdFn::DivOr,
                1,
                0,
                call("fallback_value", vec![i(73)]),
                42,
                vec![identity_function("fallback_value")],
            ),
            115,
        ),
        (
            "div_or_overflow",
            runtime_std_program(
                StdFn::DivOr,
                i64::MIN,
                -1,
                call("fallback_value", vec![i(74)]),
                42,
                vec![identity_function("fallback_value")],
            ),
            116,
        ),
        (
            "div_or_valid_lazy",
            runtime_std_program(
                StdFn::DivOr,
                7,
                2,
                call("mark", vec![i(99)]),
                42,
                vec![mark_function()],
            ),
            45,
        ),
        (
            "mod_or_zero",
            runtime_std_program(
                StdFn::ModOr,
                1,
                0,
                call("fallback_value", vec![i(75)]),
                42,
                vec![identity_function("fallback_value")],
            ),
            117,
        ),
        (
            "mod_or_overflow",
            runtime_std_program(
                StdFn::ModOr,
                i64::MIN,
                -1,
                call("fallback_value", vec![i(76)]),
                42,
                vec![identity_function("fallback_value")],
            ),
            118,
        ),
        (
            "mod_or_valid_lazy",
            runtime_std_program(
                StdFn::ModOr,
                7,
                2,
                call("mark", vec![i(99)]),
                42,
                vec![mark_function()],
            ),
            43,
        ),
        ("slice_set_oob", slice_set_program(i(1), i(99), false), 102),
        ("slice_set_roundtrip", slice_set_program(i(0), i(91), true), 91),
        ("slice_set_index_before_value", slice_set_order_program(), 41),
        ("slice_set_computed_base_first", slice_set_computed_base_order_program(), 43),
    ]
}

fn for_range_bound_order_program() -> CompiledProgram {
    let main = function(
        "main",
        vec![],
        vec![Type::int()],
        Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: call("trace", vec![i(2)]),
                end: call("trace", vec![i(5)]),
                body: vec![],
                is_parallel: false,
            },
            ret(i(0)),
        ],
    );
    program(vec![main, trace_function()])
}

fn cross_target_for_range_program() -> CompiledProgram {
    let main = function(
        "main",
        vec![],
        vec![Type::int()],
        Type::int(),
        vec![
            SirStmt::ForRange {
                iter_slot: 0,
                start: i(0),
                end: i(1),
                body: vec![],
                is_parallel: false,
            },
            ret(i(0)),
        ],
    );
    program(vec![main])
}

fn cross_target_par_reduce_program() -> CompiledProgram {
    let main = function(
        "main",
        vec![],
        vec![Type::int(), Type::int()],
        Type::int(),
        vec![
            bind(
                0,
                SirExpr::ParReduce {
                    iter_slot: 1,
                    start: Box::new(i(0)),
                    end: Box::new(i(1)),
                    init: Box::new(i(0)),
                    op: ReduceOp::Add,
                    body_expr: Box::new(i(1)),
                },
            ),
            ret(v(0)),
        ],
    );
    program(vec![main])
}

fn native_range_fixtures() -> Vec<(&'static str, CompiledProgram, i32)> {
    vec![
        ("for_range_end_empty", for_range_end_counter_program(0), 1),
        ("for_range_end_one", for_range_end_counter_program(1), 1),
        ("for_range_end_two", for_range_end_counter_program(2), 1),
        ("for_range_end_three", for_range_end_counter_program(3), 1),
        ("for_range_end_four", for_range_end_counter_program(4), 1),
        ("for_range_end_five", for_range_end_counter_program(5), 1),
        ("for_range_end_six", for_range_end_counter_program(6), 1),
        ("for_range_end_seven", for_range_end_counter_program(7), 1),
        ("for_range_end_eight", for_range_end_counter_program(8), 1),
    ]
}

fn emit_target(program: &CompiledProgram, target: TargetOs) -> Vec<u8> {
    golda::sir_verify::verify_program(program).unwrap();
    match target {
        TargetOs::LinuxX86_64 => {
            golda::codegen_x86_64::CodegenX86_64::emit_binary(program, target)
        }
        TargetOs::LinuxAarch64 => golda::codegen_aarch64::emit_linux_aarch64_elf(program),
        TargetOs::LinuxRiscv64 => golda::codegen_riscv64::emit_linux_riscv64_elf(program),
        other => panic!("unexpected execution target {other:?}"),
    }
    .unwrap_or_else(|error| panic!("{target:?}: {}", error.title))
}

fn write_executable(label: &str, bytes: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "golda_backend_order_{label}_{}_{sequence}",
        std::process::id()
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
fn run_x86_bytes_with_mmap_fault(
    label: &str,
    bytes: &[u8],
) -> (std::process::Output, String) {
    let path = write_executable(label, bytes);
    let report = std::env::temp_dir().join(format!(
        "golda_backend_order_{label}_{}_mmap.json",
        std::process::id()
    ));
    let mut command = std::process::Command::new("python3");
    command
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/support/linux_syscall_fault.py"),
        )
        .arg(&report)
        .arg("1") // refuse every mmap, forcing the serial fallback
        .arg("0")
        .arg("0")
        .arg(&path);
    let mut output = crate::spawn::output_command(command, &path);
    // The ptrace helper prints its own diagnostic pid line.  Remove only
    // that harness line so the pin observes the guest program's stdout.
    if output.stdout.starts_with(b"pid ") {
        if let Some(newline) = output.stdout.iter().position(|byte| *byte == b'\n') {
            output.stdout.drain(..=newline);
        }
    }
    let report_text = std::fs::read_to_string(&report).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&report).unwrap();
    (output, report_text)
}

#[test]
fn raw_fixtures_verify_and_emit_for_cross_targets() {
    for (label, program, _) in fixtures() {
        for (target, machine) in [
            (TargetOs::LinuxAarch64, 183u16),
            (TargetOs::LinuxRiscv64, 243u16),
        ] {
            let bytes = emit_target(&program, target);
            assert_eq!(bytes.len() >= 20, true, "{label} {target:?} ELF header");
            assert_eq!(
                u16::from_le_bytes([bytes[18], bytes[19]]),
                machine,
                "{label} {target:?} ELF machine"
            );
        }
    }
}

#[test]
fn unsupported_range_forms_remain_e0902_for_cross_targets() {
    // The fresh-main cross-target capability gate rejects these SIR forms
    // before either backend emitter runs.  Keep that fail-closed behavior
    // visible rather than claiming a QEMU execution pin for an unreachable
    // form.  Native x86 execution pins cover the reachable backend paths;
    // these cross-target forms deliberately have no executed QEMU claim.
    for (label, program) in [
        ("for_range", cross_target_for_range_program()),
        ("par_reduce", cross_target_par_reduce_program()),
    ] {
        golda::sir_verify::verify_program(&program).unwrap();
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let result = match target {
                TargetOs::LinuxAarch64 => {
                    golda::codegen_aarch64::emit_linux_aarch64_elf(&program)
                }
                TargetOs::LinuxRiscv64 => {
                    golda::codegen_riscv64::emit_linux_riscv64_elf(&program)
                }
                _ => unreachable!(),
            };
            let error = result.unwrap_err();
            assert_eq!(error.code, "E0902", "{label} {target:?}: {error:?}");
        }
    }
}

#[test]
fn unsupported_slice_set_shape_is_e0902_for_cross_targets() {
    // Keep the slice itself in the cross-target ABI subset. The store descriptor
    // is deliberately unsupported, so this exercises the intrinsic capability
    // gate rather than being masked by an earlier element-type rejection.
    let elem = Type::int();
    let array = Type::Array(Box::new(elem.clone()), 1);
    let slice = Type::Slice {
        elem: Box::new(elem),
        mutable: true,
    };
    let main = function(
        "main",
        vec![array, slice],
        vec![],
        Type::int(),
        vec![
            expr(SirExpr::StdCall {
                func: StdFn::SliceSet {
                    elem_size: 4,
                    is_f32: false,
                },
                args: vec![v(1), i(0), i(7)],
            }),
            ret(i(0)),
        ],
    );
    let program = program(vec![main]);
    // This is intentionally a raw target-gate input: the descriptor does not
    // describe the slice's eight-byte elements and therefore must not be
    // required to pass the general logical verifier first.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let error = golda::sir_verify::verify_target(&program, target).unwrap_err();
        assert_eq!(error.code, "E0902", "{target:?}: {}", error.title);
        assert!(
            error.title.contains("SliceSet") && error.title.contains("not implemented"),
            "{target:?}: {}",
            error.title
        );
    }
}

#[test]
fn unsupported_slice_get_descriptor_is_e0902_for_cross_targets() {
    let elem = Type::int();
    let array = Type::Array(Box::new(elem.clone()), 1);
    let slice = Type::Slice {
        elem: Box::new(elem),
        mutable: true,
    };
    for func in [
        StdFn::SliceGet {
            elem_size: 8,
            signed: false,
            bits: 64,
            is_f32: false,
        },
        StdFn::SliceGet {
            elem_size: 8,
            signed: true,
            bits: 64,
            is_f32: true,
        },
    ] {
        let main = function(
            "main",
            vec![array.clone(), slice.clone()],
            vec![],
            Type::int(),
            vec![
                expr(SirExpr::StdCall {
                    func,
                    args: vec![v(1), i(0)],
                }),
                ret(i(0)),
            ],
        );
        let program = program(vec![main]);
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = golda::sir_verify::verify_target(&program, target).unwrap_err();
            assert_eq!(error.code, "E0902", "{func:?} {target:?}: {}", error.title);
            assert!(
                error.title.contains("SliceGet") && error.title.contains("not implemented"),
                "{func:?} {target:?}: {}",
                error.title
            );
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_raw_execution_pins() {
    for (label, program, expected) in fixtures().into_iter().chain(native_range_fixtures()) {
        let bytes = emit_target(&program, TargetOs::LinuxX86_64);
        let output = run_x86_bytes(label, &bytes);
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{label}: status={:?} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn specialized_par_reduce_fallback_emits_for_windows() {
    // This is an emission pin only: the array-index body selects the
    // specialized additive fallback on the serial x86 backend, but no Windows
    // execution is claimed by this test.
    let program = specialized_par_reduce_program();
    golda::sir_verify::verify_program(&program).unwrap();
    let bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary(
        &program,
        TargetOs::WindowsX86_64,
    )
    .unwrap_or_else(|error| panic!("Windows specialized fallback emission: {error:?}"));
    assert!(bytes.starts_with(b"MZ"), "expected a PE32+ image");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_for_range_bound_order_is_start_then_end() {
    let bytes = emit_target(&for_range_bound_order_program(), TargetOs::LinuxX86_64);
    let output = run_x86_bytes("for_range_bound_order", &bytes);
    assert_eq!(output.status.code(), Some(0), "{:?}", output.status);
    assert_eq!(output.stdout, b"2\n5\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_bound_order_and_multiplicity() {
    for (label, start, end, init, expected) in [
        ("par_reduce_order", 0, 4, 1, 5),
        ("par_reduce_nonzero_start_order", 2, 5, 1, 4),
        ("par_reduce_empty_order", 4, 0, 1, 1),
    ] {
        let bytes = emit_target(
            &par_reduce_order_program(start, end, init),
            TargetOs::LinuxX86_64,
        );
        let output = run_x86_bytes(label, &bytes);
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{label}: status={:?} stdout={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            format!("{start}\n{end}\n{init}\n").as_bytes(),
            "{label}: operands must execute once in start -> end -> init order"
        );
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_array_body_preserves_operand_order() {
    let bytes = emit_target(
        &specialized_par_reduce_program(),
        TargetOs::LinuxX86_64,
    );
    let output = run_x86_bytes("par_reduce_array_body", &bytes);
    assert_eq!(output.status.code(), Some(5), "{:?}", output.status);
    assert_eq!(output.stdout, b"0\n4\n1\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_par_reduce_mmap_fallback_reuses_operands() {
    for (label, start, end, init, expected) in [
        ("par_reduce_mmap_fallback", 0, 4, 1, 5),
    ] {
        let bytes = emit_target(
            &par_reduce_order_program(start, end, init),
            TargetOs::LinuxX86_64,
        );
        let (output, report) = run_x86_bytes_with_mmap_fault(label, &bytes);
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{label}: status={:?} stdout={} stderr={} report={report}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            format!("{start}\n{end}\n{init}\n").as_bytes(),
            "{label}: fallback re-evaluated or reordered an operand"
        );
        assert!(
            report.contains("\"mmap_failed\": 1") && report.contains("\"injected\": 1"),
            "{label}: fault injection did not take the mmap-failure path: {report}"
        );
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_general_call_stack_materialization_is_left_to_right() {
    let source = r#"
fn mark(x: int) -> int { println(x); return x }
fn sink(a0: int, a1: int, a2: int, a3: int, a4: int, a5: int, a6: int, a7: int) -> int {
    println(99)
    return 0
}
fn main() -> int {
    return sink(mark(1), mark(2), mark(3), mark(4), mark(5), mark(6), mark(7), mark(8))
}
"#;
    let artifact = golda::compile_source_with_options(
        source,
        TargetOs::LinuxX86_64,
        Default::default(),
        golda::ast::OptTier::O0,
        None,
    )
    .unwrap();
    let output = run_x86_bytes("stack_call_order", &artifact.bytes);
    assert_eq!(output.status.code(), Some(0), "{:?}", output.status);
    assert_eq!(output.stdout, b"1\n2\n3\n4\n5\n6\n7\n8\n99\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_aggregate_materialization_is_left_to_right() {
    let source = r#"
struct Pair { x: int, y: int }
fn make(x: int) -> Pair { println(x); return Pair::{x:x, y:x+1} }
fn mark(x: int) -> int { println(x); return x }
fn sum(pair: Pair, z: int) -> int { println(99); return pair.x + pair.y + z }
fn main() -> int { return sum(make(1), mark(2)) }
"#;
    let artifact = golda::compile_source_with_options(
        source,
        TargetOs::LinuxX86_64,
        Default::default(),
        golda::ast::OptTier::O0,
        None,
    )
    .unwrap();
    let output = run_x86_bytes("aggregate_call_order", &artifact.bytes);
    assert_eq!(output.status.code(), Some(5), "{:?}", output.status);
    assert_eq!(output.stdout, b"1\n2\n99\n");
}

/// The QEMU workflow sets both variables. A normal host test run without them
/// performs emission checks only; it never claims a QEMU execution took place.
#[test]
fn qemu_execution_pins_when_requested() {
    let (Ok(target_name), Ok(qemu)) = (
        std::env::var("GOLDA_QEMU_TARGET"),
        std::env::var("GOLDA_QEMU"),
    ) else {
        return;
    };
    let target = match target_name.as_str() {
        "linux-aarch64" => TargetOs::LinuxAarch64,
        "linux-riscv64" => TargetOs::LinuxRiscv64,
        other => panic!("unknown GOLDA_QEMU_TARGET {other}"),
    };
    for (label, program, expected) in fixtures() {
        let bytes = emit_target(&program, target);
        let path = write_executable(label, &bytes);
        let mut command = std::process::Command::new(&qemu);
        command.arg(&path);
        let output = crate::spawn::try_output_command(command, &path)
            .unwrap_or_else(|error| panic!("failed to run {qemu} for {label}: {error}"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{label} under {qemu}: status={:?} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[path = "support/spawn.rs"]
mod spawn;
