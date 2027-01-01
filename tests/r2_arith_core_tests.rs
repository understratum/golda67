#![forbid(unsafe_code)]
//! R2 / A2 pins for selfhost/core/arith.gld (checked i64 receipts).
//! Native O0/O2 must match the pinned table for every receipt.
//! reference_eval and oracle_vm return Unsupported for struct-returning
//! receipts (measured; re-measured after A4 #285: still Unsupported --
//! the struct-return gap, independent of the intrinsics); the raw int
//! kernels raw_k must match the receipt value: bare `/`/`%` for div/mod
//! ok cases with divisor not 0 or -1, and @wrap_add/@wrap_sub/@wrap_mul
//! (black-box operands, so the engines evaluate the runtime StdCall
//! forms) for add/sub/mul ok cases -- flipped to spec pins after A4
//! #285 landed engine support (D-R2-ARITH-2, journal 036be72). Gaps are
//! tracked in docs/GOLDA_R2_ARITHMETIC.md (A4 follow-up).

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

// Indices of cases that also get a raw int kernel (div/mod ok with divisor
// not 0 or -1; add/sub/mul ok, where the raw intrinsic equals the receipt).
fn raw_cases() -> Vec<usize> {
    CASES
        .iter()
        .enumerate()
        .filter(|(_, (op, _, b, ok, _))| *ok && (!matches!(*op, "div" | "mod") || (*b != "0" && *b != "-1")))
        .map(|(k, _)| k)
        .collect()
}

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
    for k in raw_cases() {
        let (op, a, b, _, _) = CASES[k];
        match op {
            "div" | "mod" => {
                let sym = if op == "div" { "/" } else { "%" };
                src.push_str(&format!("fn raw_{k}() -> int {{\n    return ({a}) {sym} ({b})\n}}\n"));
            }
            // add/sub/mul raw kernels go through the @wrap_* intrinsics
            // with black-box operands so reference_eval/oracle_vm must
            // evaluate the runtime wrapping StdCalls (engine support
            // landed in A4 #285; pins flipped to spec in Phase A).
            _ => src.push_str(&format!(
                "fn raw_{k}() -> int {{\n    let x: int = @black_box({a})\n    let y: int = @black_box({b})\n    return @wrap_{op}(x, y)\n}}\n"
            )),
        }
    }
    src.push_str("fn main() {\n");
    for k in 0..CASES.len() {
        src.push_str(&format!("    println(ok_{k}())\n    println(val_{k}())\n"));
    }
    for k in raw_cases() {
        src.push_str(&format!("    println(raw_{k}())\n"));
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
    let raw = raw_cases();
    assert_eq!(lines.len(), CASES.len() * 2 + raw.len(), "{tag}: line count");
    for (i, k) in raw.iter().enumerate() {
        let (op, a, b, _, value) = CASES[*k];
        assert_eq!(
            lines[CASES.len() * 2 + i].parse::<i64>().expect("raw int line"),
            value,
            "{tag}: raw kernel mismatch for {op}({a}, {b})"
        );
    }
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
    let raw = raw_cases();
    for (k, (op, a, b, ok, value)) in CASES.iter().enumerate() {
        let label = format!("{op}({a}, {b})");
        // Receipts return a struct; reference_eval and oracle_vm do not support
        // struct-returning functions (measured on adaf75f, even without @black_box;
        // re-measured after A4 #285: still Unsupported in both engines for every
        // op -- struct-return, not the intrinsics, whose engine support landed
        // in #285 and is pinned via the raw kernels below).
        // Pinned as Unsupported; the gap is tracked in docs/GOLDA_R2_ARITHMETIC.md.
        for name in [format!("ok_{k}"), format!("val_{k}")] {
            let mut fuel = 2_000_000usize;
            assert_eq!(evaluate(&compiled, &name, &[], &mut fuel), Err(EvalError::Unsupported), "reference_eval {name} {label}");
            let mut fuel2 = 2_000_000usize;
            let mut scratch = Scratch::default();
            assert_eq!(vm.execute(&name, &[], &mut fuel2, &mut scratch), Err(EvalError::Unsupported), "oracle_vm {name} {label}");
        }
        // Raw int kernels must match the receipt value (spec pins).
        if raw.contains(&k) {
            let want = Value::Int(*value);
            let mut fuel = 2_000_000usize;
            assert_eq!(evaluate(&compiled, &format!("raw_{k}"), &[], &mut fuel), Ok(want.clone()), "reference_eval raw {label}");
            let mut fuel2 = 2_000_000usize;
            let mut scratch = Scratch::default();
            assert_eq!(vm.execute(&format!("raw_{k}"), &[], &mut fuel2, &mut scratch), Ok(want), "oracle_vm raw {label}");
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
