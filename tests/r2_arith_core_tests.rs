#![forbid(unsafe_code)]
//! R2 / A2 pins for selfhost/core/arith.gld (checked i64 receipts).
//! Native O0/O2 must match the pinned table. reference_eval and oracle_vm
//! must match for div/mod. add/sub/mul use @overflow_*/@wrap_*, which those
//! engines do not support yet (measured: Unsupported); they are pinned as
//! Unsupported. Tracked as the A4 follow-up in docs/GOLDA_R2_ARITHMETIC.md.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, EvalError, Value};

const CORE: &str = include_str!("../selfhost/core/arith.gld");
const MIN: &str = "-9223372036854775807 - 1";

// (op, a, b, expected ok, expected value when ok)
const CASES: &[(&str, &str, &str, bool, i64)] = &[
    ("div", "7", "2", true, 3),
    ("div", "-7", "2", true, -3),
    ("div", "7", "-2", true, -3),
    ("div", "-7", "-2", true, 3),
    ("div", "7", "0", false, 0),
    ("div", MIN, "-1", false, 0),
    ("div", MIN, "1", true, i64::MIN),
    ("div", MIN, "2", true, -4611686018427387904),
    ("div", "5", "-1", true, -5),
    ("div", "0", "-1", true, 0),
    ("div", "-1", "-1", true, 1),
    ("mod", "7", "2", true, 1),
    ("mod", "-7", "2", true, -1),
    ("mod", "7", "-2", true, 1),
    ("mod", "7", "0", false, 0),
    ("mod", MIN, "-1", false, 0),
    ("mod", "5", "-1", true, 0),
    ("mod", MIN, "2", true, 0),
    ("add", "2", "3", true, 5),
    ("add", "9223372036854775807", "1", false, 0),
    ("add", MIN, "-1", false, 0),
    ("sub", MIN, "1", false, 0),
    ("sub", "2", "5", true, -3),
    ("mul", "9223372036854775807", "2", false, 0),
    ("mul", "-3", "4", true, -12),
    ("mul", "4294967296", "4294967296", false, 0),
];

fn program_source() -> String {
    let mut src = String::from(CORE);
    for (k, (op, a, b, _, _)) in CASES.iter().enumerate() {
        src.push_str(&format!(
            "fn ok_{k}() -> bool {{\n    let r = chk_{op}({a}, {b})\n    return r.ok\n}}\n"
        ));
        src.push_str(&format!(
            "fn val_{k}() -> int {{\n    let r = chk_{op}({a}, {b})\n    return r.value\n}}\n"
        ));
    }
    src.push_str("fn main() {\n");
    for k in 0..CASES.len() {
        src.push_str(&format!("    println(ok_{k}())\n    println(val_{k}())\n"));
    }
    src.push_str("}\n");
    src
}

fn native_output(src: &str, tag: &str, tier: OptTier) -> Vec<String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r2core_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r2core_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write source");
    golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|e| panic!("native {tag} compile failed: {}", e.replace('\u{1b}', "")));
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("native {tag} run failed: {e}"),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    assert!(out.status.success(), "native {tag} exited with {:?}", out.status.code());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .collect()
}

fn check_native(lines: &[String], tag: &str) {
    assert_eq!(lines.len(), CASES.len() * 2, "{tag}: line count");
    for (k, (op, a, b, ok, value)) in CASES.iter().enumerate() {
        let got_ok = &lines[2 * k];
        let want_ok = if *ok { "true" } else { "false" };
        assert_eq!(got_ok, want_ok, "{tag}: ok mismatch for {op}({a}, {b})");
        if *ok {
            assert_eq!(
                lines[2 * k + 1].parse::<i64>().expect("int line"),
                *value,
                "{tag}: value mismatch for {op}({a}, {b})"
            );
        }
    }
}

fn run_engines() {
    let src = program_source();
    let compiled = golda::compile_to_sir_with_tier(&src, OptTier::O0)
        .unwrap_or_else(|e| panic!("sir compile failed: {}", e.replace('\u{1b}', "")));

    check_native(&native_output(&src, "o0", OptTier::O0), "native_O0");
    check_native(&native_output(&src, "o2", OptTier::O2), "native_O2");

    let vm = PreparedProgram::new(&compiled).expect("prepare oracle_vm");
    for (k, (op, a, b, ok, value)) in CASES.iter().enumerate() {
        let label = format!("{op}({a}, {b})");
        let mut fuel = 2_000_000usize;
        let ref_ok = evaluate(&compiled, &format!("ok_{k}"), &[], &mut fuel);
        let mut scratch = Scratch::default();
        let mut fuel2 = 2_000_000usize;
        let vm_ok = vm.execute(&format!("ok_{k}"), &[], &mut fuel2, &mut scratch);
        if matches!(*op, "add" | "sub" | "mul") {
            // Pinned gap: @overflow_* / @wrap_* unsupported by these engines.
            assert_eq!(ref_ok, Err(EvalError::Unsupported), "reference_eval {label}");
            assert_eq!(vm_ok, Err(EvalError::Unsupported), "oracle_vm {label}");
            continue;
        }
        let want = Value::Bool(*ok);
        assert_eq!(ref_ok, Ok(want.clone()), "reference_eval ok {label}");
        assert_eq!(vm_ok, Ok(want), "oracle_vm ok {label}");
        if *ok {
            let mut f = 2_000_000usize;
            assert_eq!(
                evaluate(&compiled, &format!("val_{k}"), &[], &mut f),
                Ok(Value::Int(*value)),
                "reference_eval value {label}"
            );
            let mut f2 = 2_000_000usize;
            let mut s2 = Scratch::default();
            assert_eq!(
                vm.execute(&format!("val_{k}"), &[], &mut f2, &mut s2),
                Ok(Value::Int(*value)),
                "oracle_vm value {label}"
            );
        }
    }
}

#[test]
fn r2_checked_i64_receipts_match_native_and_engines() {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(run_engines)
        .expect("spawn")
        .join()
        .expect("core pin thread");
}
