#![forbid(unsafe_code)]
//! TEMPORARY R2 slice-4 measurement: memory_oracle on struct-returning receipts of arith.gld.
use golda::memory_oracle::{self, Limits};

const CORE: &str = include_str!("../selfhost/core/arith.gld");
const GRID: [u64; 16] = [
    0, 1, 2, 3, 7, 0xFFFF_FFFF, 0x1_0000_0000, 0x1_0000_0001, 0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000, 0x8000_0000_0000_0001, 0xFFFF_FFFF_FFFF_FFFE, 0xFFFF_FFFF_FFFF_FFFF,
    0xFEDC_BA98_0123_4567, 0x0000_0000_FFFF_FFFE, 0x1234_5678_90AB_CDEF,
];

fn tuples() -> Vec<[u64; 4]> {
    let mut out = Vec::new();
    for i in 0..16 { for j in 0..16 {
        out.push([GRID[i], GRID[(3 * i + 1) % 16], GRID[j], GRID[(5 * j + 2) % 16]]);
    }}
    out
}

// Field spec: returns the expected 64-bit word (bool as 0/1) for an input tuple.
type Spec = fn([u64; 4]) -> u64;

struct Prog { name: &'static str, params: &'static str, args: &'static str, ret: &'static str, body: &'static str, spec: Spec }

fn s(x: u64) -> i64 { x as i64 }

const PROGS: &[Prog] = &[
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

fn run() {
    // Grid inputs: for 2-arg programs use the (a, b) = (GRID[i], GRID[j]) pairs from tuples()[n][0], [2].
    let ts = tuples();
    for p in PROGS {
        let src = format!("{CORE}fn main({params}) -> {ret} {{\n    {body}\n}}\n", params = p.params, ret = p.ret, body = p.body);
        let prog = match golda::compile_to_sir_with_tier(&src, golda::ast::OptTier::O0) {
            Ok(prog) => prog,
            Err(e) => { println!("R2M {} sir=ERR[{}]", p.name, first_line(&e)); continue; }
        };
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
        println!("R2M {} sir=OK memory: ok={ok} mismatch={mism} unsupported={unsup} other={other} first={}", p.name, first.unwrap_or("-".into()));
    }
}

#[test]
fn r2_memory_struct_probe() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(run).expect("spawn").join().expect("probe");
}
