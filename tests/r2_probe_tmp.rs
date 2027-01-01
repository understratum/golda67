#![forbid(unsafe_code)]
//! TEMPORARY R1 slice-2 measurement probe (removed by cleanup before merge).
//! MulHi64/UMulHi64 over a grid of edge values, endian pack intrinsics, CPU query.
//! Prints compact lines: R2M (mulhi family values, reference), R2X (mismatch
//! native vs reference), R2E (endian values), R2C (cpu), R2D (diagnostics).

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

const VALS: &[(&str, &str)] = &[
    ("0", "0"),
    ("1", "1"),
    ("-1", "-1"),
    ("MAX", "9223372036854775807"),
    ("MIN", "(-9223372036854775807 - 1)"),
    ("2", "2"),
    ("2^32", "4294967296"),
    ("-2^32", "(-4294967296)"),
    ("0x7FFFFFFF", "2147483647"),
    ("-2^31", "(-2147483648)"),
    ("3037000499", "3037000499"),
];

fn native(src: &str, tag: &str, tier: OptTier) -> Result<Vec<String>, String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r2_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r2_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).map_err(|e| e.to_string())?;
    golda::compile_file_to_path_with_options(&src_path, &bin_path, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
        .map_err(|e| format!("compile: {}", e.to_string().replace('\u{1b}', "").lines().next().unwrap_or("")))?;
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(format!("run: {e}")),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

fn reference(src: &str, names: &[String]) -> Vec<String> {
    let p = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(p) => p,
        Err(e) => return vec![format!("ERR {}", e.replace('\u{1b}', "").lines().next().unwrap_or(""))],
    };
    names.iter().map(|n| {
        let mut fuel = 1_000_000usize;
        match evaluate(&p, n, &[], &mut fuel) {
            Ok(Value::Int(i)) => i.to_string(),
            Ok(other) => format!("{other:?}"),
            Err(e) => format!("ERR {e:?}"),
        }
    }).collect()
}

fn run_family(label: &str, funcs: Vec<(String, String)>) {
    // funcs: (name, body-expression-with-fn-text); main prints each fn value in order
    let mut src = String::new();
    for (name, text) in &funcs { src.push_str(text); src.push('\n'); }
    src.push_str("fn main() {\n");
    for (name, _) in &funcs { src.push_str(&format!("    println({name}())\n")); }
    src.push_str("}\n");
    let names: Vec<String> = funcs.iter().map(|(n, _)| n.clone()).collect();
    let r = reference(&src, &names);
    println!("R2M {label} ref={}", r.join(","));
    for (tier, tl) in [(OptTier::O0, "O0"), (OptTier::O1, "O1"), (OptTier::O2, "O2"), (OptTier::O3, "O3")] {
        match native(&src, &format!("{label}_{tl}"), tier) {
            Ok(lines) => {
                if lines != r { println!("R2X {label} {tl} native={} ref={}", lines.join(","), r.join(",")); }
                else { println!("R2OK {label} {tl} matches reference ({} values)", lines.len()); }
            }
            Err(e) => println!("R2X {label} {tl} native ERR {e}"),
        }
    }
}

#[test]
fn r2_mulhi_probe() {
    for (kind, fname) in [("mh", "mul_hi64"), ("uh", "umul_hi64")] {
        for mode in ["r", "c"] {
            let mut funcs = Vec::new();
            for (i, (_, a)) in VALS.iter().enumerate() {
                for (j, (_, b)) in VALS.iter().enumerate() {
                    let name = format!("{kind}_{mode}_{i}_{j}");
                    let text = if mode == "r" {
                        format!("fn {name}() -> int {{\n    let a: int = @black_box({a})\n    let b: int = @black_box({b})\n    return @{fname}(a, b)\n}}")
                    } else {
                        format!("fn {name}() -> int {{\n    return @{fname}({a}, {b})\n}}")
                    };
                    funcs.push((name, text));
                }
            }
            run_family(&format!("{kind}_{mode}"), funcs);
        }
    }
}

#[test]
fn r2_endian_and_cpu_probe() {
    let cases: Vec<(&str, String)> = vec![
        ("pack16_r", "fn f() -> int {\n    let a: int = @black_box(200)\n    let b: int = @black_box(100)\n    return @pack_u16_le(a, b)\n}\nfn main() { println(f()) }\n".into()),
        ("pack16_c", "fn f() -> int {\n    return @pack_u16_le(200, 100)\n}\nfn main() { println(f()) }\n".into()),
        ("pack16_ff", "fn f() -> int {\n    return @pack_u16_le(255, 255)\n}\nfn main() { println(f()) }\n".into()),
        ("pack16_oor", "fn f() -> int {\n    return @pack_u16_le(256, 0)\n}\nfn main() { println(f()) }\n".into()),
        ("pack32_c", "fn f() -> int {\n    return @pack_u32_le(255, 255, 255, 127)\n}\nfn main() { println(f()) }\n".into()),
        ("pack32_hi", "fn f() -> int {\n    return @pack_u32_le(0, 0, 0, 128)\n}\nfn main() { println(f()) }\n".into()),
        ("pack64_c", "fn f() -> int {\n    return @pack_u64_le(4294967295, 2147483648)\n}\nfn main() { println(f()) }\n".into()),
        ("pack64_m1", "fn f() -> int {\n    return @pack_u64_le(4294967295, 4294967295)\n}\nfn main() { println(f()) }\n".into()),
        ("pack64_r", "fn f() -> int {\n    let lo: int = @black_box(1)\n    let hi: int = @black_box(1)\n    return @pack_u64_le(lo, hi)\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_unknown", "fn f() -> int {\n    if @cpu_has(\"not_a_real_feature\") { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_empty", "fn f() -> int {\n    if @cpu_has(\"\") { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("endian_little", "fn f() -> int {\n    if @target_endian() == \"little\" { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_lit_avx2", "fn f() -> int {\n    if @cpu_has(\"avx2\") { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_lit_sse2", "fn f() -> int {\n    if @cpu_has(\"sse2\") { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_lit_popcnt", "fn f() -> int {\n    if @cpu_has(\"popcnt\") { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_rt_avx2", "fn f() -> int {\n    let s: str = \"avx2\"\n    if @cpu_has(s) { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("cpu_rt_sse2", "fn f() -> int {\n    let s: str = \"sse2\"\n    if @cpu_has(s) { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n".into()),
        ("mulhi_narrow", "fn f() -> int {\n    let a: u8 = u8(@black_box(255))\n    return @mul_hi64(a, a)\n}\nfn main() { println(f()) }\n".into()),
    ];
    for (name, src) in &cases {
        let r = reference(src, &["f".to_string()]);
        let n = native(src, &format!("ep_{name}"), OptTier::O0);
        println!("R2E {name} ref={} native={}", r.join(","), match n { Ok(l) => l.join(","), Err(e) => format!("ERR {e}") });
    }
}

#[test]
fn r2_diag_probe() {
    let cases: &[(&str, &str)] = &[
        ("mulhi_float", "fn main() { println(@mul_hi64(1.5, 2)) }\n"),
        ("mulhi_arity", "fn main() { println(@mul_hi64(1)) }\n"),
        ("umulhi_bool", "fn main() { println(@umul_hi64(true, 1)) }\n"),
        ("pack16_arity", "fn main() { println(@pack_u16_le(1)) }\n"),
        ("pack16_float", "fn main() { println(@pack_u16_le(1.5, 2)) }\n"),
        ("cpu_has_int", "fn main() { println(@cpu_has(1)) }\n"),
        ("cpu_has_arity", "fn main() { println(@cpu_has(\"avx2\", 1)) }\n"),
        ("endian_arg", "fn main() { println(@target_endian(1)) }\n"),
        ("cpu_has_runtime_str", "fn f() -> int {\n    let s: str = \"avx2\"\n    if @cpu_has(s) { return 1 }\n    return 0\n}\nfn main() { println(f()) }\n"),
    ];
    for (name, src) in cases {
        let sir = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
            Ok(_) => "OK".to_string(),
            Err(e) => e.replace('\u{1b}', "").lines().next().unwrap_or("").to_string(),
        };
        let nat = match native(src, &format!("dg_{name}"), OptTier::O0) {
            Ok(l) => format!("RUN {}", l.join(",")),
            Err(e) => e.chars().take(120).collect(),
        };
        println!("R2D {name} => {sir} || native: {nat}");
    }
}
