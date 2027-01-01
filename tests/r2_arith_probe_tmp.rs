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
";

const ENTRIES: &[(&str, &str, &str)] = &[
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
    ("div_guard_zero", "int", "let b = @black_box(0)\n    if b == 0 { return -1 }\n    return @black_box(7) / b"),
    ("div_guard_min_m1", "int", "let b = @black_box(-1)\n    if b == 0 { return -1 }\n    return @black_box(-9223372036854775807 - 1) / b"),
    ("div_guard_trunc", "int", "let b = @black_box(2)\n    if b == 0 { return -1 }\n    return @black_box(-7) / b"),
    ("rem_guard_trunc", "int", "let b = @black_box(2)\n    if b == 0 { return -1 }\n    return @black_box(-7) % b"),
    ("rem_guard_zero", "int", "let b = @black_box(0)\n    if b == 0 { return -1 }\n    return @black_box(7) % b"),
    ("div_total_zero", "int", "return @black_box(7) /? @black_box(0)"),
    ("div_total_min_m1", "int", "return @black_box(-9223372036854775807 - 1) /? @black_box(-1)"),
    ("intr_div_trunc_zero", "int", "return @div_trunc(@black_box(7), @black_box(0))"),
    ("raw_div_unguarded", "int", "return @black_box(7) / @black_box(0)"),
];

fn native_run(src: &str, tag: &str, tier: OptTier) -> String {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("r2a_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("r2a_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write");
    if let Err(e) = golda::compile_file_to_path_with_options(&src_path, &bin_path, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None) {
        let msg: String = e.replace('\u{1b}', "").lines().find(|l| l.contains("error")).unwrap_or("").chars().take(120).collect();
        return format!("CERR[{msg}]");
    }
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return format!("RUNERR[{e}]"),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    format!("OUT[{stdout}] exit={:?}", out.status.code())
}

fn run_all() {
    for (name, ty, body) in ENTRIES {
        let src = format!("{PRELUDE}fn t() -> {ty} {{\n    {body}\n}}\nfn main() {{\n    println(t())\n}}\n");
        let sir = golda::compile_to_sir_with_tier(&src, OptTier::O0);
        let (sir_s, ref_s, ora_s) = match &sir {
            Err(e) => (format!("ERR[{}]", e.replace('\u{1b}', "").lines().find(|l| l.contains("error")).unwrap_or("").chars().take(120).collect::<String>()), "-".to_string(), "-".to_string()),
            Ok(p) => {
                let mut fuel = 2_000_000usize;
                let r = match evaluate(p, "t", &[], &mut fuel) {
                    Ok(v) => format!("VAL[{v:?}]"),
                    Err(e) => format!("ERR[{e:?}]"),
                };
                let o = match PreparedProgram::new(p) {
                    Ok(vm) => {
                        let mut fuel = 2_000_000usize;
                        let mut scratch = Scratch::default();
                        match vm.execute("t", &[], &mut fuel, &mut scratch) {
                            Ok(v) => format!("VAL[{v:?}]"),
                            Err(e) => format!("ERR[{e:?}]"),
                        }
                    }
                    Err(e) => format!("PREP_ERR[{e:?}]"),
                };
                ("OK".to_string(), r, o)
            }
        };
        let n0 = native_run(&src, &format!("{name}_o0"), OptTier::O0);
        let n2 = native_run(&src, &format!("{name}_o2"), OptTier::O2);
        println!("R2P {name} sir={sir_s} ref={ref_s} oracle={ora_s} native_O0={n0} native_O2={n2}");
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
