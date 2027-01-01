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

// ---------------------------------------------------------------------------
// R1 slice 1b: bit_reverse pins, typed-binding shift normalization, and the
// existing diagnostics for invalid operand types and shift counts.
// Measured in R1 probe v2/v3 (PR #270 comments); no new codes introduced.
// ---------------------------------------------------------------------------

/// (type, operand value, bit_reverse result on the constant-fold path).
/// Measured with reference_eval (probe v3). The runtime path has no executable
/// implementation on this target, see `bit_reverse_runtime_has_no_executable_path`.
const BIT_REVERSE_FOLD: &[(&str, i64, i64)] = &[
    ("u8", 128, 1),
    ("u8", 255, 255),
    ("u16", 1, 32768),
    ("u16", 32768, 1),
    ("u32", 1, 2147483648),
    ("u32", 2147483648, 1),
    ("i8", 1, -128),
    ("i8", -1, -1),
    ("i8", -128, 1),
    ("i16", 1, -32768),
    ("i16", -32768, 1),
    ("i32", 1, -2147483648),
    ("i32", -2147483648, 1),
];

fn constant_program(body: &str) -> String {
    format!("fn r() -> int {{\n    return {body}\n}}\nfn main() {{\n    println(r())\n}}\n")
}

fn native_compile_error(src: &str, tag: &str) -> Option<String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r1b1_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r1b1_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write source");
    let res = golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        OptTier::O0,
        None,
    );
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    res.err().map(|e| e.to_string())
}

#[test]
fn bit_reverse_constant_fold_matches_operand_width_native_and_reference() {
    for &(ty, v, want) in BIT_REVERSE_FOLD {
        let tag = format!("brfold_{ty}_{}", v.to_string().replace('-', "m"));
        let src = constant_program(&format!("@bit_reverse({ty}({v}))"));
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0)
            .unwrap_or_else(|e| panic!("sir {tag}: {e}"));
        let mut fuel = 1_000_000usize;
        match evaluate(&p, "r", &[], &mut fuel) {
            Ok(Value::Int(got)) => assert_eq!(got, want, "reference_eval bit_reverse {ty} {v}"),
            other => panic!("reference {tag}: unexpected {other:?}"),
        }
        for (tier, label) in [
            (OptTier::O0, "O0"),
            (OptTier::O1, "O1"),
            (OptTier::O2, "O2"),
            (OptTier::O3, "O3"),
        ] {
            assert_eq!(
                native_run(&src, &format!("{tag}_{label}"), tier),
                vec![want],
                "native {label} bit_reverse {ty} {v}"
            );
        }
    }
}

#[test]
fn bit_reverse_runtime_has_no_executable_path() {
    // Runtime operand: native lacks ReverseBits on LinuxX86_64 (E0902, existing),
    // and reference_eval reports Unsupported. Pinned as the current state.
    let src = "fn r() -> int {\n    let x: u8 = u8(@black_box(128))\n    return @bit_reverse(x)\n}\nfn main() {\n    println(r())\n}\n";
    let err = native_compile_error(src, "brrt").expect("native must reject runtime bit_reverse");
    assert!(err.contains("E0902"), "native runtime bit_reverse: {err}");
    let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("sir");
    let mut fuel = 1_000_000usize;
    match evaluate(&p, "r", &[], &mut fuel) {
        Err(e) => assert!(format!("{e:?}").contains("Unsupported"), "reference: {e:?}"),
        other => panic!("reference runtime bit_reverse: expected Unsupported, got {other:?}"),
    }
}

#[test]
fn typed_binding_shift_result_is_normalized_to_operand_width() {
    // `let y: T = x << k` and `@int_cast(T, x << k)` wrap to the operand width.
    // Measured native == reference_eval (probe v3).
    let cases: &[(&str, &str, i64)] = &[
        (
            "u8_let_shl",
            "fn r() -> int {\n    let x: u8 = u8(@black_box(128))\n    let y: u8 = x << 1\n    return @int_cast(int, y)\n}\nfn main() {\n    println(r())\n}\n",
            0,
        ),
        (
            "i8_let_shl",
            "fn r() -> int {\n    let x: i8 = i8(@black_box(1))\n    let y: i8 = x << 7\n    return @int_cast(int, y)\n}\nfn main() {\n    println(r())\n}\n",
            -128,
        ),
        (
            "u8_cast_shl",
            "fn r() -> int {\n    let x: u8 = u8(@black_box(128))\n    return @int_cast(int, @int_cast(u8, x << 1))\n}\nfn main() {\n    println(r())\n}\n",
            0,
        ),
    ];
    for &(tag, src, want) in cases {
        assert_eq!(native_run(src, &format!("norm_{tag}"), OptTier::O0), vec![want], "native {tag}");
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("sir");
        let mut fuel = 1_000_000usize;
        match evaluate(&p, "r", &[], &mut fuel) {
            Ok(Value::Int(got)) => assert_eq!(got, want, "reference {tag}"),
            other => panic!("reference {tag}: {other:?}"),
        }
    }
}

#[test]
fn invalid_operand_and_shift_count_use_existing_diagnostics() {
    // Codes are the existing ones measured in probe v2 (PR #270). No new codes.
    let cases: &[(&str, &str, &str)] = &[
        ("rotl_bitint", "fn r() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, @rotl(x, 3))\n}\nfn main() {\n    println(r())\n}\n", "E0901"),
        ("rotr_bitint", "fn r() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, @rotr(x, 3))\n}\nfn main() {\n    println(r())\n}\n", "E0901"),
        ("shl_float_count", "fn r() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, x << 1.5)\n}\nfn main() {\n    println(r())\n}\n", "E0100"),
        ("shl_bool_operand", "fn main() {\n    println(true << 1)\n}\n", "E0100"),
        ("shl_const_64_int", "fn main() {\n    println(1 << 64)\n}\n", "E0105"),
        ("shr_const_negative_int", "fn main() {\n    println(1 >> -1)\n}\n", "E0105"),
        ("u8_const_shl_overflow", "fn r() -> int {\n    let y: u8 = u8(1) << 9\n    return @int_cast(int, y)\n}\nfn main() {\n    println(r())\n}\n", "E0103"),
        ("bit_reverse_float", "fn r() -> int {\n    return @bit_reverse(1.5)\n}\nfn main() {\n    println(r())\n}\n", "E0901"),
        ("bit_reverse_bool", "fn r() -> int {\n    return @bit_reverse(true)\n}\nfn main() {\n    println(r())\n}\n", "E0901"),
        ("clz_float", "fn r() -> int {\n    return @clz(1.5)\n}\nfn main() {\n    println(r())\n}\n", "E0901"),
    ];
    for &(name, src, code) in cases {
        let err = golda::compile_to_sir_with_tier(src, OptTier::O0)
            .err()
            .unwrap_or_else(|| panic!("{name}: expected rejection with {code}"));
        assert!(err.contains(code), "{name}: expected {code}, got {err}");
    }
}
