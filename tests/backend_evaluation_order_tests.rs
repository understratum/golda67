#![forbid(unsafe_code)]
//! Execution pins for backend operand evaluation and materialization.
//!
//! The raw-SIR fixtures use helper functions with `exit` statements rather
//! than using `exit` as a value: `Exit` has a `Void` result and is therefore
//! intentionally not a valid integer operand in checked SIR.

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, TargetOs, Type,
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

fn fixtures() -> Vec<(&'static str, CompiledProgram, i32)> {
    vec![
        ("argument_order", argument_order_program(), 41),
        ("lea_order", lea_order_program(), 41),
        ("trivial_base_lea", trivial_base_lea_program(), 42),
        ("select_condition", select_condition_program(), 43),
        ("select_untouched_branch", select_untouched_branch_program(), 42),
        ("slice_get_oob", slice_get_oob_program(), 102),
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

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_raw_execution_pins() {
    for (label, program, expected) in fixtures() {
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
