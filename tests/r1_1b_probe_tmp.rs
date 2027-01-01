#![forbid(unsafe_code)]
//! TEMPORARY R1 slice-1b measurement probe (removed by cleanup before merge).
//! Measures shift results, bit_reverse availability, and existing diagnostics.
//! No pins, no semantic change.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

fn cases() -> Vec<(&'static str, Vec<i64>, Vec<i64>)> {
    vec![
        ("u8", vec![1, 128, 255], vec![1, 7, 8, 9, 63]),
        ("u16", vec![1, 32768, 65535], vec![1, 15, 16, 17, 63]),
        ("u32", vec![1, 2147483648], vec![1, 31, 32, 33, 63]),
        ("i8", vec![1, -1, -128], vec![1, 7, 8, 9, 63]),
        ("i16", vec![1, -1, -32768], vec![1, 15, 16, 17, 63]),
        ("i32", vec![1, -1, -2147483648], vec![1, 31, 32, 33, 63]),
    ]
}

fn shift_names(ks: &[i64]) -> Vec<String> {
    let mut v = Vec::new();
    for k in ks {
        v.push(format!("shl_k{k}"));
        v.push(format!("shr_k{k}"));
        v.push(format!("shlc_k{k}"));
        v.push(format!("shrc_k{k}"));
    }
    v
}

fn shift_source(ty: &str, v: i64, ks: &[i64]) -> String {
    let mut s = String::new();
    for k in ks {
        s.push_str(&format!(
            "fn shl_k{k}() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    let k: int = @black_box({k})\n    return @int_cast(int, x << k)\n}}\n"
        ));
        s.push_str(&format!(
            "fn shr_k{k}() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    let k: int = @black_box({k})\n    return @int_cast(int, x >> k)\n}}\n"
        ));
        s.push_str(&format!("fn shlc_k{k}() -> int {{\n    return @int_cast(int, {ty}({v}) << {k})\n}}\n"));
        s.push_str(&format!("fn shrc_k{k}() -> int {{\n    return @int_cast(int, {ty}({v}) >> {k})\n}}\n"));
    }
    s.push_str("fn main() {\n");
    for n in shift_names(ks) {
        s.push_str(&format!("    println({n}())\n"));
    }
    s.push_str("}\n");
    s
}

fn native(src: &str, tag: &str, tier: OptTier) -> Result<Vec<String>, String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r1b_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r1b_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).map_err(|e| e.to_string())?;
    golda::compile_file_to_path_with_options(&src_path, &bin_path, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
        .map_err(|e| format!("compile: {}", e.to_string().replace('\u{1b}', "")))?;
    let out = std::process::Command::new(&bin_path).output().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

fn reference(src: &str, names: &[String]) -> Vec<String> {
    let p = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(p) => p,
        Err(e) => return vec![format!("ERR {}", e.replace('\u{1b}', "").lines().next().unwrap_or(""))],
    };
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

#[test]
fn r1_1b_shift_probe() {
    for (ty, values, ks) in cases() {
        for v in values {
            let src = shift_source(ty, v, &ks);
            let names = shift_names(&ks);
            let tag = format!("{ty}_{}", v.to_string().replace('-', "m"));
            let r = reference(&src, &names);
            for (tier, label) in [(OptTier::O0, "O0"), (OptTier::O1, "O1"), (OptTier::O2, "O2"), (OptTier::O3, "O3")] {
                let nat = match native(&src, &format!("{tag}_{label}"), tier) {
                    Ok(l) => l.join(","),
                    Err(e) => format!("ERR {e}"),
                };
                println!("R1P {ty} {v} {label} native=[{nat}] ref=[{}]", r.join(","));
            }
        }
        // names list printed once per type for decoding
        println!("R1N {ty} {}", shift_names(&ks).join(","));
    }
}

#[test]
fn r1_1b_bit_reverse_probe() {
    for (ty, values, _) in cases() {
        for v in values {
            let src = format!(
                "fn rev_v() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    return @bit_reverse(x)\n}}\nfn rev_c() -> int {{\n    return @bit_reverse({ty}({v}))\n}}\nfn main() {{\n    println(rev_v())\n    println(rev_c())\n}}\n"
            );
            let names = vec!["rev_v".to_string(), "rev_c".to_string()];
            let r = reference(&src, &names);
            let tag = format!("rev_{ty}_{}", v.to_string().replace('-', "m"));
            let nat = match native(&src, &format!("{tag}_O0"), OptTier::O0) {
                Ok(l) => l.join(","),
                Err(e) => format!("ERR {e}"),
            };
            println!("R1V {ty} {v} native=[{nat}] ref=[{}]", r.join(","));
        }
    }
}

#[test]
fn r1_1b_diag_probe() {
    let cases: &[(&str, &str)] = &[
        ("rotl_bitint", "fn f() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, @rotl(x, 3))\n}\nfn main() {\n    println(f())\n}\n"),
        ("rotr_bitint", "fn f() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, @rotr(x, 3))\n}\nfn main() {\n    println(f())\n}\n"),
        ("rotl_int_ok", "fn f() -> int {\n    return @rotl(1, 3)\n}\nfn main() {\n    println(f())\n}\n"),
        ("shl_float_count", "fn f() -> int {\n    let x: u8 = u8(@black_box(1))\n    return @int_cast(int, x << 1.5)\n}\nfn main() {\n    println(f())\n}\n"),
        ("shl_bitint_count", "fn f() -> int {\n    let x: u8 = u8(@black_box(1))\n    let k: u8 = u8(2)\n    return @int_cast(int, x << k)\n}\nfn main() {\n    println(f())\n}\n"),
        ("shl_const_64_int", "fn main() {\n    println(1 << 64)\n}\n"),
        ("shl_const_9_u8", "fn f() -> int {\n    return @int_cast(int, u8(1) << 9)\n}\nfn main() {\n    println(f())\n}\n"),
        ("shr_const_neg_int", "fn main() {\n    println(1 >> -1)\n}\n"),
        ("shl_bool", "fn main() {\n    println(true << 1)\n}\n"),
        ("bit_reverse_float", "fn f() -> int {\n    return @bit_reverse(1.5)\n}\nfn main() {\n    println(f())\n}\n"),
        ("clz_float", "fn f() -> int {\n    return @clz(1.5)\n}\nfn main() {\n    println(f())\n}\n"),
        ("bit_reverse_bool", "fn f() -> int {\n    return @bit_reverse(true)\n}\nfn main() {\n    println(f())\n}\n"),
        ("bit_reverse_int_native", "fn f() -> int {\n    return @bit_reverse(@black_box(1))\n}\nfn main() {\n    println(f())\n}\n"),
    ];
    for (name, src) in cases {
        let res = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
            Ok(_) => "OK".to_string(),
            Err(e) => e.replace('\u{1b}', "").lines().take(1).collect::<Vec<_>>().join(" | "),
        };
        let nat = match native(src, &format!("diag_{name}"), OptTier::O0) {
            Ok(l) => format!("RUN {}", l.join(",")),
            Err(e) => e.chars().take(140).collect(),
        };
        println!("R1D {name} => {res} || native: {nat}");
    }
}
