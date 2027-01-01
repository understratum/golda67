#![forbid(unsafe_code)]
//! TEMPORARY R1 slice-1b probe v3 (removed by cleanup). Reference-only bit_reverse
//! values; shift result normalization through a typed binding and through casts.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

fn reference(src: &str, names: &[&str]) -> Vec<String> {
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

fn native(src: &str, tag: &str) -> String {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r1c_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r1c_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).unwrap();
    match golda::compile_file_to_path_with_options(&src_path, &bin_path, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None) {
        Err(e) => format!("ERR compile {}", e.to_string().replace('\u{1b}', "").lines().next().unwrap_or("")),
        Ok(_) => {
            let out = std::process::Command::new(&bin_path).output().unwrap();
            String::from_utf8_lossy(&out.stdout).lines().collect::<Vec<_>>().join(",")
        }
    }
}

#[test]
fn r1_1b_v3() {
    for (ty, vals) in [
        ("u8", vec![1i64, 128, 255]),
        ("u16", vec![1, 32768]),
        ("u32", vec![1, 2147483648]),
        ("i8", vec![1, -1, -128]),
        ("i16", vec![1, -32768]),
        ("i32", vec![1, -2147483648]),
    ] {
        for v in vals {
            let src = format!(
                "fn rev_v() -> int {{\n    let x: {ty} = {ty}(@black_box({v}))\n    return @bit_reverse(x)\n}}\nfn rev_c() -> int {{\n    return @bit_reverse({ty}({v}))\n}}\nfn main() {{\n    println(rev_v())\n}}\n"
            );
            let r = reference(&src, &["rev_v", "rev_c"]);
            println!("R1V {ty} {v} ref={}", r.join("|"));
        }
    }
    // shift normalization through typed binding and casts (native + reference)
    let probes: &[(&str, &str)] = &[
        ("u8_let_shl", "fn f() -> int {\n    let x: u8 = u8(@black_box(128))\n    let y: u8 = x << 1\n    return @int_cast(int, y)\n}\nfn main() {\n    println(f())\n}\n"),
        ("i8_let_shl", "fn f() -> int {\n    let x: i8 = i8(@black_box(1))\n    let y: i8 = x << 7\n    return @int_cast(int, y)\n}\nfn main() {\n    println(f())\n}\n"),
        ("u8_cast_shl", "fn f() -> int {\n    let x: u8 = u8(@black_box(128))\n    return @int_cast(int, @int_cast(u8, x << 1))\n}\nfn main() {\n    println(f())\n}\n"),
        ("u8_let_const9", "fn f() -> int {\n    let y: u8 = u8(1) << 9\n    return @int_cast(int, y)\n}\nfn main() {\n    println(f())\n}\n"),
        ("u8_truncate_256", "fn f() -> int {\n    return @int_cast(int, @truncate(u8, 256))\n}\nfn main() {\n    println(f())\n}\n"),
    ];
    for (name, src) in probes {
        println!("R1S {name} native={} ref={}", native(src, name), reference(src, &["f"]).join("|"));
    }
}
