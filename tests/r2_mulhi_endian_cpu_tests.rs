#![forbid(unsafe_code)]
//! R1 slice 2 pins (C5): MulHi64 / UMulHi64, endian pack intrinsics, CPU query.
//!
//! Expected values are computed from the specification (i128/u128 arithmetic),
//! not copied from a measured run. Runtime paths use `@black_box`; constant
//! paths use literals (comptime fold). Native is checked at O0..O3 and the
//! comptime value is also checked against `reference_eval`.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

const VALS: [i64; 11] = [
    0,
    1,
    -1,
    i64::MAX,
    i64::MIN,
    2,
    1 << 32,
    -(1 << 32),
    0x7FFF_FFFF,
    -(1 << 31),
    3_037_000_499,
];

fn lit(v: i64) -> String {
    if v == i64::MIN {
        "(-9223372036854775807 - 1)".to_string()
    } else if v < 0 {
        format!("({v})")
    } else {
        format!("{v}")
    }
}

/// Signed multiply-high: high 64 bits of the 128-bit product, arithmetic.
fn mulhi_s(a: i64, b: i64) -> i64 {
    ((a as i128 * b as i128) >> 64) as i64
}

/// Unsigned multiply-high of the two operands' 64-bit patterns, result as i64 bits.
fn mulhi_u(a: i64, b: i64) -> i64 {
    (((a as u64 as u128) * (b as u64 as u128)) >> 64) as u64 as i64
}

fn program(fns: &[(String, String)]) -> String {
    let mut s = String::new();
    for (name, body) in fns {
        s.push_str(&format!("fn {name}() -> int {{\n{body}}}\n"));
    }
    s.push_str("fn main() {\n");
    for (name, _) in fns {
        s.push_str(&format!("    println({name}())\n"));
    }
    s.push_str("}\n");
    s
}

fn native(src: &str, tag: &str, tier: OptTier) -> Vec<String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r2s2_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r2s2_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write source");
    golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|e| panic!("native compile {tag} {tier:?}: {e}"));
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("run {tag}: {e}"),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

fn reference(src: &str, names: &[String]) -> Vec<String> {
    let p = golda::compile_to_sir_with_tier(src, OptTier::O0)
        .unwrap_or_else(|e| panic!("reference compile: {e}"));
    names
        .iter()
        .map(|n| {
            let mut fuel = 1_000_000usize;
            match evaluate(&p, n, &[], &mut fuel) {
                Ok(Value::Int(i)) => i.to_string(),
                Ok(other) => format!("{other:?}"),
                Err(e) => format!("ERR {e:?}"),
            }
        })
        .collect()
}

fn mulhi_fns(runtime: bool, signed: bool) -> (Vec<(String, String)>, Vec<String>) {
    let kind = if signed { "mh" } else { "uh" };
    let fname = if signed { "mul_hi64" } else { "umul_hi64" };
    let mode = if runtime { "r" } else { "c" };
    let mut fns = Vec::new();
    let mut expected = Vec::new();
    for (i, &a) in VALS.iter().enumerate() {
        for (j, &b) in VALS.iter().enumerate() {
            let name = format!("{kind}_{mode}_{i}_{j}");
            let body = if runtime {
                format!(
                    "    let a: int = @black_box({})\n    let b: int = @black_box({})\n    return @{fname}(a, b)\n",
                    lit(a),
                    lit(b)
                )
            } else {
                format!("    return @{fname}({}, {})\n", lit(a), lit(b))
            };
            fns.push((name, body));
            let v = if signed { mulhi_s(a, b) } else { mulhi_u(a, b) };
            expected.push(v.to_string());
        }
    }
    (fns, expected)
}

#[test]
fn spec_helpers_sanity() {
    assert_eq!(mulhi_u(-1, -1), -2, "@umul_hi64(-1,-1) == -2 (docs/comptime-v1.md)");
    assert_eq!(mulhi_s(-1, -1), 0);
    assert_eq!(mulhi_s(i64::MIN, i64::MIN), 1i64 << 62);
}

#[test]
fn mulhi_runtime_native_matches_spec_all_tiers() {
    for signed in [true, false] {
        let (fns, expected) = mulhi_fns(true, signed);
        let src = program(&fns);
        let tag = if signed { "mh_r" } else { "uh_r" };
        for tier in TIERS {
            let lines = native(&src, tag, tier);
            assert_eq!(lines, expected, "{tag} native {tier:?}");
        }
    }
}

#[test]
fn mulhi_const_fold_native_and_reference_match_spec() {
    for signed in [true, false] {
        let (fns, expected) = mulhi_fns(false, signed);
        let src = program(&fns);
        let names: Vec<String> = fns.iter().map(|(n, _)| n.clone()).collect();
        let tag = if signed { "mh_c" } else { "uh_c" };
        assert_eq!(reference(&src, &names), expected, "{tag} reference_eval");
        for tier in TIERS {
            let lines = native(&src, tag, tier);
            assert_eq!(lines, expected, "{tag} native {tier:?}");
        }
    }
}

#[test]
fn mulhi_runtime_reference_eval_matches_spec_pin() {
    // Agent-4 follow-up (was: `..._is_unsupported_pin` -- measured
    // gap: reference_eval did not evaluate runtime mul_hi64).
    // The gap is now implemented per spec #272; this pin flips
    // expectation from Unsupported to the spec values (the old
    // pin's own comment reserved exactly this update). Native
    // O0-O3 == spec is pinned above; here runtime reference_eval
    // must equal the same spec table over all 121 pairs.
    let (fns, expected) = mulhi_fns(true, true);
    let src = program(&fns);
    let p = golda::compile_to_sir_with_tier(&src, OptTier::O0).expect("compile");
    for ((name, _), want) in fns.iter().zip(expected.iter()) {
        let mut fuel = 1_000_000usize;
        let got = evaluate(&p, name, &[], &mut fuel)
            .unwrap_or_else(|e| panic!("runtime mulhi {name}: {e:?}"));
        assert_eq!(got, Value::Int(want.parse::<i64>().unwrap()), "{name}");
    }
}

#[test]
fn mulhi_narrow_operands_pin() {
    // u8 255 * u8 255 = 65025: high 64 bits are 0.
    let src = "fn f() -> int {\n    let a: u8 = u8(@black_box(255))\n    return @mul_hi64(a, a)\n}\nfn main() { println(f()) }\n";
    for tier in TIERS {
        assert_eq!(native(src, "mh_narrow", tier), vec!["0".to_string()], "{tier:?}");
    }
}

fn endian_cases() -> Vec<(&'static str, String, &'static str)> {
    vec![
        (
            "pack16_c",
            "    return @pack_u16_le(200, 100)\n".to_string(),
            "25800",
        ),
        (
            "pack16_ff",
            "    return @pack_u16_le(255, 255)\n".to_string(),
            "65535",
        ),
        (
            // Out-of-range byte operand truncates to its low byte (measured; no diagnostic).
            "pack16_oor",
            "    return @pack_u16_le(256, 0)\n".to_string(),
            "0",
        ),
        (
            "pack16_r",
            "    let a: int = @black_box(200)\n    let b: int = @black_box(100)\n    return @pack_u16_le(a, b)\n".to_string(),
            "25800",
        ),
        (
            "pack32_c",
            "    return @pack_u32_le(255, 255, 255, 127)\n".to_string(),
            "2147483647",
        ),
        (
            "pack32_hi",
            "    return @pack_u32_le(0, 0, 0, 128)\n".to_string(),
            "2147483648",
        ),
        (
            "pack64_c",
            "    return @pack_u64_le(4294967295, 2147483648)\n".to_string(),
            "-9223372032559808513",
        ),
        (
            "pack64_m1",
            "    return @pack_u64_le(4294967295, 4294967295)\n".to_string(),
            "-1",
        ),
        (
            "pack64_r",
            "    let lo: int = @black_box(1)\n    let hi: int = @black_box(1)\n    return @pack_u64_le(lo, hi)\n".to_string(),
            "4294967297",
        ),
    ]
}

#[test]
fn endian_pack_native_and_reference_pins() {
    for (name, body, expected) in endian_cases() {
        let src = program(&[(name.to_string(), body)]);
        let names = vec![name.to_string()];
        assert_eq!(reference(&src, &names), vec![expected.to_string()], "{name} reference");
        for tier in TIERS {
            assert_eq!(
                native(&src, name, tier),
                vec![expected.to_string()],
                "{name} native {tier:?}"
            );
        }
    }
}

#[test]
fn target_endian_and_cpu_query_pins() {
    // Baseline CPU profile (CpuFeatures::baseline): AVX2 and the unknown/empty
    // names are false; `sse2` is not a recognised feature name and is false.
    let cases: [(&str, &str); 5] = [
        ("endian", "    if @target_endian() == \"little\" { return 1 }\n    return 0\n"),
        ("cpu_avx2", "    if @cpu_has(\"avx2\") { return 1 }\n    return 0\n"),
        ("cpu_unknown", "    if @cpu_has(\"not_a_real_feature\") { return 1 }\n    return 0\n"),
        ("cpu_empty", "    if @cpu_has(\"\") { return 1 }\n    return 0\n"),
        ("cpu_sse2", "    if @cpu_has(\"sse2\") { return 1 }\n    return 0\n"),
    ];
    let expected = ["1", "0", "0", "0", "0"];
    for ((name, body), exp) in cases.iter().zip(expected) {
        let src = program(&[(name.to_string(), body.to_string())]);
        let names = vec![name.to_string()];
        assert_eq!(reference(&src, &names), vec![exp.to_string()], "{name} reference");
        for tier in TIERS {
            assert_eq!(native(&src, name, tier), vec![exp.to_string()], "{name} native {tier:?}");
        }
    }
}

#[test]
fn cpu_has_runtime_string_native_pin() {
    // Runtime feature string compiles natively (reference_eval: Unsupported, not pinned).
    let src = "fn f() -> int {\n    let s: str = \"avx2\"\n    if @cpu_has(s) { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n";
    for tier in TIERS {
        assert_eq!(native(src, "cpu_rt", tier), vec!["0".to_string()], "{tier:?}");
    }
}

#[test]
fn r2_slice2_existing_diagnostics_pins() {
    let cases: [(&str, &str, &str); 8] = [
        ("E0404", "mul_hi_float", "fn main() { println(@mul_hi64(1.5, 2)) }\n"),
        ("E0404", "mul_hi_arity", "fn main() { println(@mul_hi64(1)) }\n"),
        ("E0404", "umul_hi_bool", "fn main() { println(@umul_hi64(true, 1)) }\n"),
        ("E0404", "pack16_arity", "fn main() { println(@pack_u16_le(1)) }\n"),
        ("E0100", "pack16_float", "fn main() { println(@pack_u16_le(1.5, 2)) }\n"),
        ("E0402", "cpu_has_int", "fn main() { println(@cpu_has(1)) }\n"),
        ("E0009", "cpu_has_arity", "fn main() { println(@cpu_has(\"avx2\", 1)) }\n"),
        ("E0009", "endian_arg", "fn main() { println(@target_endian(1)) }\n"),
    ];
    for (code, name, src) in cases {
        let err = golda::compile_to_sir_with_tier(src, OptTier::O0)
            .err()
            .unwrap_or_else(|| panic!("{name}: expected diagnostic {code}"));
        assert!(err.contains(code), "{name}: expected {code}, got {err}");
    }
}
