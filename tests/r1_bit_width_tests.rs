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
    // ETXTBSY: a concurrently forked child may still hold the freshly written
    // file open for writing; retry, as `exec_bin_retry_etxtbsy` does in compiler_tests.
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

// ---------------------------------------------------------------------------
// R1 slice 1c (promotion semantics, decision d863646): a shift of a BitInt
// operand promotes the operand to `int` first, then shifts in int64 with a
// count in 0..63 (wrapping shl, arithmetic shr). The result is NOT narrowed to
// the operand width on the shift node. Typed let/cast narrowing (#270 pins) and
// E0103 are unchanged. Counts {0,1,n-1,n,n+1,63}; runtime (@black_box) and
// constant forms; native O0-O3 and reference_eval.
// Spec: shl(v, k) = wrap_i64(v << k); shr(v, k) = v >> k (v in int range).
// Expected values computed from this spec, not from the compiler.
// ---------------------------------------------------------------------------

const SHIFT_MATRIX: &[(&str, i64, &[&str], &[i64])] = &[
    ("u8", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 128, 0, 128, 0, 256, 0, 256, 0, 512, 0, 512, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("u8", 128, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[128, 128, 128, 128, 256, 64, 256, 64, 16384, 1, 16384, 1, 32768, 0, 32768, 0, 65536, 0, 65536, 0, 0, 0, 0, 0]),
    ("u8", 255, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[255, 255, 255, 255, 510, 127, 510, 127, 32640, 1, 32640, 1, 65280, 0, 65280, 0, 130560, 0, 130560, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("u16", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 32768, 0, 32768, 0, 65536, 0, 65536, 0, 131072, 0, 131072, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("u16", 32768, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[32768, 32768, 32768, 32768, 65536, 16384, 65536, 16384, 1073741824, 1, 1073741824, 1, 2147483648, 0, 2147483648, 0, 4294967296, 0, 4294967296, 0, 0, 0, 0, 0]),
    ("u16", 65535, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[65535, 65535, 65535, 65535, 131070, 32767, 131070, 32767, 2147450880, 1, 2147450880, 1, 4294901760, 0, 4294901760, 0, 8589803520, 0, 8589803520, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("u32", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k31", "shr_k31", "shlc_k31", "shrc_k31", "shl_k32", "shr_k32", "shlc_k32", "shrc_k32", "shl_k33", "shr_k33", "shlc_k33", "shrc_k33", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 2147483648, 0, 2147483648, 0, 4294967296, 0, 4294967296, 0, 8589934592, 0, 8589934592, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("u32", 2147483648, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k31", "shr_k31", "shlc_k31", "shrc_k31", "shl_k32", "shr_k32", "shlc_k32", "shrc_k32", "shl_k33", "shr_k33", "shlc_k33", "shrc_k33", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[2147483648, 2147483648, 2147483648, 2147483648, 4294967296, 1073741824, 4294967296, 1073741824, 4611686018427387904, 1, 4611686018427387904, 1, -9223372036854775808, 0, -9223372036854775808, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("i8", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 128, 0, 128, 0, 256, 0, 256, 0, 512, 0, 512, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("i8", -1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-1, -1, -1, -1, -2, -1, -2, -1, -128, -1, -128, -1, -256, -1, -256, -1, -512, -1, -512, -1, -9223372036854775808, -1, -9223372036854775808, -1]),
    ("i8", -128, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k7", "shr_k7", "shlc_k7", "shrc_k7", "shl_k8", "shr_k8", "shlc_k8", "shrc_k8", "shl_k9", "shr_k9", "shlc_k9", "shrc_k9", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-128, -128, -128, -128, -256, -64, -256, -64, -16384, -1, -16384, -1, -32768, -1, -32768, -1, -65536, -1, -65536, -1, 0, -1, 0, -1]),
    ("i16", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 32768, 0, 32768, 0, 65536, 0, 65536, 0, 131072, 0, 131072, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("i16", -1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-1, -1, -1, -1, -2, -1, -2, -1, -32768, -1, -32768, -1, -65536, -1, -65536, -1, -131072, -1, -131072, -1, -9223372036854775808, -1, -9223372036854775808, -1]),
    ("i16", -32768, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k15", "shr_k15", "shlc_k15", "shrc_k15", "shl_k16", "shr_k16", "shlc_k16", "shrc_k16", "shl_k17", "shr_k17", "shlc_k17", "shrc_k17", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-32768, -32768, -32768, -32768, -65536, -16384, -65536, -16384, -1073741824, -1, -1073741824, -1, -2147483648, -1, -2147483648, -1, -4294967296, -1, -4294967296, -1, 0, -1, 0, -1]),
    ("i32", 1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k31", "shr_k31", "shlc_k31", "shrc_k31", "shl_k32", "shr_k32", "shlc_k32", "shrc_k32", "shl_k33", "shr_k33", "shlc_k33", "shrc_k33", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[1, 1, 1, 1, 2, 0, 2, 0, 2147483648, 0, 2147483648, 0, 4294967296, 0, 4294967296, 0, 8589934592, 0, 8589934592, 0, -9223372036854775808, 0, -9223372036854775808, 0]),
    ("i32", -1, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k31", "shr_k31", "shlc_k31", "shrc_k31", "shl_k32", "shr_k32", "shlc_k32", "shrc_k32", "shl_k33", "shr_k33", "shlc_k33", "shrc_k33", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-1, -1, -1, -1, -2, -1, -2, -1, -2147483648, -1, -2147483648, -1, -4294967296, -1, -4294967296, -1, -8589934592, -1, -8589934592, -1, -9223372036854775808, -1, -9223372036854775808, -1]),
    ("i32", -2147483648, &["shl_k0", "shr_k0", "shlc_k0", "shrc_k0", "shl_k1", "shr_k1", "shlc_k1", "shrc_k1", "shl_k31", "shr_k31", "shlc_k31", "shrc_k31", "shl_k32", "shr_k32", "shlc_k32", "shrc_k32", "shl_k33", "shr_k33", "shlc_k33", "shrc_k33", "shl_k63", "shr_k63", "shlc_k63", "shrc_k63"], &[-2147483648, -2147483648, -2147483648, -2147483648, -4294967296, -1073741824, -4294967296, -1073741824, -4611686018427387904, -1, -4611686018427387904, -1, -9223372036854775808, -1, -9223372036854775808, -1, 0, -1, 0, -1, 0, -1, 0, -1]),
];

fn shift_matrix_program(ty: &str, v: i64, names: &[&str]) -> String {
    let mut s = String::new();
    for name in names {
        let (op, k) = name.split_once("_k").expect("shift name");
        let k: i64 = k.parse().expect("count");
        let (sym, constant) = match op {
            "shl" => ("<<", false),
            "shr" => (">>", false),
            "shlc" => ("<<", true),
            _ => (">>", true),
        };
        if constant {
            s.push_str(&format!("fn {name}() -> int {{\n    return @int_cast(int, {ty}({v}) {sym} {k})\n}}\n"));
        } else {
            s.push_str(&format!(
                "fn {name}() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    let k: int = @black_box({k})\n    return @int_cast(int, x {sym} k)\n}}\n"
            ));
        }
    }
    s.push_str("fn main() {\n");
    for name in names {
        s.push_str(&format!("    println({name}())\n"));
    }
    s.push_str("}\n");
    s
}

fn reference_named(src: &str, names: &[&str]) -> Vec<i64> {
    let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("sir");
    names
        .iter()
        .map(|n| {
            let mut fuel = 1_000_000usize;
            match evaluate(&p, n, &[], &mut fuel) {
                Ok(Value::Int(i)) => i,
                other => panic!("reference {n}: unexpected {other:?}"),
            }
        })
        .collect()
}

#[test]
fn shift_results_promote_to_int_native_and_reference() {
    for &(ty, v, names, want) in SHIFT_MATRIX {
        let tag = format!("shiftm_{ty}_{}", v.to_string().replace('-', "m"));
        let src = shift_matrix_program(ty, v, names);
        assert_eq!(reference_named(&src, names), want, "reference_eval {ty} {v}");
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
