#![forbid(unsafe_code)]
//! R2 / A2 slice 2 pins for selfhost/core/arith.gld (u64 receipts, wide-128).
//! Native O0/O2 must match the Rust spec over a boundary grid.
//! reference_eval and oracle_vm return Unsupported for u64 (BitInt) values and for
//! struct-returning functions; measured in PR #289 (u64_identity, *_add_u64 forms).
//! Gaps and divergences are tabled in docs/GOLDA_R2_ARITHMETIC.md.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, EvalError};

const CORE: &str = include_str!("../selfhost/core/arith.gld");

const GRID: [u64; 16] = [
    0, 1, 2, 3, 7, 0xFFFF_FFFF, 0x1_0000_0000, 0x1_0000_0001, 0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000, 0x8000_0000_0000_0001, 0xFFFF_FFFF_FFFF_FFFE, 0xFFFF_FFFF_FFFF_FFFF,
    0xFEDC_BA98_0123_4567, 0x0000_0000_FFFF_FFFE, 0x1234_5678_90AB_CDEF,
];

fn lit(v: u64) -> String {
    format!("(0x{v:X})")
}

fn lit_i64(v: u64) -> String {
    let x = v as i64;
    if x == i64::MIN { "(-9223372036854775807 - 1)".into() } else { format!("({x})") }
}

// Tuple n = i * 16 + j. add/sub/mul/wide_mul use (a, b) = (GRID[i], GRID[j]);
// wide_add uses (ah, al, bh, bl) = (GRID[i], GRID[(3i+1)%16], GRID[j], GRID[(5j+2)%16]).
fn tuples() -> Vec<(u64, u64, [u64; 4])> {
    let mut out = Vec::new();
    for i in 0..16 {
        for j in 0..16 {
            let a = GRID[i];
            let b = GRID[j];
            let wide = [GRID[i], GRID[(3 * i + 1) % 16], GRID[j], GRID[(5 * j + 2) % 16]];
            out.push((a, b, wide));
        }
    }
    out
}

fn grid_program() -> String {
    let mut src = String::from(CORE);
    for (n, (a, b, w)) in tuples().iter().enumerate() {
        src.push_str(&format!(
            "fn c_{n}() {{\n\
             \x20   let ad = chk_add_u64({a}, {b})\n    println(ad.ok)\n    println(ad.value)\n\
             \x20   let sb = chk_sub_u64({a}, {b})\n    println(sb.ok)\n    println(sb.value)\n\
             \x20   let ml = chk_mul_u64({a}, {b})\n    println(ml.ok)\n    println(ml.value)\n\
             \x20   let wm = wide_mul_u64({a}, {b})\n    println(wm.hi)\n    println(wm.lo)\n\
             \x20   let wa = wide_add_u128({ah}, {al}, {bh}, {bl})\n    println(wa.ok)\n    println(wa.hi)\n    println(wa.lo)\n\
             }}\n",
            a = lit(*a),
            b = lit(*b),
            ah = lit(w[0]),
            al = lit(w[1]),
            bh = lit(w[2]),
            bl = lit(w[3]),
        ));
    }
    for (n, (a, b, w)) in tuples().iter().enumerate() {
        src.push_str(&format!(
            "fn d_{n}() {{\n\
             \x20   let dv = chk_div_u64({a}, {b})\n    println(dv.ok)\n    println(dv.value)\n\
             \x20   let md = chk_mod_u64({a}, {b})\n    println(md.ok)\n    println(md.value)\n\
             \x20   let wm = wide_mul_i64({ai}, {bi})\n    println(wm.hi)\n    println(wm.lo)\n\
             \x20   let wa = wide_add_i128({ahi}, {al}, {bhi}, {bl})\n    println(wa.ok)\n    println(wa.hi)\n    println(wa.lo)\n\
             }}\n",
            a = lit(*a),
            b = lit(*b),
            ai = lit_i64(*a),
            bi = lit_i64(*b),
            ahi = lit_i64(w[0]),
            al = lit(w[1]),
            bhi = lit_i64(w[2]),
            bl = lit(w[3]),
        ));
    }
    src.push_str("fn main() {\n");
    for n in 0..tuples().len() {
        src.push_str(&format!("    c_{n}()\n"));
    }
    for n in 0..tuples().len() {
        src.push_str(&format!("    d_{n}()\n"));
    }
    src.push_str("}\n");
    src
}

// Expected output lines for tuple n, in the order printed by c_n.
fn expected_lines(a: u64, b: u64, w: [u64; 4]) -> Vec<String> {
    let mut v = Vec::new();
    let b2 = |x: bool| x.to_string();
    // add
    v.push(b2(a.checked_add(b).is_some()));
    if a.checked_add(b).is_some() {
        v.push(a.wrapping_add(b).to_string());
    } else {
        v.push("-".into());
    }
    // sub
    v.push(b2(a >= b));
    if a >= b {
        v.push(a.wrapping_sub(b).to_string());
    } else {
        v.push("-".into());
    }
    // mul
    v.push(b2(a.checked_mul(b).is_some()));
    if a.checked_mul(b).is_some() {
        v.push(a.wrapping_mul(b).to_string());
    } else {
        v.push("-".into());
    }
    // wide_mul (always exact)
    let p = (a as u128) * (b as u128);
    v.push(((p >> 64) as u64).to_string());
    v.push((p as u64).to_string());
    // wide_add
    let x = ((w[0] as u128) << 64) | w[1] as u128;
    let y = ((w[2] as u128) << 64) | w[3] as u128;
    match x.checked_add(y) {
        Some(s) => {
            v.push("true".into());
            v.push(((s >> 64) as u64).to_string());
            v.push((s as u64).to_string());
        }
        None => {
            v.push("false".into());
            v.push("-".into());
            v.push("-".into());
        }
    }
    v
}

// Expected output lines for tuple n, printed by d_n (division and signed wide).
// Division: value is 0 when ok = false (spec). Signed wide: hi/lo compared only when ok.
fn expected_div_lines(a: u64, b: u64, w: [u64; 4]) -> Vec<String> {
    let mut v = Vec::new();
    if b == 0 {
        v.push("false".into());
        v.push("0".into());
        v.push("false".into());
        v.push("0".into());
    } else {
        v.push("true".into());
        v.push((a / b).to_string());
        v.push("true".into());
        v.push((a % b).to_string());
    }
    // wide_mul_i64: exact signed 128-bit product
    let p = (a as i64 as i128) * (b as i64 as i128);
    v.push(((p >> 64) as i64 as u64).to_string());
    v.push((p as u64).to_string());
    // wide_add_i128: exact signed 128-bit sum with overflow receipt
    let x = ((w[0] as i64 as i128) << 64) + (w[1] as i128);
    let y = ((w[2] as i64 as i128) << 64) + (w[3] as i128);
    match x.checked_add(y) {
        Some(sum) => {
            v.push("true".into());
            v.push(((sum >> 64) as i64 as u64).to_string());
            v.push((sum as u64).to_string());
        }
        None => {
            v.push("false".into());
            v.push("-".into());
            v.push("-".into());
        }
    }
    v
}

fn native_output(src: &str, tag: &str, tier: OptTier) -> Vec<String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let sp = dir.join(format!("r2u64_{tag}_{pid}.gld"));
    let bp = dir.join(format!("r2u64_{tag}_{pid}.bin"));
    std::fs::write(&sp, src).expect("write source");
    golda::compile_file_to_path_with_options(&sp, &bp, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
        .unwrap_or_else(|e| panic!("native {tag} compile failed: {}", e.replace('\u{1b}', "")));
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bp).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("native {tag} run failed: {e}"),
        }
    };
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    assert!(out.status.success(), "native {tag} exited with {:?}", out.status.code());
    String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).collect()
}

// Normalize a printed word (signed or unsigned decimal, or bool) to u64 text for comparison.
fn norm(line: &str) -> String {
    if line == "true" || line == "false" || line == "-" {
        return line.to_string();
    }
    let v: i128 = line.parse().expect("integer line");
    ((v as i64) as u64).to_string()
}

fn check_native(lines: &[String], tag: &str) {
    let ts = tuples();
    let mut idx = 0;
    for (n, (a, b, w)) in ts.iter().enumerate() {
        let want = expected_lines(*a, *b, *w);
        for (k, exp) in want.iter().enumerate() {
            // A "-" expectation marks a value that is meaningless (receipt ok=false): not compared.
            if exp != "-" {
                let got = norm(&lines[idx]);
                assert_eq!(&got, exp, "{tag}: tuple {n} (a={a:#x}, b={b:#x}) field {k}");
            }
            idx += 1;
        }
    }
    for (n, (a, b, w)) in ts.iter().enumerate() {
        let want = expected_div_lines(*a, *b, *w);
        for (k, exp) in want.iter().enumerate() {
            if exp != "-" {
                let got = norm(&lines[idx]);
                assert_eq!(&got, exp, "{tag}: div tuple {n} (a={a:#x}, b={b:#x}) field {k}");
            }
            idx += 1;
        }
    }
    assert_eq!(idx, lines.len(), "{tag}: output line count");
}

fn pin_program() -> String {
    let mut src = String::from(CORE);
    src.push_str("fn pin_add() -> bool {\n    let r = chk_add_u64(0xFFFFFFFFFFFFFFFF, (0x1))\n    return r.ok\n}\n");
    src.push_str("fn pin_sub() -> bool {\n    let r = chk_sub_u64((0x0), (0x1))\n    return r.ok\n}\n");
    src.push_str("fn pin_mul() -> bool {\n    let r = chk_mul_u64((0x100000000), (0x100000000))\n    return r.ok\n}\n");
    src.push_str("fn pin_wide_hi() -> u64 {\n    let w = wide_mul_u64(0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFF)\n    return w.hi\n}\n");
    src.push_str("fn pin_wide_add() -> bool {\n    let w = wide_add_u128(0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFF, (0x0), (0x1))\n    return w.ok\n}\n");
    src.push_str("fn pin_div_u64() -> bool {\n    let r = chk_div_u64(0xFFFFFFFFFFFFFFFF, (0x3))\n    return r.ok\n}\n");
    src.push_str("fn pin_mod_u64() -> u64 {\n    let r = chk_mod_u64(0xFFFFFFFFFFFFFFFF, (0x3))\n    return r.value\n}\n");
    src.push_str("fn pin_wide_mul_i64() -> int {\n    let w = wide_mul_i64((-1), (-1))\n    return w.hi\n}\n");
    src.push_str("fn pin_wide_add_i128() -> bool {\n    let w = wide_add_i128(9223372036854775807, (0xFFFFFFFFFFFFFFFF), (0x0), (0x1))\n    return w.ok\n}\n");
    src.push_str("fn main() {\n    println(pin_add())\n    println(pin_sub())\n    println(pin_mul())\n    println(pin_wide_hi())\n    println(pin_wide_add())\n    println(pin_div_u64())\n    println(pin_mod_u64())\n    println(pin_wide_mul_i64())\n    println(pin_wide_add_i128())\n}\n");
    src
}

fn run_engines() {
    let src = grid_program();
    // Slice 5: every native tier (O0..O3) must match the same Rust spec; no per-tier expectations.
    for (tag, tier) in [("o0", OptTier::O0), ("o1", OptTier::O1), ("o2", OptTier::O2), ("o3", OptTier::O3)] {
        check_native(&native_output(&src, tag, tier), &format!("native_{}", tag.to_uppercase()));
    }

    let pin = golda::compile_to_sir_with_tier(&pin_program(), OptTier::O0)
        .unwrap_or_else(|e| panic!("pin program compile failed: {}", e.replace('\u{1b}', "")));
    let vm = PreparedProgram::new(&pin).expect("prepare oracle_vm");
    for name in ["pin_add", "pin_sub", "pin_mul", "pin_wide_hi", "pin_wide_add", "pin_div_u64", "pin_mod_u64", "pin_wide_mul_i64", "pin_wide_add_i128"] {
        // Pinned Unsupported: u64 (BitInt) values and struct-returning receipts are not
        // supported by reference_eval / oracle_vm (measured, PR #289).
        let mut fuel = 2_000_000usize;
        assert_eq!(evaluate(&pin, name, &[], &mut fuel), Err(EvalError::Unsupported), "reference_eval {name}");
        let mut fuel2 = 2_000_000usize;
        let mut sc = Scratch::default();
        assert_eq!(vm.execute(name, &[], &mut fuel2, &mut sc), Err(EvalError::Unsupported), "oracle_vm {name}");
    }
}

#[test]
fn r2_u64_and_wide128_receipts_match_native_and_pin_engine_gaps() {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(run_engines)
        .expect("spawn")
        .join()
        .expect("u64 pin thread");
}

// R2 slice 4: memory_oracle on u64 and struct-returning receipts of arith.gld.
// Each receipt field is its own main(); results compared with the Rust spec over the
// 16x16 grid. Measured exact (ok=256 for all 20 fields) in probe run 10dab40.
mod memory_pins {
    use super::GRID;
    use golda::memory_oracle::{self, Limits};

    const CORE: &str = super::CORE;

    fn tuples() -> Vec<[u64; 4]> {
        let mut out = Vec::new();
        for i in 0..16 { for j in 0..16 {
            out.push([GRID[i], GRID[(3 * i + 1) % 16], GRID[j], GRID[(5 * j + 2) % 16]]);
        }}
        out
    }

    type Spec = fn([u64; 4]) -> u64;
    struct Prog { name: &'static str, params: &'static str, args: &'static str, ret: &'static str, body: &'static str, spec: Spec }
    fn s(x: u64) -> i64 { x as i64 }

pub const PROGS: &[Prog] = &[
        Prog { name: "add_ok", params: "a: u64, b: u64", args: "a, b", ret: "bool", body: "let r = chk_add_u64(a, b)\n    return r.ok", spec: |t| t[0].checked_add(t[2]).is_some() as u64 },
        Prog { name: "add_val", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let r = chk_add_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_add(t[2]) },
        Prog { name: "sub_ok", params: "a: u64, b: u64", args: "a, b", ret: "bool", body: "let r = chk_sub_u64(a, b)\n    return r.ok", spec: |t| (t[0] >= t[2]) as u64 },
        Prog { name: "sub_val", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let r = chk_sub_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_sub(t[2]) },
        Prog { name: "mul_ok", params: "a: u64, b: u64", args: "a, b", ret: "bool", body: "let r = chk_mul_u64(a, b)\n    return r.ok", spec: |t| t[0].checked_mul(t[2]).is_some() as u64 },
        Prog { name: "mul_val", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let r = chk_mul_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_mul(t[2]) },
        Prog { name: "div_ok", params: "a: u64, b: u64", args: "a, b", ret: "bool", body: "let r = chk_div_u64(a, b)\n    return r.ok", spec: |t| (t[2] != 0) as u64 },
        Prog { name: "div_val", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let r = chk_div_u64(a, b)\n    return r.value", spec: |t| if t[2] == 0 { 0 } else { t[0] / t[2] } },
        Prog { name: "mod_ok", params: "a: u64, b: u64", args: "a, b", ret: "bool", body: "let r = chk_mod_u64(a, b)\n    return r.ok", spec: |t| (t[2] != 0) as u64 },
        Prog { name: "mod_val", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let r = chk_mod_u64(a, b)\n    return r.value", spec: |t| if t[2] == 0 { 0 } else { t[0] % t[2] } },
        Prog { name: "wmul_u_hi", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let w = wide_mul_u64(a, b)\n    return w.hi", spec: |t| (((t[0] as u128) * (t[2] as u128)) >> 64) as u64 },
        Prog { name: "wmul_u_lo", params: "a: u64, b: u64", args: "a, b", ret: "u64", body: "let w = wide_mul_u64(a, b)\n    return w.lo", spec: |t| t[0].wrapping_mul(t[2]) },
        Prog { name: "wadd_u_ok", params: "ah: u64, al: u64, bh: u64, bl: u64", args: "ah, al, bh, bl", ret: "bool", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.ok", spec: |t| { let x = ((t[0] as u128) << 64) | t[1] as u128; let y = ((t[2] as u128) << 64) | t[3] as u128; x.checked_add(y).is_some() as u64 } },
        Prog { name: "wadd_u_hi", params: "ah: u64, al: u64, bh: u64, bl: u64", args: "ah, al, bh, bl", ret: "u64", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.hi", spec: |t| { let x = ((t[0] as u128) << 64) | t[1] as u128; let y = ((t[2] as u128) << 64) | t[3] as u128; (x.wrapping_add(y) >> 64) as u64 } },
        Prog { name: "wadd_u_lo", params: "ah: u64, al: u64, bh: u64, bl: u64", args: "ah, al, bh, bl", ret: "u64", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.lo", spec: |t| t[1].wrapping_add(t[3]) },
        Prog { name: "wmul_i_hi", params: "a: int, b: int", args: "a, b", ret: "int", body: "let w = wide_mul_i64(a, b)\n    return w.hi", spec: |t| (((s(t[0]) as i128) * (s(t[2]) as i128)) >> 64) as i64 as u64 },
        Prog { name: "wmul_i_lo", params: "a: int, b: int", args: "a, b", ret: "u64", body: "let w = wide_mul_i64(a, b)\n    return w.lo", spec: |t| (((s(t[0]) as i128) * (s(t[2]) as i128)) as u64) },
        Prog { name: "wadd_i_ok", params: "ah: int, al: u64, bh: int, bl: u64", args: "ah, al, bh, bl", ret: "bool", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.ok", spec: |t| { let x = ((s(t[0]) as i128) << 64) + t[1] as i128; let y = ((s(t[2]) as i128) << 64) + t[3] as i128; x.checked_add(y).is_some() as u64 } },
        Prog { name: "wadd_i_hi", params: "ah: int, al: u64, bh: int, bl: u64", args: "ah, al, bh, bl", ret: "int", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.hi", spec: |t| { let x = ((s(t[0]) as i128) << 64) + t[1] as i128; let y = ((s(t[2]) as i128) << 64) + t[3] as i128; ((x.wrapping_add(y)) >> 64) as i64 as u64 } },
        Prog { name: "wadd_i_lo", params: "ah: int, al: u64, bh: int, bl: u64", args: "ah, al, bh, bl", ret: "u64", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.lo", spec: |t| t[1].wrapping_add(t[3]) },
    ];
    
    fn first_line(e: &str) -> String {
        e.replace('\u{1b}', "").lines().find(|l| l.contains("error")).unwrap_or("").chars().take(140).collect()
    }
    
    pub fn run_memory() {
        // Grid inputs: for 2-arg programs use the (a, b) = (GRID[i], GRID[j]) pairs from tuples()[n][0], [2].
        let ts = tuples();
        for p in PROGS {
            let src = format!("{core}fn main({params}) -> {ret} {{\n    {body}\n}}\n", core = CORE, params = p.params, ret = p.ret, body = p.body);
            let prog = golda::compile_to_sir_with_tier(&src, golda::ast::OptTier::O0)
                .unwrap_or_else(|e| panic!("memory_oracle {} compile: {}", p.name, first_line(&e)));
            let (mut ok, mut mism, mut unsup, mut other) = (0usize, 0usize, 0usize, 0usize);
            let mut first: Option<String> = None;
            for t in &ts {
                let args: Vec<i64> = if p.args.matches(',').count() == 1 { vec![t[0] as i64, t[2] as i64] } else { t.iter().map(|x| *x as i64).collect() };
                let want = (p.spec)(*t);
                match memory_oracle::execute(&prog, &args, Limits::default()) {
                    Ok(e) => {
                        let got = e.return_code as u64;
                        if got == want { ok += 1 } else {
                            mism += 1;
                            if first.is_none() { first = Some(format!("{t:x?} got={got:#x} want={want:#x}")); }
                        }
                    }
                    Err(e) => {
                        let msg = format!("{e:?}");
                        if msg.contains("Unsupported") { unsup += 1 } else {
                            other += 1;
                            if first.is_none() { first = Some(format!("{t:x?} err={}", msg.chars().take(120).collect::<String>())); }
                        }
                    }
                }
            }
            assert!(ok == 256 && mism == 0 && unsup == 0 && other == 0, "memory_oracle {} ok={ok} mismatch={mism} unsupported={unsup} other={other} first={}", p.name, first.clone().unwrap_or("-".into()));
        }
    }
}

#[test]
fn r2_memory_oracle_receipts_match_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(memory_pins::run_memory).expect("spawn").join().expect("memory pins");
}
