#![forbid(unsafe_code)]
//! TEMPORARY R1 slice-1 measurement probe (removed by cleanup before merge).
//! Measures current clz/ctz/pop_count/byte_swap results for narrow BitInt
//! operands on native O0-O3 and in reference_eval. No pins, no semantic change.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};

const OPS: [&str; 4] = ["clz", "ctz", "pop_count", "byte_swap"];

fn cases() -> Vec<(&'static str, Vec<i64>)> {
    vec![
        ("u8", vec![1, 128, 0]),
        ("u16", vec![1, 32768, 256]),
        ("u32", vec![1, 2147483648, 65536]),
        ("i8", vec![1, -1, -128]),
        ("i16", vec![1, -1, -32768]),
        ("i32", vec![1, -1, -2147483648]),
    ]
}

fn source(ty: &str, v: i64) -> String {
    let mut s = String::new();
    for op in OPS {
        s.push_str(&format!(
            "fn {op}_v() -> int {{ let x: {ty} = @bit_cast({ty}, @black_box({v})) return @{op}(x) }}\n"
        ));
    }
    s.push_str("fn main() {\n");
    for op in OPS {
        s.push_str(&format!("    println({op}_v())\n"));
    }
    s.push_str("}\n");
    s
}

fn native(src: &str, tag: &str, tier: OptTier) -> Result<Vec<String>, String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r1probe_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r1probe_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).map_err(|e| e.to_string())?;
    golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .map_err(|e| format!("compile: {e}"))?;
    let mut out = None;
    for _ in 0..20 {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => {
                out = Some(o);
                break;
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    let out = out.ok_or_else(|| "run failed".to_string())?;
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

fn reference(src: &str) -> Vec<String> {
    let p = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(p) => p,
        Err(e) => return vec![format!("ERR {e}"); OPS.len()],
    };
    OPS.iter()
        .map(|op| {
            let mut fuel = 1_000_000usize;
            match evaluate(&p, &format!("{op}_v"), &[], &mut fuel) {
                Ok(Value::Int(i)) => i.to_string(),
                Ok(other) => format!("{other:?}"),
                Err(e) => format!("ERR {e:?}"),
            }
        })
        .collect()
}

#[test]
fn r1_width_probe() {
    for (ty, values) in cases() {
        for v in values {
            let src = source(ty, v);
            let tag = format!("{ty}_{}", v.to_string().replace('-', "m"));
            let reference = reference(&src);
            for (tier, label) in [
                (OptTier::O0, "O0"),
                (OptTier::O1, "O1"),
                (OptTier::O2, "O2"),
                (OptTier::O3, "O3"),
            ] {
                let res = match native(&src, &format!("{tag}_{label}"), tier) {
                    Ok(lines) => lines.join(","),
                    Err(e) => format!("ERR {e}"),
                };
                println!("R1P {ty} {v} {label} native=[{res}] ref=[{}]", reference.join(","));
            }
        }
    }
}
