#![forbid(unsafe_code)]
//! R1 slice 1: width-aware `clz` / `ctz` / `pop_count` / `byte_swap` for narrow
//! `BitInt` operands (n = operand bit width).
//!
//! Expected values are the measured width semantics from the R1 probe
//! (PR #265, comment 8266753597), coordinator-confirmed. Before this slice the
//! same programs returned 64-bit results (for example `clz(u8 1)` gave 63).
//! Every value is checked on the runtime path (`@black_box` operand), on the
//! constant-fold path (literal operand), on native O0-O3, and in `reference_eval`.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

const OPS: [&str; 4] = ["clz", "ctz", "pop_count", "byte_swap"];

/// (type, operand value, [clz, ctz, pop_count, byte_swap])
const ROWS: &[(&str, i64, [i64; 4])] = &[
    ("u8", 1, [7, 0, 1, 1]),
    ("u8", 128, [0, 7, 1, 128]),
    ("u8", 0, [8, 8, 0, 0]),
    ("u16", 1, [15, 0, 1, 256]),
    ("u16", 32768, [0, 15, 1, 128]),
    ("u16", 256, [7, 8, 1, 1]),
    ("u32", 1, [31, 0, 1, 16777216]),
    ("u32", 2147483648, [0, 31, 1, 128]),
    ("u32", 65536, [15, 16, 1, 256]),
    ("i8", 1, [7, 0, 1, 1]),
    ("i8", -1, [0, 0, 8, -1]),
    ("i8", -128, [0, 7, 1, -128]),
    ("i16", 1, [15, 0, 1, 256]),
    ("i16", -1, [0, 0, 16, -1]),
    ("i16", -32768, [0, 15, 1, 128]),
    ("i32", 1, [31, 0, 1, 16777216]),
    ("i32", -1, [0, 0, 32, -1]),
    ("i32", -2147483648, [0, 31, 1, 128]),
];

/// Runtime path (`@black_box` operand) then constant path (literal operand).
fn source(ty: &str, v: i64) -> String {
    let mut s = String::new();
    for op in OPS {
        s.push_str(&format!(
            "fn {op}_v() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    return @{op}(x)\n}}\n"
        ));
        s.push_str(&format!(
            "fn {op}_c() -> int {{\n    return @{op}({ty}({v}))\n}}\n"
        ));
    }
    s.push_str("fn main() {\n");
    for op in OPS {
        s.push_str(&format!("    println({op}_v())\n"));
    }
    for op in OPS {
        s.push_str(&format!("    println({op}_c())\n"));
    }
    s.push_str("}\n");
    s
}

fn expected_lines(expect: &[i64; 4]) -> Vec<i64> {
    let mut v = expect.to_vec();
    v.extend_from_slice(expect);
    v
}

fn native_run(src: &str, tag: &str, tier: OptTier) -> Vec<i64> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r1width_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r1width_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write source");
    golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|e| panic!("compile {tag}: {e}"));
    let out = std::process::Command::new(&bin_path)
        .output()
        .unwrap_or_else(|e| panic!("run {tag}: {e}"));
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().parse::<i64>().unwrap_or_else(|_| panic!("non-int output {l:?} for {tag}")))
        .collect()
}

fn reference_run(src: &str, tag: &str) -> Vec<i64> {
    let p = golda::compile_to_sir_with_tier(src, OptTier::O0)
        .unwrap_or_else(|e| panic!("sir {tag}: {e}"));
    let names: Vec<String> = OPS
        .iter()
        .map(|op| format!("{op}_v"))
        .chain(OPS.iter().map(|op| format!("{op}_c")))
        .collect();
    names
        .iter()
        .map(|name| {
            let mut fuel = 1_000_000usize;
            match evaluate(&p, name, &[], &mut fuel) {
                Ok(Value::Int(i)) => i,
                other => panic!("{tag} {name}: unexpected {other:?}"),
            }
        })
        .collect()
}

#[test]
fn narrow_bit_intrinsics_match_operand_width_on_all_engines() {
    for &(ty, v, expect) in ROWS {
        let tag = format!("{ty}_{}", v.to_string().replace('-', "m"));
        let src = source(ty, v);
        let want = expected_lines(&expect);
        assert_eq!(reference_run(&src, &tag), want, "reference_eval {ty} {v}");
        for (tier, label) in [
            (OptTier::O0, "O0"),
            (OptTier::O1, "O1"),
            (OptTier::O2, "O2"),
            (OptTier::O3, "O3"),
        ] {
            assert_eq!(
                native_run(&src, &format!("{tag}_{label}"), tier),
                want,
                "native {label} {ty} {v}"
            );
        }
    }
}
