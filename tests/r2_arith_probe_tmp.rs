#![forbid(unsafe_code)]
//! TEMPORARY R2 arithmetic measurement probe (removed by cleanup before merge).
//! Checks checked add/sub/mul via @overflow_*, u64 carry formula, guarded
//! division, and raw division behaviour, on native O0/O2, reference_eval and
//! oracle_vm. Prints one line per function: R2P <fn> ...

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, Value};

const PRELUDE: &str = "struct Chk { ok: bool, value: int }
fn chk_add(a: int, b: int) -> Chk {
    return new Chk { ok: not @overflow_add(a, b), value: @wrap_add(a, b) }
}
fn chk_sub(a: int, b: int) -> Chk {
    return new Chk { ok: not @overflow_sub(a, b), value: @wrap_sub(a, b) }
}
fn chk_mul(a: int, b: int) -> Chk {
    return new Chk { ok: not @overflow_mul(a, b), value: @wrap_mul(a, b) }
}
fn u_carry(a: int, b: int) -> bool {
    let s = a + b
    return ((a & b) | ((a | b) & ~s)) < 0
}
fn sdiv(a: int, b: int) -> int {
    let bad = b == 0 or (a == -9223372036854775807 - 1 and b == -1)
    let d = if bad { 1 } else { b }
    return a / d
}
fn srem(a: int, b: int) -> int {
    let bad = b == 0 or (a == -9223372036854775807 - 1 and b == -1)
    let d = if bad { 1 } else { b }
    return a % d
}
";

const FNS: &[(&str, &str, &str)] = &[
    ("add_ovf", "bool", "let r = chk_add(@black_box(9223372036854775807), @black_box(1))\n    return not r.ok"),
    ("add_val", "int", "let r = chk_add(@black_box(2), @black_box(3))\n    return r.value"),
    ("add_ok", "bool", "let r = chk_add(@black_box(2), @black_box(3))\n    return r.ok"),
    ("sub_ovf", "bool", "let r = chk_sub(@black_box(-9223372036854775807 - 1), @black_box(1))\n    return not r.ok"),
    ("mul_ovf", "bool", "let r = chk_mul(@black_box(9223372036854775807), @black_box(2))\n    return not r.ok"),
    ("mul_val", "int", "let r = chk_mul(@black_box(-3), @black_box(4))\n    return r.value"),
    ("carry_max_1", "bool", "return u_carry(@black_box(-1), @black_box(1))"),
    ("carry_none", "bool", "return u_carry(@black_box(1), @black_box(2))"),
    ("carry_m1_m1", "bool", "return u_carry(@black_box(-1), @black_box(-1))"),
    ("carry_almost", "bool", "return u_carry(@black_box(-2), @black_box(1))"),
    ("sdiv_zero", "int", "return sdiv(@black_box(7), @black_box(0))"),
    ("sdiv_min_m1", "int", "return sdiv(@black_box(-9223372036854775807 - 1), @black_box(-1))"),
    ("sdiv_trunc", "int", "return sdiv(@black_box(-7), @black_box(2))"),
    ("srem_trunc", "int", "return srem(@black_box(-7), @black_box(2))"),
    ("srem_zero", "int", "return srem(@black_box(7), @black_box(0))"),
];

fn native_lines(src: &str, tag: &str, tier: OptTier) -> (Vec<String>, String) {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r2a_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r2a_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write");
    if let Err(e) = golda::compile_file_to_path_with_options(&src_path, &bin_path, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None) {
        return (vec![], format!("CERR {}", e.to_string().replace('\u{1b}', "").lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(200).collect::<String>()));
    }
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return (vec![], format!("RUNERR {e}")),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let lines = String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect();
    (lines, format!("status={:?}", out.status.code()))
}

fn run_all() {
    let mut src = String::from(PRELUDE);
    for (name, ty, body) in FNS {
        src.push_str(&format!("fn {name}() -> {ty} {{\n    {body}\n}}\n"));
    }
    src.push_str("fn main() {\n");
    for (name, _, _) in FNS {
        src.push_str(&format!("    println({name}())\n"));
    }
    src.push_str("}\n");
    let compiled = golda::compile_to_sir_with_tier(&src, OptTier::O0);
    let prog = match &compiled {
        Ok(p) => Some(p),
        Err(e) => {
            println!("R2P COMPILE_ERR {}", e.replace('\u{1b}', "").lines().next().unwrap_or(""));
            None
        }
    };
    let vm = prog.and_then(|p| PreparedProgram::new(p).ok());
    let mut native_o0 = native_lines(&src, "o0", OptTier::O0);
    let mut native_o2 = native_lines(&src, "o2", OptTier::O2);
    println!("R2P native_O0 {} lines={:?}", native_o0.1, native_o0.0);
    println!("R2P native_O2 {} lines={:?}", native_o2.1, native_o2.0);
    let _ = (&mut native_o0, &mut native_o2);
    for (i, (name, _, _)) in FNS.iter().enumerate() {
        let r = match prog {
            Some(p) => {
                let mut fuel = 2_000_000usize;
                match evaluate(p, name, &[], &mut fuel) {
                    Ok(Value::Int(v)) => format!("VAL {v}"),
                    Ok(Value::Bool(b)) => format!("VAL {b}"),
                    Ok(other) => format!("VAL {other:?}"),
                    Err(e) => format!("ERR {e:?}"),
                }
            }
            None => "-".into(),
        };
        let o = match &vm {
            Some(v) => {
                let mut fuel = 2_000_000usize;
                let mut scratch = Scratch::default();
                match v.execute(name, &[], &mut fuel, &mut scratch) {
                    Ok(Value::Int(x)) => format!("VAL {x}"),
                    Ok(Value::Bool(b)) => format!("VAL {b}"),
                    Ok(other) => format!("VAL {other:?}"),
                    Err(e) => format!("ERR {e:?}"),
                }
            }
            None => "-".into(),
        };
        let n0 = native_o0.0.get(i).cloned().unwrap_or_else(|| "-".into());
        let n2 = native_o2.0.get(i).cloned().unwrap_or_else(|| "-".into());
        println!("R2P {name} native_O0={n0} native_O2={n2} ref={r} oracle={o}");
    }
    // Raw division by zero, separate program (native behaviour).
    let raw = "fn raw(a: int, b: int) -> int {\n    return a / b\n}\nfn main() {\n    println(raw(@black_box(7), @black_box(0)))\n}\n";
    let (lines, st) = native_lines(raw, "raw", OptTier::O0);
    println!("R2P raw_div_zero native_O0 {st} lines={lines:?}");
    let rp = golda::compile_to_sir_with_tier(
        "fn raw(a: int, b: int) -> int {\n    return a / b\n}\nfn main() -> int {\n    return raw(7, 0)\n}\n",
        OptTier::O0,
    );
    if let Ok(p) = rp {
        let mut fuel = 100_000usize;
        println!("R2P raw_div_zero ref={:?}", evaluate(&p, "raw", &[Value::Int(7), Value::Int(0)], &mut fuel));
    }
}

#[test]
fn r2_arith_probe() {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(run_all)
        .expect("spawn")
        .join()
        .expect("probe thread");
}
