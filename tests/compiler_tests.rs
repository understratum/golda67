#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;

use golda::ast::{BinOp, TargetOs};
use golda::cpu::CpuFeatures;
use golda::ll1::verify_ll1_grammar;
use golda::span::SourceFile;
use golda::supercompile::{
    compute_kmp_prefix_table, homeomorphic_embeds, msg_terms, subst_sym_term, SymTerm,
};
use golda::superopt::magic_signed_i64;
use golda::{
    compile_file_to_path, compile_file_to_path_with_cpu, compile_source, compile_source_with_cpu,
};

fn expect_compile_err(src: &str, expected_code: &str) -> String {
    match compile_source(src, TargetOs::LinuxX86_64) {
        Ok(_) => panic!("expected compile error `{expected_code}`, but compilation succeeded!"),
        Err(diag) => {
            assert_eq!(
                diag.code, expected_code,
                "expected code `{expected_code}`, got `{}`: {}",
                diag.code, diag.title
            );
            let sf = SourceFile::new("test.gld".to_string(), src.to_string());
            let rendered = diag.render(&sf, false);
            assert!(
                rendered.contains("fix:"),
                "diagnostic `{expected_code}` should include actionable `fix:` guidance:\n{rendered}"
            );
            rendered
        }
    }
}

fn exec_bin_retry_etxtbsy(bin_path: &str) -> std::process::Output {
    for attempt in 0..20 {
        match Command::new(bin_path).output() {
            Ok(out) => return out,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(e) => panic!("execute compiled Linux ELF64 binary `{bin_path}`: {e:?}"),
        }
    }
    unreachable!()
}

fn compile_and_run_linux(src: &str, tag: &str) -> (i32, String) {
    let src_path = format!("/tmp/golda_test_{tag}_{}.gld", std::process::id());
    let bin_path = format!("/tmp/golda_test_{tag}_{}.bin", std::process::id());
    std::fs::write(&src_path, src).expect("write temp source");
    compile_file_to_path(
        Path::new(&src_path),
        Path::new(&bin_path),
        TargetOs::LinuxX86_64,
    )
    .unwrap_or_else(|err_str| panic!("unexpected compile error in `{tag}`:\n{err_str}"));
    let output = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (code, stdout)
}

fn compile_and_run_linux_with_cpu(src: &str, tag: &str, cpu: CpuFeatures) -> (i32, String) {
    let src_path = format!("/tmp/golda_test_{tag}_{}.gld", std::process::id());
    let bin_path = format!("/tmp/golda_test_{tag}_{}.bin", std::process::id());
    std::fs::write(&src_path, src).expect("write temp source");
    compile_file_to_path_with_cpu(
        Path::new(&src_path),
        Path::new(&bin_path),
        TargetOs::LinuxX86_64,
        cpu,
    )
    .unwrap_or_else(|err_str| panic!("unexpected compile error in `{tag}`:\n{err_str}"));
    let output = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (code, stdout)
}

#[test]
fn test_zero_unsafe_strictly_rejected() {
    let rendered = expect_compile_err(
        r#"
        fn main() -> int {
            unsafe {
                return 0
            }
        }
        "#,
        "E0001",
    );
    assert!(rendered.contains("`unsafe` is forbidden in Golda"));
}

#[test]
fn test_division_by_zero_rejected_and_narrowing_accepted() {
    // 1. Literal division by zero rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let x = 100 / 0
            return x
        }
        "#,
        "E0101",
    );

    // 2. Unproven variable divisor rejected
    expect_compile_err(
        r#"
        fn bad_div(a: int, b: int) -> int {
            return a / b
        }
        fn main() -> int { return bad_div(10, 2) }
        "#,
        "E0101",
    );

    // 3. Path-sensitive `if b > 0` and refinement parameter `int[1..1000]` proven safe!
    let (code, out) = compile_and_run_linux(
        r#"
        pure fn safe_path(a: int, b: int) -> int {
            if b > 0 {
                return a / b
            }
            return 0
        }
        pure fn refined_div(a: int, d: int[1..1000]) -> int {
            return a / d
        }
        fn main() -> int {
            println(safe_path(99, 9))
            println(safe_path(99, 0))
            println(refined_div(250, 25))
            return 0
        }
        "#,
        "div_safe",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "11\n0\n10\n");
}

#[test]
fn test_static_bounds_proofs_and_rejection() {
    // Out-of-bounds constant index rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let arr = [10, 20, 30, 40]
            return arr[4]
        }
        "#,
        "E0102",
    );

    // Unbounded dynamic index rejected
    expect_compile_err(
        r#"
        fn get_elem(idx: int) -> int {
            let arr = [10, 20, 30, 40]
            return arr[idx]
        }
        fn main() -> int { return get_elem(1) }
        "#,
        "E0102",
    );

    // Bitmask `idx & 3` and loop `for i in 0..len(arr)` proven in-bounds!
    let (code, out) = compile_and_run_linux(
        r#"
        fn lookup(idx: int) -> int {
            let arr = [11, 22, 33, 44]
            return arr[idx & 3]
        }
        fn main() -> int {
            let arr = [1, 2, 3, 4, 5]
            let mut s = 0
            for i in 0..len(arr) {
                s += arr[i]
            }
            println(lookup(999))
            println(s)
            return 0
        }
        "#,
        "bounds_ok",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "44\n15\n");
}

#[test]
fn test_refinement_types_and_compile_time_overflow() {
    // Passing out-of-range value to refined parameter rejected
    expect_compile_err(
        r#"
        fn set_volume(v: int[0..100]) -> int { return v }
        fn main() -> int { return set_volume(120) }
        "#,
        "E0103",
    );

    // Compile-time signed i64 overflow rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let big = 9223372036854775807 + 1
            return big
        }
        "#,
        "E0105",
    );
}

#[test]
fn test_linear_owned_buf_leak_double_free_and_branch_safety() {
    // 1. Leak on scope exit rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let buf = alloc_buf(8)
            return 0
        }
        "#,
        "E0202",
    );

    // 2. Double free rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let buf = alloc_buf(8)
            free_buf(buf)
            free_buf(buf)
            return 0
        }
        "#,
        "E0201",
    );

    // 3. Asymmetric free in `if` without `else` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let cond = black_box(1) == 1
            let buf = alloc_buf(8)
            if cond {
                free_buf(buf)
            }
            return 0
        }
        "#,
        "E0203",
    );

    // 4. Proper linear lifecycle works cleanly at runtime
    let (code, out) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let buf = alloc_buf(4)
            buf_write(buf, 0, 7)
            buf_write(buf, 2, 42)
            let v0 = buf_read(buf, 0, -1)
            let v2 = buf_read(buf, 2, -1)
            free_buf(buf)
            println(v0 + v2)
            return 0
        }
        "#,
        "linear_ok",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "49\n");
}

#[test]
fn test_deterministic_parallelism_rejects_races_io_and_non_associative_ops() {
    // 1. Outer mutation inside `par_for` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let mut shared = 0
            par_for i in 0..10 {
                shared = shared + i
            }
            return shared
        }
        "#,
        "E0302",
    );

    // 2. I/O inside `par_for` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            par_for i in 0..4 {
                println(i)
            }
            return 0
        }
        "#,
        "E0303",
    );

    // 3. Non-associative `-` in `par_reduce` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let r = par_reduce(0..10, 0, -, i => i)
            return r
        }
        "#,
        "E0304",
    );

    // 4. Impure op inside `pure fn` rejected
    expect_compile_err(
        r#"
        pure fn bad_pure(x: int) -> int {
            println(x)
            return x
        }
        fn main() -> int { return bad_pure(1) }
        "#,
        "E0301",
    );
}

#[test]
fn test_exhaustive_enum_match_and_typo_suggestion() {
    expect_compile_err(
        r#"
        enum Color { Red, Green, Blue }
        fn code_of(c: Color) -> int {
            match c {
                Color::Red => return 1,
                Color::Green => return 2,
            }
        }
        fn main() -> int { return code_of(Color::Red) }
        "#,
        "E0108",
    );

    let typo_diag = expect_compile_err(
        r#"
        fn main() -> int {
            let counter = 42
            return countr
        }
        "#,
        "E0012",
    );
    assert!(typo_diag.contains("counter"));
}

#[test]
fn test_comptime_reflection_bake_table_and_hygienic_macros() {
    let (code, out) = compile_and_run_linux(
        r#"
        struct Pair {
            left: int,
            right: int,
        }

        comptime fn sq(x: int) -> int {
            return x * x
        }

        const SQUARES = @bake_table(8, sq)

        macro bump_twice(v) {
            let tmp = 5
            v = v + tmp
            v = v + tmp
        }

        comptime {
            @comptime_assert(@size_of(Pair) == 16, "Pair must be 16 bytes")
            @comptime_assert(@field_count(Pair) == 2, "Pair must have 2 fields")
            @comptime_assert(@has_field(Pair, "left"), "Pair has left")
            @comptime_assert(!@has_field(Pair, "missing"), "Pair lacks missing")
        }

        fn main() -> int {
            let mut tmp = 100
            bump_twice!(tmp)
            println(tmp)
            println(SQUARES[7])
            let mut unrolled = 0
            comptime for k in 1..=4 {
                unrolled += k * 10
            }
            println(unrolled)
            return 0
        }
        "#,
        "metaprog",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "110\n49\n100\n");
}

#[test]
fn test_superoptimizer_passes_and_magic_division_exactness() {
    let src = r#"
        pure fn gauss(n: int[0..1000000]) -> int {
            let mut acc = 0
            for i in 0..n {
                acc = acc + (2 * i + 1)
            }
            return acc
        }

        pure fn bits(v: int) -> int {
            let mut x = v
            let mut c = 0
            while x != 0 {
                x = x & (x - 1)
                c = c + 1
            }
            return c
        }

        pure fn choose(x: int[0..10000]) -> int {
            let q = x / 7
            if q > 50 {
                return q * 3 + 1
            } else {
                return q * 5 + 2
            }
        }

        fn main() -> int {
            println(gauss(black_box(100)))
            println(bits(black_box(0xFF0F)))
            println(choose(black_box(700)))
            return 0
        }
    "#;

    let artifact = compile_source(src, TargetOs::LinuxX86_64).expect("superopt source compiles");
    assert!(artifact.program.report.loops_collapsed_o1 >= 1);
    assert!(artifact.program.report.hardware_idioms_synthesized >= 1);
    assert!(artifact.program.report.magic_divisions_synthesized >= 1);
    assert!(artifact.program.report.lea_fusions >= 1);
    assert!(artifact.program.report.branchless_selects >= 1);

    let (code, out) = compile_and_run_linux(src, "superopt_exec");
    assert_eq!(code, 0);
    // sum_{i=0}^{99} (2i + 1) = 100^2 = 10000; popcnt(0xFF0F) = 12; 700/7 = 100 > 50 -> 301
    assert_eq!(out, "10000\n12\n301\n");

    // Exhaustively verify Granlund-Montgomery signed magic multipliers across edge dividends & divisors!
    let divisors = [2i64, 3, 5, 6, 7, 9, 10, 11, 13, 16, 25, 97, 1000, 1_000_000_007];
    let dividends = [
        0i64,
        1,
        -1,
        2,
        -2,
        6,
        -6,
        7,
        -7,
        9,
        -9,
        10,
        -10,
        123_456_789,
        -123_456_789,
        i64::from(i32::MAX),
        i64::from(i32::MIN),
        i64::MAX,
        i64::MIN + 1,
    ];
    for d in divisors {
        let (m, shift, need_add) = magic_signed_i64(d);
        for x in dividends {
            let mut hi = ((i128::from(x) * i128::from(m)) >> 64) as i64;
            if need_add {
                hi = hi.wrapping_add(x);
            }
            if shift > 0 {
                hi >>= shift;
            }
            let sign = ((hi as u64) >> 63) as i64;
            let got = hi.wrapping_add(sign);
            let want = x / d;
            assert_eq!(
                got, want,
                "magic_signed_i64 mismatch for {x} / {d}: got {got}, want {want} (m={m}, shift={shift}, add={need_add})"
            );
        }
    }
}

#[test]
fn test_deterministic_elf64_and_windows_pe64_cross_compilation() {
    let src = r#"
        fn main() -> int {
            if @target_os() == "windows" {
                println("Hello Windows PE32+!")
            } else {
                println("Hello Linux ELF64!")
            }
            return 0
        }
    "#;

    // 1. Linux ELF64 deterministic build check
    let elf_a = compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let elf_b = compile_source(src, TargetOs::LinuxX86_64).unwrap();
    assert_eq!(elf_a.bytes, elf_b.bytes, "ELF64 builds must be 100% bit-identical");
    assert_eq!(&elf_a.bytes[0..4], b"\x7FELF");
    // e_machine == EM_X86_64 (0x3E)
    assert_eq!(u16::from_le_bytes([elf_a.bytes[18], elf_a.bytes[19]]), 0x003E);

    // 2. Windows PE32+ deterministic build & header check
    let pe_a = compile_source(src, TargetOs::WindowsX86_64).unwrap();
    let pe_b = compile_source(src, TargetOs::WindowsX86_64).unwrap();
    assert_eq!(pe_a.bytes, pe_b.bytes, "Windows PE32+ builds must be 100% bit-identical");
    assert_eq!(&pe_a.bytes[0..2], b"MZ");
    let pe_off = u32::from_le_bytes([
        pe_a.bytes[0x3C],
        pe_a.bytes[0x3D],
        pe_a.bytes[0x3E],
        pe_a.bytes[0x3F],
    ]) as usize;
    assert_eq!(&pe_a.bytes[pe_off..pe_off + 4], b"PE\0\0");
    // Machine == IMAGE_FILE_MACHINE_AMD64 (0x8664)
    assert_eq!(
        u16::from_le_bytes([pe_a.bytes[pe_off + 4], pe_a.bytes[pe_off + 5]]),
        0x8664
    );
    // OptionalHeader Magic == PE32+ (0x020B)
    assert_eq!(
        u16::from_le_bytes([pe_a.bytes[pe_off + 24], pe_a.bytes[pe_off + 25]]),
        0x020B
    );
    // Verify KERNEL32.dll import string embedded in `.rdata`
    assert!(
        pe_a.bytes
            .windows(b"KERNEL32.dll".len())
            .any(|w| w == b"KERNEL32.dll"),
        "PE32+ binary must import KERNEL32.dll"
    );
}

#[test]
fn test_all_seven_showcase_examples_compile_and_run_cleanly() {
    let examples = [
        "examples/01_hello.gld",
        "examples/02_safety_proofs.gld",
        "examples/03_comptime_metaprog.gld",
        "examples/04_deterministic_parallel.gld",
        "examples/05_superopt_showcase.gld",
        "examples/06_rich_stdlib.gld",
        "examples/07_cross_platform_app.gld",
        "examples/08_supercompilation_and_native.gld",
    ];
    for (idx, ex) in examples.iter().enumerate() {
        let src = std::fs::read_to_string(ex).unwrap_or_else(|e| panic!("read {ex}: {e}"));
        let (code, stdout) = compile_and_run_linux(&src, &format!("ex_base_{idx}"));
        assert_eq!(code, 0, "baseline example `{ex}` exited with non-zero status {code}");
        assert!(!stdout.is_empty(), "example `{ex}` produced empty output");

        let (ncode, nstdout) =
            compile_and_run_linux_with_cpu(&src, &format!("ex_nat_{idx}"), CpuFeatures::native());
        assert_eq!(ncode, 0, "-native example `{ex}` exited with non-zero status {ncode}");
        assert!(!nstdout.is_empty(), "-native example `{ex}` produced empty output");

        // Verify every example also cross-compiles cleanly to Windows x86_64 PE32+!
        let win_artifact = compile_source_with_cpu(
            &src,
            TargetOs::WindowsX86_64,
            CpuFeatures::native(),
        )
        .unwrap_or_else(|d| panic!("Windows cross-build failed on `{ex}`: {}", d.title));
        assert_eq!(&win_artifact.bytes[0..2], b"MZ");
    }
}

#[test]
fn test_formal_ll1_grammar_zero_conflicts_and_struct_literal_syntax() {
    // 1. Formal mathematical verification of Golda's complete predictive parse table M[A, t]:
    let rep = verify_ll1_grammar();
    assert!(rep.non_terminals >= 70);
    assert!(rep.productions >= 190);
    assert!(
        rep.conflicts.is_empty(),
        "Golda grammar must be strictly LL(1) with 0 FIRST/FIRST or FIRST/FOLLOW conflicts, found: {:?}",
        rep.conflicts
    );

    // 2. Both LL(1) struct literal forms (`new Struct { ... }` and `Struct::{ ... }`) parse with
    //    1-token lookahead EVEN directly inside `if` / `while` condition headers without parens!
    let src_ok = r#"
        struct Vec2 {
            x: int,
            y: int,
        }

        fn main() -> int {
            if new Vec2 { x: 42, y: 7 }.x == 42 and Vec2::{ x: 3, y: 9 }.y == 9 {
                let p = new Vec2 { x: 10, y: 20 }
                let q = Vec2::{ x: 5, y: 6 }
                println(p.x + q.x + p.y + q.y)
                return 0
            }
            return 1
        }
    "#;
    let (code, out) = compile_and_run_linux(src_ok, "ll1_struct_ok");
    assert_eq!(code, 0);
    assert_eq!(out, "41\n");

    // 3. Bare `Vec2 { ... }` is rejected with E0015 (preserving strict LL(1) `if expr { ... }`)
    expect_compile_err(
        r#"
        struct Vec2 { x: int, y: int }
        fn main() -> int {
            let p = Vec2 { x: 1, y: 2 }
            return p.x
        }
        "#,
        "E0015",
    );

    // 4. Two statements jammed on the same line without `;` are rejected with E0016
    expect_compile_err(
        r#"
        fn main() -> int {
            let a = 1 let b = 2
            return a + b
        }
        "#,
        "E0016",
    );
}

#[test]
fn test_native_cpu_isa_specialization_vs_portable_baseline_parity() {
    let src = r#"
        pure fn bit_suite(mask: int, val: int, sh: int[0..31]) -> int {
            let a = popcnt(val) + ctz(val) + clz(val)
            let b = (~mask) & (val & (val - 1))
            let c = val & (-val)
            let d = (b << sh) + (c >> 1)
            let e = if is_power_of_two(c) { 100 } else { 0 }
            let f = std.bits.parity(val)
            return a + d + e + f
        }

        fn main() -> int {
            let mut arr = [0; 64]
            for i in 0..64 {
                arr[i] = (i + 1) * 3
            }
            let v1 = black_box(0x1234_5678_9ABC_DEF0)
            let v2 = black_box(0)
            let m  = black_box(0x00FF_00FF_00FF_00FF)
            arr[0] = arr[0] + v2
            let sh: int[0..31] = 3
            let s1 = bit_suite(m, v1, sh)
            let z_ctz = ctz(v2)
            let z_clz = clz(v2)
            let arr_total = sum(arr)
            let mut dyn_str = ""
            if v1 != 0 {
                dyn_str = "Golda-Native-SSE42-CRC32C"
            }
            let crc = crc32c(dyn_str)
            println(s1)
            println(z_ctz + z_clz)
            println(arr_total)
            println(crc)
            return 0
        }
    "#;

    let base_art =
        compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::baseline()).unwrap();
    let v3_art = compile_source_with_cpu(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::from_name("x86-64-v3").unwrap(),
    )
    .unwrap();
    let nat_art =
        compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native()).unwrap();

    // Baseline binary must NOT contain post-baseline hardware opcodes (`popcnt` F3 48 0F B8,
    // SSE4.2 `crc32` F2 0F 38 F0, or AVX-512 EVEX `vmovdqu64` 62 F1 FE 48 6F):
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF3, 0x48, 0x0F, 0xB8, 0xC0]),
        "portable baseline must use SWAR popcnt, not hardware POPCNT"
    );
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF2, 0x0F, 0x38, 0xF0, 0x06]),
        "portable baseline must use software CRC32C, not SSE4.2 crc32"
    );
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0x62, 0xF1, 0xFE, 0x48, 0x6F]),
        "portable baseline must not emit AVX-512 EVEX instructions"
    );

    // `x86-64-v3` (and `-native` on modern CPUs) MUST emit BMI1 `andn`/`blsr`/`blsi`, BMI2 `shlx`, POPCNT, SSE4.2 `crc32`:
    assert!(
        v3_art.bytes.windows(5).any(|w| {
            w[0] == 0xF3
                && (w[1] == 0x48 || w[1] == 0x49)
                && w[2] == 0x0F
                && w[3] == 0xB8
                && (w[4] & 0xC0) == 0xC0
        }),
        "v3/native must emit hardware POPCNT"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xC4, 0xE2, 0xF0, 0xF2, 0xC0]),
        "v3/native must emit BMI1 ANDN"
    );
    assert!(
        v3_art.bytes.windows(5).any(|w| {
            w[0] == 0xC4
                && (w[1] == 0xE2 || w[1] == 0xC2)
                && (w[2] & 0x87) == 0x80
                && w[3] == 0xF3
                && (w[4] & 0xF8) == 0xC8
        }),
        "v3/native must emit BMI1 BLSR"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xC4, 0xE2, 0xF1, 0xF7, 0xC0]),
        "v3/native must emit BMI2 SHLX"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF2, 0x0F, 0x38, 0xF0, 0x06]),
        "v3/native must emit SSE4.2 CRC32"
    );
    if nat_art.cpu.avx512f {
        assert!(
            nat_art
                .bytes
                .windows(5)
                .any(|w| w == [0x62, 0xF1, 0xFE, 0x48, 0x6F]),
            "-native on AVX-512 host must emit 512-bit EVEX vmovdqu64/vpaddq"
        );
    }

    // All three CPU profiles must execute with 100% bit-identical runtime output!
    let (c_base, out_base) =
        compile_and_run_linux_with_cpu(src, "isa_base", CpuFeatures::baseline());
    let (c_v3, out_v3) = compile_and_run_linux_with_cpu(
        src,
        "isa_v3",
        CpuFeatures::from_name("x86-64-v3").unwrap(),
    );
    let (c_nat, out_nat) =
        compile_and_run_linux_with_cpu(src, "isa_nat", CpuFeatures::native());
    assert_eq!(c_base, 0);
    assert_eq!(c_v3, 0);
    assert_eq!(c_nat, 0);
    assert_eq!(out_base, out_v3, "baseline vs AVX2/BMI2 runtime output mismatch");
    assert_eq!(out_base, out_nat, "baseline vs -native AVX-512 runtime output mismatch");
    assert!(out_nat.contains("\n128\n6240\n"), "unexpected output:\n{out_nat}");
}

#[test]
fn test_turchin_homeomorphic_whistle_and_plotkin_msg() {
    // 1. Diving: `Var(0) ◁ Add(Var(0), Const(-1))`
    let s = SymTerm::Var(0);
    let t = SymTerm::Binary(
        BinOp::Add,
        Box::new(SymTerm::Var(0)),
        Box::new(SymTerm::Const(-1)),
    );
    assert!(homeomorphic_embeds(&s, &t), "Turchin whistle must fire on growing accumulator `x` -> `x - 1`");
    assert!(!homeomorphic_embeds(&t, &s), "larger term must not embed into strict subterm");

    // 2. Coupling on decreasing positive countdown constants (`5` -> `4`) must NOT whistle,
    //    whereas growing magnitude (`4` -> `5`) DOES whistle (ensuring static countdowns unfold
    //    while diverging counters `0 -> 1 -> 2` terminate!):
    assert!(!homeomorphic_embeds(&SymTerm::Const(5), &SymTerm::Const(4)));
    assert!(homeomorphic_embeds(&SymTerm::Const(4), &SymTerm::Const(5)));

    // 3. Plotkin MSG (`msg_terms`) preserves common outer structure and extracts exact substitutions:
    let t1 = SymTerm::Call(
        "vm".to_string(),
        vec![
            SymTerm::Const(10),
            SymTerm::Binary(BinOp::Mul, Box::new(SymTerm::Var(1)), Box::new(SymTerm::Const(3))),
        ],
    );
    let t2 = SymTerm::Call(
        "vm".to_string(),
        vec![
            SymTerm::Const(20),
            SymTerm::Binary(BinOp::Mul, Box::new(SymTerm::Var(1)), Box::new(SymTerm::Const(7))),
        ],
    );
    let g = msg_terms(&t1, &t2);
    assert_eq!(subst_sym_term(&g.pattern, &g.subst_left), t1);
    assert_eq!(subst_sym_term(&g.pattern, &g.subst_right), t2);
    assert_eq!(g.subst_left.len(), 2);

    // 4. KMP prefix table verification on overlapping patterns
    assert_eq!(compute_kmp_prefix_table(b"ABACAB"), vec![0, 0, 1, 0, 1, 2]);
    assert_eq!(compute_kmp_prefix_table(b"AABAAAB"), vec![0, 1, 0, 1, 2, 2, 3]);
}

#[test]
fn test_turchin_supercompiler_futamura_deforestation_and_kmp() {
    let src = r#"
        // 1. First Futamura Projection: bytecode interpreter specialized on static program
        pure fn run_bytecode(x: int) -> int {
            let code = [2, 5, 1, 4, 3, 7]
            let mut reg = x
            for pc in 0..3 {
                let op = code[pc * 2]
                let imm = code[pc * 2 + 1]
                if op == 1 {
                    reg = reg + imm
                } else if op == 2 {
                    reg = reg * imm
                } else if op == 3 {
                    reg = reg - imm
                }
            }
            return reg
        }

        // 2. Wadler–Turchin Deforestation: 3-pass array pipeline -> 0 intermediate arrays
        pure fn three_pass_pipeline(offset: int) -> int {
            let mut a = [0; 16]
            for i in 0..16 {
                a[i] = i + offset
            }
            let mut b = [0; 16]
            for i in 0..16 {
                b[i] = a[i] * 4
            }
            let mut c = [0; 16]
            for i in 0..16 {
                c[i] = b[i] + 2
            }
            return sum(c)
        }

        // 3. Turchin KMP-Test: naive O(N*M) nested loop specialized to O(N) KMP DFA
        pure fn naive_find_aabaaab(hay: str) -> int {
            let lim = str_len(hay) - 6
            for i in 0..lim {
                let mut ok = true
                for j in 0..7 {
                    if str_byte_at(hay, i + j) != str_byte_at("AABAAAB", j) {
                        ok = false
                        break
                    }
                }
                if ok {
                    return i
                }
            }
            return -1
        }

        // 4. Recursive pure specialization + Homeomorphic Whistle + Positive/Negative pruning
        pure fn rec_poly(x: int, deg: int) -> int {
            if deg <= 0 {
                return 1
            }
            return x * rec_poly(x, deg - 1) + 1
        }

        pure fn prune_contradictions(v: int) -> int {
            if v == 42 {
                if v != 42 {
                    return 999999
                }
                return 100
            } else {
                if v == 42 {
                    return 888888
                }
                return 200
            }
        }

        fn main() -> int {
            let x = black_box(6)
            // (6 * 5 + 4) - 7 = 27
            println(run_bytecode(x))
            // sum_{i=0..15} (4*(i + 3) + 2) = 16*14 + 4*120 = 224 + 480 = 704
            println(three_pass_pipeline(black_box(3)))
            // Tricky overlapping prefix `"AAABAAAB"` -> match at index 1!
            let mut s1 = ""
            let mut s2 = ""
            let mut s3 = ""
            if x > 0 {
                s1 = "AAABAAAB"
                s2 = "AABAAAX"
                s3 = "SHORT"
            }
            println(naive_find_aabaaab(s1))
            println(naive_find_aabaaab(s2))
            println(naive_find_aabaaab(s3))
            // Static deg=3 unfolded: 2*(2*(2*1 + 1) + 1) + 1 = 15; dynamic deg whistle-stopped!
            println(rec_poly(2, 3))
            println(rec_poly(2, black_box(4)))
            println(prune_contradictions(black_box(42)) + prune_contradictions(black_box(7)))
            return 0
        }
    "#;

    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native())
        .expect("supercompilation test compiles");
    let r = &art.program.report;
    assert!(r.supercomp_driving_steps >= 20);
    assert!(r.supercomp_futamura_projections >= 1, "expected Futamura 1st projection");
    assert!(r.supercomp_deforestations >= 3, "expected all 3 intermediate arrays deforested, got {}", r.supercomp_deforestations);
    assert!(r.supercomp_kmp_automata >= 1, "expected KMP automaton synthesis");
    assert!(r.supercomp_branches_pruned >= 2, "expected contradictory branches pruned");
    assert!(r.supercomp_whistle_generalizations >= 1, "expected Homeomorphic Whistle to stop dynamic recursion");

    let (code, out) = compile_and_run_linux_with_cpu(src, "supercomp_e2e", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "27\n704\n1\n-1\n-1\n15\n31\n300\n");
}

#[test]
fn test_v03_float_ieee754_fma_contraction_ulp_refinement_and_mxcsr() {
    let src = r#"
        fn horner_fma(x: float) -> float {
            let a = 1.5
            let b = 3.0
            let c = 4.0
            return @fast_math((@fast_math((c * x) + b) * x) + a)
        }

        fn main() -> int {
            let h = horner_fma(2.5)
            let ulp = @ulp_bound(@fast_math((2.5 * 4.0) + 1.5))
            let sq = fsqrt(81.0)
            let rsq = rsqrt_fast(16.0)
            let parsed = parse_float("6.25")
            let conv = int_to_float(12) + 0.5
            let back = float_to_int(conv)
            let valid = utf8_is_valid("Golda v0.3 IEEE-754")
            println(h)
            println(ulp)
            println(sq)
            println(rsq)
            println(parsed)
            println(back)
            println(valid)
            return 0
        }
    "#;

    let v3 = CpuFeatures::from_name("x86-64-v3").expect("x86-64-v3 profile");
    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, v3)
        .expect("v0.3 float/FMA test compiles");
    assert!(
        art.program.report.fma_contractions >= 2,
        "expected `@fast_math` Horner scheme to contract >= 2 FMAs, got {}",
        art.program.report.fma_contractions
    );
    // Verify `_start` initializes MXCSR (`ldmxcsr [rsp]` = `0F AE 10`) and `horner_fma` emits VEX `vfmadd213sd` (`C4 E2 ... A9`)!
    assert!(
        art.bytes.windows(3).any(|w| w == [0x0F, 0xAE, 0x10]),
        "expected `ldmxcsr [rsp]` (`0F AE 10`) in `_start` entry preamble"
    );
    assert!(
        art.bytes
            .windows(5)
            .any(|w| w[0] == 0xC4 && w[1] == 0xE2 && w[3] == 0xA9),
        "expected VEX `vfmadd213sd` (`C4 E2 .. A9`) machine instruction on x86-64-v3"
    );

    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_float_fma", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "34.0\n2\n9.0\n0.25\n6.25\n12\ntrue\n");
}

#[test]
fn test_v03_ssa_memssa_dse_sroa_scev_egraph_and_stoke() {
    let src = r#"
        struct Pair3 {
            x: int,
            y: int,
            z: int,
        }

        fn stoke_abs_kernel(v: int) -> int {
            return (v ^ (v >> 63)) - (v >> 63)
        }

        fn ssa_sroa_pipeline(seed: int) -> int {
            // Non-escaping struct -> SROA shatters into scalar registers!
            let p = new Pair3 { x: seed + 2, y: seed + 5, z: seed + 9 }
            // Redundant expressions -> SSA GVN + E-graph!
            let e1 = (seed + 7) * 3
            let e2 = (seed + 7) * 3
            // Dead overwrite + store-to-load forwarding -> MemorySSA + DSE!
            let mut buf = [0; 8]
            buf[2] = 999
            buf[2] = 42
            let forwarded = buf[2]
            // Loop-invariant expression inside `while` -> LICM!
            let mut acc = 0
            let mut i = 0
            let n = black_box(4)
            while i < n {
                let inv = (seed * 5) + 11
                acc = acc + inv
                i = i + 1
            }
            return p.x + p.y + p.z + e1 + e2 + forwarded + acc + stoke_abs_kernel(black_box(0 - 17))
        }

        fn main() -> int {
            let r = ssa_sroa_pipeline(black_box(3))
            println(r)
            return 0
        }
    "#;

    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native())
        .expect("SSA/SROA/STOKE pipeline compiles");
    let rep = &art.program.report;
    assert!(
        rep.sroa_scalarized_aggregates >= 1,
        "expected SROA to scalarize non-escaping `Pair3`"
    );
    assert!(
        rep.ssa_gvn_eliminations + rep.egraph_saturations >= 1,
        "expected SSA GVN / E-graph elimination"
    );
    assert!(
        rep.dse_eliminations >= 1 || rep.memory_ssa_forwards >= 1,
        "expected MemorySSA forwarding or DSE on overwritten `buf[2]`"
    );
    assert!(
        rep.stoke_synthesized_blocks >= 1,
        "expected STOKE superoptimizer to synthesize `(v ^ (v >> 63)) - (v >> 63)` -> `Abs(v)`"
    );

    // Verify result:
    // p: 5 + 8 + 12 = 25
    // e1 + e2: 30 + 30 = 60
    // forwarded: 42
    // acc: 4 * (15 + 11) = 104
    // stoke_abs_kernel(-17): 17
    // total = 25 + 60 + 42 + 104 + 17 = 248
    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_ssa_sroa_stoke", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "248\n");
}

#[test]
fn test_v03_autovectorizer_simd_loop_tco_switch_and_pgo() {
    let src = r#"
        fn tail_acc(n: int, acc: int) -> int {
            if n <= 0 {
                return acc
            }
            return tail_acc(n - 1, acc + 2)
        }

        fn dense_switch(op: int, x: int) -> int {
            let mut r = 0
            match op {
                0 => { r = x + 1 }
                1 => { r = x + 2 }
                2 => { r = x + 4 }
                3 => { r = x + 8 }
                4 => { r = x + 16 }
                5 => { r = x + 32 }
                _ => { r = -1 }
            }
            return r
        }

        fn bittest_switch(ch: int) -> int {
            let mut r = 0
            match ch {
                2 => { r = 100 }
                7 => { r = 100 }
                19 => { r = 100 }
                41 => { r = 100 }
                53 => { r = 100 }
                _ => { r = 7 }
            }
            return r
        }

        fn vec_add_kernel(idx: int[0..31]) -> int {
            let mut a = [3; 32]
            let mut b = [5; 32]
            let mut dst = [0; 32]
            a[idx] = 100
            for i in 0..32 {
                dst[i] = a[i] + b[i]
            }
            return dst[idx] + dst[0]
        }

        fn main() -> int {
            println(tail_acc(black_box(300000), 0))
            println(dense_switch(black_box(4), 10) + dense_switch(black_box(99), 10))
            println(bittest_switch(black_box(41)) + bittest_switch(black_box(12)))
            println(vec_add_kernel(black_box(7) & 31))
            return 0
        }
    "#;

    let mut pgo_weights = std::collections::HashMap::new();
    pgo_weights.insert("tail_acc".to_string(), 999_999u64);
    pgo_weights.insert("vec_add_kernel".to_string(), 500_000u64);
    let v3 = CpuFeatures::from_name("x86-64-v3").expect("x86-64-v3 profile");
    let art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        v3,
        golda::ast::OptTier::O3,
        Some(&pgo_weights),
    )
    .expect("TCO/SIMD/Switch/PGO compiles");
    let rep = &art.program.report;
    assert!(
        rep.tail_calls_optimized >= 1,
        "expected `tail_acc` self-recursion converted to O(1)-stack `TailCallSelf`"
    );
    assert!(
        rep.loops_auto_vectorized >= 1,
        "expected `for i in 0..32 {{ dst[i] = a[i] + b[i] }}` auto-vectorized to `SimdVecLoop`"
    );
    // Check AVX2 `vpaddq ymm0, ymm0, ymm1` (`C5 FD D4 C1`), JumpTable `movsxd rax, [rcx + rax*4]` (`48 63 04 81`), and `bt rcx, rax` (`48 0F A3 C1`)!
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0xC5, 0xFD, 0xD4, 0xC1]),
        "expected AVX2 `vpaddq ymm0, ymm0, ymm1` (`C5 FD D4 C1`)"
    );
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0x48, 0x63, 0x04, 0x81]),
        "expected RIP-relative PIC jump table `movsxd rax, [rcx + rax*4]` (`48 63 04 81`)"
    );
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0x48, 0x0F, 0xA3, 0xC1]),
        "expected 64-bit `bt rcx, rax` (`48 0F A3 C1`) bitmask switch"
    );

    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_vec_tco_switch", CpuFeatures::native());
    assert_eq!(code, 0);
    // tail_acc(300000, 0) = 600000
    // dense_switch(4, 10) + dense_switch(99, 10) = 26 + (-1) = 25
    // bittest_switch(41) + bittest_switch(12) = 100 + 7 = 107
    // vec_add_kernel(7) = (100 + 5) + (3 + 5) = 113
    assert_eq!(out, "600000\n25\n107\n113\n");
}

#[test]
fn test_v03_swisstable_eytzinger_and_opt_tiers_o0_to_o3_parity() {
    let src = r#"
        fn main() -> int {
            // Lanes 1, 3, 6 equal 0x4D (77) -> bitmask (1<<1) | (1<<3) | (1<<6) = 2 + 8 + 64 = 74
            let ctrl_word = 0x004D_0000_4D00_4D00
            let mask = swiss_match_mask(black_box(ctrl_word), black_box(0x4D))
            let eytz = [0, 40, 20, 60, 10, 30, 50, 70]
            let a = eytzinger_search(eytz, black_box(10))
            let b = eytzinger_search(eytz, black_box(40))
            let c = eytzinger_search(eytz, black_box(70))
            let miss = eytzinger_search(eytz, black_box(35))
            println(mask)
            println(a)
            println(b)
            println(c)
            println(miss)
            return 0
        }
    "#;

    // Verify incremental cache hit on identical second compilation AND `-O0..O3` parity!
    for (idx, level) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            level,
            None,
        )
        .expect("tier compile");
        if level == golda::ast::OptTier::O3 {
            // Compile a second time with same options to verify incremental function cache hit!
            let art2 = golda::compile_source_with_options(
                src,
                TargetOs::LinuxX86_64,
                CpuFeatures::native(),
                level,
                None,
            )
            .expect("cached tier compile");
            assert!(
                art2.program.report.incremental_cache_hits >= 1,
                "expected incremental per-function FNV-1a cache hit on repeat compile"
            );
        }
        let bin_path = format!("/tmp/golda_v03_tier_{idx}_{}.bin", std::process::id());
        std::fs::write(&bin_path, &art.bytes).expect("write tier bin");
        let _ = Command::new("chmod").args(["+x", &bin_path]).status();
        let output = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        // mask = (1 << 1) | (1 << 3) | (1 << 6) = 2 + 8 + 64 = 74
        // eytz: 10 -> 4, 40 -> 1, 70 -> 7, 35 -> -1
        assert_eq!(
            stdout, "74\n4\n1\n7\n-1\n",
            "tier {level:?} diverged!"
        );
    }
}

#[test]
fn test_v03_multitarget_aarch64_and_riscv64_elf64_and_trust_suite() {
    let cross_src = r#"
        fn add_mul(a: int, b: int) -> int {
            return (a + b) * 3
        }
        fn main() -> int {
            let v = add_mul(7, 8)
            println(v)
            return 0
        }
    "#;

    // 1. Linux AArch64 (`EM_AARCH64 = 183`)
    let arm_art = compile_source(cross_src, TargetOs::LinuxAarch64)
        .expect("Linux AArch64 cross-compilation succeeds");
    assert_eq!(&arm_art.bytes[0..4], b"\x7fELF");
    let arm_machine = u16::from_le_bytes([arm_art.bytes[18], arm_art.bytes[19]]);
    assert_eq!(arm_machine, 183, "expected ELF64 EM_AARCH64 (183)");
    assert!(
        arm_art
            .bytes
            .windows(4)
            .any(|w| w == [0x01, 0x00, 0x00, 0xD4]),
        "expected AArch64 `svc #0` (`01 00 00 D4`) Linux syscall instruction"
    );

    // 2. Linux RISC-V 64 (`EM_RISCV = 243`)
    let rv_art = compile_source(cross_src, TargetOs::LinuxRiscv64)
        .expect("Linux RISC-V64 cross-compilation succeeds");
    assert_eq!(&rv_art.bytes[0..4], b"\x7fELF");
    let rv_machine = u16::from_le_bytes([rv_art.bytes[18], rv_art.bytes[19]]);
    assert_eq!(rv_machine, 243, "expected ELF64 EM_RISCV (243)");
    assert!(
        rv_art
            .bytes
            .windows(4)
            .any(|w| w == [0x73, 0x00, 0x00, 0x00]),
        "expected RISC-V64 `ecall` (`73 00 00 00`) Linux syscall instruction"
    );

    // 3. Exhaustive Formal Bitvector Proof Engine (`prove`) + Differential Fuzzer (`fuzz`)
    let total_cases = golda::trust::prove_peephole_identities_exhaustive()
        .expect("exhaustive formal bitvector proof suite passes");
    assert!(
        total_cases >= 130_000,
        "expected >= 130,000 formal bitvector theorem cases, got {total_cases}"
    );

    let fuzzed = golda::trust::run_differential_fuzzer(25)
        .expect("differential fuzzer (-O0 vs -O3 + native ELF64) passes");
    assert_eq!(fuzzed, 25);

    // 4. End-to-end showcase `examples/09_nextgen_optimizer.gld`
    let bin_path = format!("/tmp/golda_ex09_{}.bin", std::process::id());
    compile_file_to_path_with_cpu(
        Path::new("examples/09_nextgen_optimizer.gld"),
        Path::new(&bin_path),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
    )
    .expect("compile examples/09_nextgen_optimizer.gld");
    let out = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&bin_path);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("31250125000"));
    assert!(text.contains("JumpTable switch = 167"));
}

#[test]
fn test_v03_mod4_unroll_bmi2_mulx_and_static_avx2_arraysum() {
    let src = r#"
fn kernel_mod4(n: int) -> int {
    let mut acc: int = 0
    let mut state: int = 123456789
    for i in 0..n {
        state = (state + i) ^ (state >> 3)
        let clr = state & (state - 1)
        let q = (clr ^ (i / 10)) + popcnt(i)
        let step = if (i & 3) == 0 {
            i / 7
        } else {
            i & 255
        }
        acc = acc + q + step + (state & 65535)
    }
    return acc
}

fn sum_sizes(x: int) -> int {
    let mut a4: [int; 4] = [10, 20, 30, 40]
    let mut a7: [int; 7] = [1, 2, 3, 4, 5, 6, 7]
    let mut a100: [int; 100] = [0; 100]
    for k in 0..100 {
        a100[k] = k * 19 + 7
    }
    a4[0] = x
    a7[6] = x * 4 + 10
    a100[0] = x
    return sum(a4) + sum(a7) + sum(a100)
}

fn series_unparenthesized(n: int) -> int {
    let mut s: int = 0
    for i in 0..n {
        s = s + i * 3 + 5
    }
    return s
}

fn main() {
    let mut chk: int = 0
    for n in 0..18 {
        chk = chk + kernel_mod4(n)
    }
    println(chk)
    println(kernel_mod4(1003))
    println(sum_sizes(black_box(15)))
    println(series_unparenthesized(1000000000))
}
"#;

    let v3_art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::from_name("x86-64-v3").unwrap(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("O3 x86-64-v3 compile");

    // Verify BMI2 `mulx` (`C4 C2|E2 F3 F6 ...`) and AVX2 `vpaddq ymm` (`C5 FD|F5|ED|E5 D4 ...`) are emitted!
    assert!(
        v3_art
            .bytes
            .windows(4)
            .any(|w| w[0] == 0xC4 && (w[1] == 0xC2 || w[1] == 0xE2) && w[2] == 0xF3 && w[3] == 0xF6),
        "expected BMI2 MULX instruction in x86-64-v3 build"
    );
    assert!(
        v3_art
            .bytes
            .windows(3)
            .any(|w| w[0] == 0xC5 && (w[1] == 0xFD || w[1] == 0xF5 || w[1] == 0xED || w[1] == 0xE5) && w[2] == 0xD4),
        "expected unrolled 4-accumulator AVX2 VPADDQ YMM in x86-64-v3 build"
    );

    let (base_code, base_out) =
        compile_and_run_linux_with_cpu(src, "mod4_mulx_base", CpuFeatures::baseline());
    let (nat_code, nat_out) =
        compile_and_run_linux_with_cpu(src, "mod4_mulx_nat", CpuFeatures::native());

    assert_eq!(base_code, 0);
    assert_eq!(nat_code, 0);
    assert_eq!(
        base_out, nat_out,
        "portable baseline and O3 native must produce bit-identical output across n=0..17, n=1003, sum_sizes, and 1B series"
    );
    assert!(nat_out.contains("1500000003500000000"));
}




