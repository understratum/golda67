#![forbid(unsafe_code)]
//! TEMPORARY R2 slice-2 MEASUREMENT probe (not for the final test suite).
//! For each arithmetic form: SIR compile, native O0/O2 (grid print), reference_eval,
//! oracle_vm and memory_oracle (main(a,b) grid), against a Rust spec.
//! Output lines: R2M ...

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::memory_oracle::{self, Limits};
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, Value};

const GRID: [u64; 16] = [
    0, 1, 2, 3, 7, 0xFFFF_FFFF, 0x1_0000_0000, 0x1_0000_0001, 0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000, 0x8000_0000_0000_0001, 0xFFFF_FFFF_FFFF_FFFE, 0xFFFF_FFFF_FFFF_FFFF,
    0xFEDC_BA98_0123_4567, 0x0000_0000_FFFF_FFFE, 0x1234_5678_90AB_CDEF,
];

struct Form {
    name: &'static str,
    p: &'static str,   // param type
    r: &'static str,   // return type
    expr: &'static str, // body over a, b
    spec: fn(u64, u64) -> u64,
    grid: bool,
}

fn s(x: u64) -> i64 { x as i64 }

const FORMS: &[Form] = &[
    Form { name: "mul_hi64", p: "int", r: "int", expr: "@mul_hi64(a, b)", grid: true,
        spec: |a, b| (((s(a) as i128) * (s(b) as i128)) >> 64) as i64 as u64 },
    Form { name: "umul_hi64", p: "int", r: "int", expr: "@umul_hi64(a, b)", grid: true,
        spec: |a, b| (((a as u128) * (b as u128)) >> 64) as u64 },
    Form { name: "ov_add_int", p: "int", r: "bool", expr: "@overflow_add(a, b)", grid: true,
        spec: |a, b| s(a).checked_add(s(b)).is_none() as u64 },
    Form { name: "ov_sub_int", p: "int", r: "bool", expr: "@overflow_sub(a, b)", grid: true,
        spec: |a, b| s(a).checked_sub(s(b)).is_none() as u64 },
    Form { name: "ov_mul_int", p: "int", r: "bool", expr: "@overflow_mul(a, b)", grid: true,
        spec: |a, b| s(a).checked_mul(s(b)).is_none() as u64 },
    Form { name: "wrap_add_int", p: "int", r: "int", expr: "@wrap_add(a, b)", grid: true,
        spec: |a, b| a.wrapping_add(b) },
    Form { name: "wrap_mul_int", p: "int", r: "int", expr: "@wrap_mul(a, b)", grid: true,
        spec: |a, b| a.wrapping_mul(b) },
    Form { name: "u64_add_op", p: "u64", r: "u64", expr: "a + b", grid: true,
        spec: |a, b| a.wrapping_add(b) },
    Form { name: "u64_mul_op", p: "u64", r: "u64", expr: "a * b", grid: true,
        spec: |a, b| a.wrapping_mul(b) },
    Form { name: "u64_lt_op", p: "u64", r: "bool", expr: "a < b", grid: true,
        spec: |a, b| (a < b) as u64 },
    Form { name: "u64_carry_formula", p: "u64", r: "bool", expr: "(((a & b) | ((a | b) & ~(a + b))) >> 63) == 1", grid: true,
        spec: |a, b| a.checked_add(b).is_none() as u64 },
    Form { name: "u64_umulhi_via_int", p: "u64", r: "u64",
        expr: "@int_cast(u64, @umul_hi64(@int_cast(int, a), @int_cast(int, b)))", grid: true,
        spec: |a, b| (((a as u128) * (b as u128)) >> 64) as u64 },
    Form { name: "u64_int_cast_rt", p: "u64", r: "u64", expr: "@int_cast(u64, @int_cast(int, a))", grid: true,
        spec: |a, _b| a },
    Form { name: "u64_and_op", p: "u64", r: "u64", expr: "a & b", grid: true, spec: |a, b| a & b },
    Form { name: "u64_or_op", p: "u64", r: "u64", expr: "a | b", grid: true, spec: |a, b| a | b },
    Form { name: "u64_xor_op", p: "u64", r: "u64", expr: "a ^ b", grid: true, spec: |a, b| a ^ b },
    Form { name: "u64_not_op", p: "u64", r: "u64", expr: "~a", grid: true, spec: |a, _b| !a },
    Form { name: "u64_shr63_op", p: "u64", r: "u64", expr: "a >> 63", grid: true, spec: |a, _b| a >> 63 },
    Form { name: "u64_shr63_eq1", p: "u64", r: "bool", expr: "(a >> 63) == 1", grid: true, spec: |a, _b| (a >> 63 == 1) as u64 },
    Form { name: "u64_eq_op", p: "u64", r: "bool", expr: "a == b", grid: true, spec: |a, b| (a == b) as u64 },
    Form { name: "u64_lt_via_int_flip", p: "u64", r: "bool",
        expr: "(@int_cast(int, a) ^ (-9223372036854775807 - 1)) < (@int_cast(int, b) ^ (-9223372036854775807 - 1))", grid: true,
        spec: |a, b| (a < b) as u64 },
    Form { name: "int_shr63_op", p: "int", r: "int", expr: "a >> 63", grid: true, spec: |a, _b| (s(a) >> 63) as u64 },

    Form { name: "u64_identity", p: "u64", r: "u64", expr: "a", grid: true, spec: |a, _b| a },
    Form { name: "u64_add_ov_flip", p: "u64", r: "bool",
        expr: "(@int_cast(int, a + b) ^ (-9223372036854775807 - 1)) < (@int_cast(int, a) ^ (-9223372036854775807 - 1))", grid: true,
        spec: |a, b| a.checked_add(b).is_none() as u64 },
    Form { name: "u64_sub_borrow_flip", p: "u64", r: "bool",
        expr: "(@int_cast(int, a) ^ (-9223372036854775807 - 1)) < (@int_cast(int, b) ^ (-9223372036854775807 - 1))", grid: true,
        spec: |a, b| (a < b) as u64 },
    Form { name: "u64_mul_ov_umulhi", p: "u64", r: "bool",
        expr: "@umul_hi64(@int_cast(int, a), @int_cast(int, b)) != 0", grid: true,
        spec: |a, b| a.checked_mul(b).is_none() as u64 },
    Form { name: "u64_mul_lo_via_int", p: "u64", r: "u64",
        expr: "@int_cast(u64, @int_cast(int, a) * @int_cast(int, b))", grid: true,
        spec: |a, b| a.wrapping_mul(b) },
    Form { name: "u64_add_via_int", p: "u64", r: "u64",
        expr: "@int_cast(u64, @int_cast(int, a) + @int_cast(int, b))", grid: true,
        spec: |a, b| a.wrapping_add(b) },
    Form { name: "u64_shr63_and1", p: "u64", r: "u64", expr: "(a >> 63) & 1", grid: true,
        spec: |a, _b| (a >> 63) & 1 },
    Form { name: "u128_type", p: "u128", r: "u128", expr: "a", grid: false, spec: |a, _| a },
    Form { name: "i128_type", p: "i128", r: "i128", expr: "a", grid: false, spec: |a, _| a },
];

fn lit_int(v: u64) -> String {
    let x = s(v);
    if x == i64::MIN { "(-9223372036854775807 - 1)".into() } else { format!("({x})") }
}
fn lit_u64(v: u64) -> String { format!("(0x{v:X})") }

fn lit(ty: &str, v: u64) -> String { if ty == "u64" { lit_u64(v) } else { lit_int(v) } }

fn first_line(e: &str) -> String {
    e.replace('\u{1b}', "").lines().find(|l| l.contains("error")).unwrap_or("").chars().take(140).collect()
}

fn native(src: &str, tag: &str, tier: OptTier) -> Result<Vec<String>, String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let sp = dir.join(format!("r2m_{tag}_{pid}.gld"));
    let bp = dir.join(format!("r2m_{tag}_{pid}.bin"));
    std::fs::write(&sp, src).map_err(|e| e.to_string())?;
    golda::compile_file_to_path_with_options(&sp, &bp, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
        .map_err(|e| format!("CERR[{}]", first_line(&e)))?;
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bp).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(format!("RUNERR[{e}]")),
        }
    };
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    if !out.status.success() { return Err(format!("EXIT[{:?}]", out.status.code())); }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).collect())
}

fn parse_word(line: &str) -> Option<u64> {
    if line == "true" { return Some(1); }
    if line == "false" { return Some(0); }
    let v: i128 = line.parse().ok()?;
    Some((v as i64) as u64)
}

#[derive(Default)]
struct Tally { ok: usize, mismatch: usize, unsupported: usize, other: usize, first_bad: Option<String> }

impl Tally {
    fn add(&mut self, got: Result<u64, String>, want: u64, label: impl Fn() -> String) {
        match got {
            Ok(v) if v == want => self.ok += 1,
            Ok(v) => {
                self.mismatch += 1;
                if self.first_bad.is_none() { self.first_bad = Some(format!("{} got={v:#x} want={want:#x}", label())); }
            }
            Err(e) if e.contains("Unsupported") => self.unsupported += 1,
            Err(e) => {
                self.other += 1;
                if self.first_bad.is_none() { self.first_bad = Some(format!("{} err={e}", label())); }
            }
        }
    }
    fn render(&self) -> String {
        format!("ok={} mismatch={} unsupported={} other={} first={}", self.ok, self.mismatch, self.unsupported, self.other, self.first_bad.clone().unwrap_or("-".into()))
    }
}

fn map_val(v: &Value) -> u64 {
    match v { Value::Int(x) => *x as u64, Value::Bool(b) => *b as u64, _ => u64::MAX }
}

fn run() {
    for f in FORMS {
        // Engine program: main(a, b) -> R
        let eng = format!("fn main(a: {p}, b: {p}) -> {r} {{\n    return {e}\n}}\n", p = f.p, r = f.r, e = f.expr);
        let sir = golda::compile_to_sir_with_tier(&eng, OptTier::O0);
        let prog = match sir {
            Err(e) => {
                println!("R2M {} sir=ERR[{}]", f.name, first_line(&e));
                // native compile status for the same form
                let nat = format!("fn f(a: {p}, b: {p}) -> {r} {{\n    return {e}\n}}\nfn main() {{\n    println(f({la}, {lb}))\n}}\n",
                    p = f.p, r = f.r, e = f.expr, la = lit(f.p, 1), lb = lit(f.p, 2));
                println!("R2M {} native_O0={:?}", f.name, native(&nat, &format!("{}_o0", f.name), OptTier::O0).err());
                continue;
            }
            Ok(p) => p,
        };
        if !f.grid {
            println!("R2M {} sir=OK (compile-only form)", f.name);
            continue;
        }
        // Native program: print f(a,b) over the grid.
        let mut nat = format!("fn f(a: {p}, b: {p}) -> {r} {{\n    return {e}\n}}\nfn main() {{\n", p = f.p, r = f.r, e = f.expr);
        let mut pairs = Vec::new();
        for &a in &GRID { for &b in &GRID {
            nat.push_str(&format!("    println(f({}, {}))\n", lit(f.p, a), lit(f.p, b)));
            pairs.push((a, b));
        }}
        nat.push_str("}\n");
        let vm = PreparedProgram::new(&prog);
        let mut t_ref = Tally::default();
        let mut t_vm = Tally::default();
        let mut t_mem = Tally::default();
        let mut t_nat = [Tally::default(), Tally::default()];
        let nat_out = [native(&nat, &format!("{}_o0", f.name), OptTier::O0), native(&nat, &format!("{}_o2", f.name), OptTier::O2)];
        for (i, (a, b)) in pairs.iter().copied().enumerate() {
            let want = (f.spec)(a, b);
            let label = || format!("({a:#x},{b:#x})");
            let args = [Value::Int(a as i64), Value::Int(b as i64)];
            let mut fuel = 2_000_000usize;
            t_ref.add(evaluate(&prog, "main", &args, &mut fuel).map(|v| map_val(&v)).map_err(|e| format!("{e:?}")), want, label);
            match &vm {
                Ok(vm) => {
                    let mut fuel = 2_000_000usize;
                    let mut sc = Scratch::default();
                    t_vm.add(vm.execute("main", &args, &mut fuel, &mut sc).map(|v| map_val(&v)).map_err(|e| format!("{e:?}")), want, label);
                }
                Err(e) => t_vm.add(Err(format!("{e:?}")), want, label),
            }
            t_mem.add(memory_oracle::execute(&prog, &[a as i64, b as i64], Limits::default())
                .map(|e| e.return_code as u64).map_err(|e| format!("{e:?}")), want, label);
            for (k, out) in nat_out.iter().enumerate() {
                match out {
                    Ok(lines) => {
                        let got = lines.get(i).and_then(|l| parse_word(l)).ok_or_else(|| "parse".to_string());
                        t_nat[k].add(got, want, label);
                    }
                    Err(e) => t_nat[k].add(Err(e.clone()), want, label),
                }
            }
        }
        println!("R2M {} sir=OK", f.name);
        println!("R2M {}   native_O0: {}", f.name, match &nat_out[0] { Ok(_) => t_nat[0].render(), Err(e) => e.clone() });
        println!("R2M {}   native_O2: {}", f.name, match &nat_out[1] { Ok(_) => t_nat[1].render(), Err(e) => e.clone() });
        println!("R2M {}   reference_eval: {}", f.name, t_ref.render());
        println!("R2M {}   oracle_vm: {}", f.name, t_vm.render());
        println!("R2M {}   memory_oracle: {}", f.name, t_mem.render());
    }
}

#[test]
fn r2_slice2_measurement_probe() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(run).expect("spawn").join().expect("probe thread");
}
