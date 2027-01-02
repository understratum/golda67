#![forbid(unsafe_code)]
//! R2 / A2 slice 2 pins for selfhost/core/arith.gld (u64 receipts, wide-128).
//! Native O0/O2 must match the Rust spec over a boundary grid.
//! Scalar u64 (BitInt) boundaries are supported by reference_eval and
//! oracle_vm since the Agent-4 scalar slice (validate-only boundary
//! check; measured grid below). Struct-returning receipt entries are
//! exact on reference_eval / oracle_vm / replay since the struct-return
//! slice (SRET backing materialization; measured grid below). Remaining
//! measured gaps: direct entry invocation of a struct-returning
//! function -> Arity (hidden __sret parameter; pinned in
//! engine_receipt_pins); array-return forms stay compile-rejected
//! (E0901 pins in the scalar section).
//! Gaps and divergences are tabled in docs/GOLDA_R2_ARITHMETIC.md.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::memory_oracle::{execute as mem_execute, Limits};
use golda::reference_eval::{evaluate, EvalError, Value};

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

// ---------------------------------------------------------------------
// Scalar BitInt slice (Agent 4): u64 boundary support in
// reference_eval / oracle_vm (+replay), validate-only. Grid: the same
// 16x16 boundary pairs as the native receipts. Expected values are an
// independent Rust u64 spec (wrapping ops; raw `<` is the documented
// signed compare, flip-`<` is unsigned). memory_oracle is the etalon
// cross-check via per-kernel main wrappers (scalar args, no literals).
// ---------------------------------------------------------------------

const SCALAR_KERNELS: &str = r#"
fn k_id(a: u64) -> u64 { return a }
fn k_add(a: u64, b: u64) -> u64 { return a + b }
fn k_sub(a: u64, b: u64) -> u64 { return a - b }
fn k_mul(a: u64, b: u64) -> u64 { return a * b }
fn k_and(a: u64, b: u64) -> u64 { return a & b }
fn k_or(a: u64, b: u64) -> u64 { return a | b }
fn k_xor(a: u64, b: u64) -> u64 { return a ^ b }
fn k_not(a: u64) -> u64 { return ~a }
fn k_eq(a: u64, b: u64) -> bool { return a == b }
fn k_lt_raw(a: u64, b: u64) -> bool { return a < b }
fn k_flip_lt(a: u64, b: u64) -> bool { return (@int_cast(int, a) ^ (-9223372036854775807 - 1)) < (@int_cast(int, b) ^ (-9223372036854775807 - 1)) }
fn k_cast_to_int(a: u64) -> int { return @int_cast(int, a) }
fn k_cfi(a: int, b: int) -> u64 { return @int_cast(u64, a) + @int_cast(u64, b) }
fn k_umulhi(a: u64, b: u64) -> int { return @umul_hi64(@int_cast(int, a), @int_cast(int, b)) }
fn k_widehi(a: u64, b: u64) -> u64 { return @int_cast(u64, @umul_hi64(@int_cast(int, a), @int_cast(int, b))) }
fn k_shr63(a: u64) -> u64 { return a >> 63 }
fn k_shr63_eq1(a: u64) -> bool { return (a >> 63) == (0x1) }
fn k_shr63_and1(a: u64) -> u64 { return (a >> 63) & (0x1) }
fn k_add_carry(a: u64, b: u64) -> bool { let s = a + b
    return (@int_cast(int, s) ^ (-9223372036854775807 - 1)) < (@int_cast(int, a) ^ (-9223372036854775807 - 1)) }
fn k_mul_ovf(a: u64, b: u64) -> bool { return @umul_hi64(@int_cast(int, a), @int_cast(int, b)) != 0 }
fn k_mul_via_int(a: u64, b: u64) -> u64 { return @int_cast(u64, @int_cast(int, a) * @int_cast(int, b)) }
fn k_id_u8(a: u8) -> u8 { return a }
fn k_add_u8(a: u8, b: u8) -> u8 { return @int_cast(u8, @int_cast(int, a) + @int_cast(int, b)) }
fn k_arr_sum(a: [u64; 2]) -> u64 { return a[0] + a[1] }
fn k_internal(a: int) -> int { let x: u64 = @int_cast(u64, a)
    let y: u64 = x + 1
    return @int_cast(int, y) }
fn k_internal_u8(a: int) -> int { let x: u8 = @int_cast(u8, a)
    return @int_cast(int, x) }
"#;

const SCALAR_MAIN: &str = r#"
fn main() {
    println(k_id((0x0)))
    println(k_add((0x0), (0x0)))
    println(k_sub((0x0), (0x0)))
    println(k_mul((0x0), (0x0)))
    println(k_and((0x0), (0x0)))
    println(k_or((0x0), (0x0)))
    println(k_xor((0x0), (0x0)))
    println(k_not((0x0)))
    println(k_eq((0x0), (0x0)))
    println(k_lt_raw((0x0), (0x0)))
    println(k_flip_lt((0x0), (0x0)))
    println(k_cast_to_int((0x0)))
    println(k_cfi((0), (0)))
    println(k_umulhi((0x0), (0x0)))
    println(k_widehi((0x0), (0x0)))
    println(k_shr63((0x0)))
    println(k_shr63_eq1((0x0)))
    println(k_shr63_and1((0x0)))
    println(k_add_carry((0x0), (0x0)))
    println(k_mul_ovf((0x0), (0x0)))
    println(k_mul_via_int((0x0), (0x0)))
    println(k_id_u8((0x0)))
    println(k_add_u8((0x0), (0x0)))
    println(k_arr_sum([(0x0), (0x0)]))
    println(k_internal((0)))
    println(k_internal_u8((0)))
}
"#;

fn mem_program(kernel_src: &str, wrapper_main: &str, label: &str) -> golda::ast::CompiledProgram {
    let src = format!("{kernel_src}\nfn main{wrapper_main}\n");
    golda::compile_to_sir_with_tier(&src, OptTier::O0)
        .unwrap_or_else(|e| panic!("{label} memory compile: {}", e.replace('\u{1b}', "")))
}

fn mem_check(p: &golda::ast::CompiledProgram, args: &[i64], want_code: i64, label: &str) {
    let got = mem_execute(p, args, Limits::default())
        .unwrap_or_else(|e| panic!("{label} memory execute: {e:?}"));
    assert_eq!(got.return_code, want_code, "{label} memory_oracle");
}

fn run_scalar_engines() {
    let scalar_src = format!("{SCALAR_KERNELS}{SCALAR_MAIN}");
    let p = golda::compile_to_sir_with_tier(&scalar_src, OptTier::O0)
        .unwrap_or_else(|e| panic!("scalar program compile failed: {}", e.replace('\u{1b}', "")));
    let vm = PreparedProgram::new(&p).expect("prepare scalar vm");
    let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay scalar vm");
    let mut sc_vm = Scratch::default();
    let mut sc_replay = Scratch::default();
    let mut check = |name: &str, args: &[Value], want: Value, ctx: &str| {
        let mut fuel = 2_000_000usize;
        assert_eq!(evaluate(&p, name, args, &mut fuel), Ok(want.clone()), "reference {name} {ctx}");
        let mut f2 = 2_000_000usize;
        assert_eq!(vm.execute(name, args, &mut f2, &mut sc_vm), Ok(want.clone()), "vm {name} {ctx}");
        let mut f3 = 2_000_000usize;
        assert_eq!(replay_vm.execute(name, args, &mut f3, &mut sc_replay), Ok(want), "replay {name} {ctx}");
    };
    let pairs: Vec<(u64, u64)> = GRID.iter().flat_map(|&a| GRID.iter().map(move |&b| (a, b))).collect();
    let iv = |v: u64| Value::Int(v as i64);

    // Binary u64 kernels over the 256-pair grid (ref/vm/replay == spec).
    let bin: Vec<(&str, fn(u64, u64) -> u64)> = vec![
        ("k_add", u64::wrapping_add),
        ("k_sub", u64::wrapping_sub),
        ("k_mul", u64::wrapping_mul),
        ("k_and", |a, b| a & b),
        ("k_or", |a, b| a | b),
        ("k_xor", |a, b| a ^ b),
    ];
    for (name, op) in &bin {
        for &(a, b) in &pairs {
            check(name, &[iv(a), iv(b)], iv(op(a, b)), &format!("a={a:#x} b={b:#x}"));
        }
        // memory etalon cross-check via main(a,b) wrapper.
        let wrap = format!("(a: u64, b: u64) -> int {{ return @int_cast(int, {name}(a, b)) }}");
        let mp = mem_program(SCALAR_KERNELS, &wrap, name);
        for &(a, b) in &pairs {
            mem_check(&mp, &[a as i64, b as i64], op(a, b) as i64, name);
        }
    }
    // Unary u64 kernels over the grid values.
    for &a in &GRID {
        check("k_id", &[iv(a)], iv(a), &format!("a={a:#x}"));
        check("k_not", &[iv(a)], iv(!a), &format!("a={a:#x}"));
        check("k_cast_to_int", &[iv(a)], Value::Int(a as i64), &format!("a={a:#x}"));
    }
    // Bool kernels: eq (bits), lt_raw (documented signed), flip_lt (unsigned).
    let boolk: Vec<(&str, fn(u64, u64) -> bool)> = vec![
        ("k_eq", |a, b| a == b),
        ("k_lt_raw", |a, b| (a as i64) < (b as i64)),
        ("k_flip_lt", |a, b| a < b),
    ];
    for (name, op) in &boolk {
        for &(a, b) in &pairs {
            check(name, &[iv(a), iv(b)], Value::Bool(op(a, b)), &format!("a={a:#x} b={b:#x}"));
        }
        let wrap = format!("(a: u64, b: u64) -> int {{ if {name}(a, b) {{ return 1 }} return 0 }}");
        let mp = mem_program(SCALAR_KERNELS, &wrap, name);
        for &(a, b) in &pairs {
            mem_check(&mp, &[a as i64, b as i64], op(a, b) as i64, name);
        }
    }
    // int_cast / umul_hi64 carriers over the grid.
    for &(a, b) in &pairs {
        let hi = (((a as u128) * (b as u128)) >> 64) as u64;
        check("k_umulhi", &[iv(a), iv(b)], Value::Int(hi as i64), &format!("a={a:#x} b={b:#x}"));
        check("k_widehi", &[iv(a), iv(b)], iv(hi), &format!("a={a:#x} b={b:#x}"));
        check("k_cfi", &[Value::Int(a as i64), Value::Int(b as i64)], iv(a.wrapping_add(b)), &format!("a={a:#x} b={b:#x}"));
    }
    // shr63 family + carry/borrow/overflow compositions (doc rows).
    for &a in &GRID {
        let shr = ((a as i64) >> 63) as u64;
        check("k_shr63", &[iv(a)], iv(shr), &format!("a={a:#x}"));
        check("k_shr63_eq1", &[iv(a)], Value::Bool(shr == 1), &format!("a={a:#x}"));
        check("k_shr63_and1", &[iv(a)], iv(shr & 1), &format!("a={a:#x}"));
    }
    for &(a, b) in &pairs {
        let s = a.wrapping_add(b);
        let carry = s < a;
        check("k_add_carry", &[iv(a), iv(b)], Value::Bool(carry), &format!("a={a:#x} b={b:#x}"));
        let hi = (((a as u128) * (b as u128)) >> 64) as u64;
        check("k_mul_ovf", &[iv(a), iv(b)], Value::Bool(hi != 0), &format!("a={a:#x} b={b:#x}"));
        check("k_mul_via_int", &[iv(a), iv(b)], iv(a.wrapping_mul(b)), &format!("a={a:#x} b={b:#x}"));
    }
    // Narrow u8 kernels, in-range arguments only (compilable forms).
    let small: [u64; 5] = [0, 1, 127, 200, 255];
    for &a in &small {
        check("k_id_u8", &[iv(a)], iv(a), &format!("a={a}"));
        for &b in &small {
            check("k_add_u8", &[iv(a), iv(b)], iv((a + b) & 0xFF), &format!("a={a} b={b}"));
        }
    }
    let mp_u8 = mem_program(SCALAR_KERNELS, "(a: u8, b: u8) -> int { return @int_cast(int, k_add_u8(a, b)) }", "k_add_u8");
    mem_check(&mp_u8, &[200, 100], 44, "k_add_u8");
    // Array param/return boundaries.
    for &(a, b) in &pairs {
        check("k_arr_sum", &[Value::Array(vec![iv(a), iv(b)])], iv(a.wrapping_add(b)), &format!("a={a:#x} b={b:#x}"));
    }
    // Array RETURN of BitInt is compile-blocked by the SIR storage-layout
    // contract (measured E0901), before any engine sees it; pin the
    // diagnostic instead of an engine outcome.
    let arr_ret_src = "fn k_arr_mk(a: u64) -> [u64; 2] { return [a, a] }\nfn main() { println(k_arr_mk((0x0))[0]) }\n";
    let arr_err = golda::compile_to_sir_with_tier(arr_ret_src, OptTier::O0)
        .err()
        .expect("array-of-u64 return must be compile-blocked (measured E0901)");
    assert!(arr_err.replace('\u{1b}', "").contains("E0901"), "array return diagnostic: {arr_err}");
    // Passing an array literal into a [u64; 2] parameter hits the same
    // SIR storage-layout contract in a main wrapper (measured E0901), so
    // the memory cross-check for k_arr_sum is compile-blocked; ref/vm/
    // replay above cover the spec on the full grid.
    let arr_call_src = format!("{SCALAR_KERNELS}\nfn main(a: u64, b: u64) -> int {{ return @int_cast(int, k_arr_sum([a, b])) }}\n");
    let arr_call_err = golda::compile_to_sir_with_tier(&arr_call_src, OptTier::O0)
        .err()
        .expect("array-literal arg into [u64; 2] param must be compile-blocked (measured E0901)");
    assert!(arr_call_err.replace('\u{1b}', "").contains("E0901"), "array param diagnostic: {arr_call_err}");
    // Internal-only BitInt regression pins (worked before this slice;
    // boundary unchanged, values must stay spec).
    for &a in &[0i64, 1, -1, 200, i64::MIN, i64::MAX] {
        check("k_internal", &[Value::Int(a)], Value::Int((a as u64).wrapping_add(1) as i64), &format!("a={a}"));
        check("k_internal_u8", &[Value::Int(a)], Value::Int(((a as u64) & 0xFF) as i64), &format!("a={a}"));
    }
    // Boundary edge pins (validate-only): non-Int into BitInt -> Type; arity.
    let mut fuel = 2_000_000usize;
    assert_eq!(evaluate(&p, "k_add", &[Value::Bool(true), iv(1)], &mut fuel), Err(EvalError::Type), "reference BitInt param Bool -> Type");
    let mut f2 = 2_000_000usize;
    assert_eq!(vm.execute("k_add", &[Value::Bool(true), iv(1)], &mut f2, &mut Scratch::default()), Err(EvalError::Type), "vm BitInt param Bool -> Type");
    let mut fuel3 = 2_000_000usize;
    assert_eq!(evaluate(&p, "k_add", &[iv(1)], &mut fuel3), Err(EvalError::Arity), "reference BitInt arity");
    let mut f4 = 2_000_000usize;
    assert_eq!(vm.execute("k_add", &[iv(1)], &mut f4, &mut Scratch::default()), Err(EvalError::Arity), "vm BitInt arity");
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
    // Struct-return slice: the nine literal receipt entries are exact on
    // reference_eval / oracle_vm / replay (SRET field materialization).
    // Expectations are the Rust spec (checked/wrapping u128/i128) for the
    // literal calls in pin_program(); the full receipt grid over tuples()
    // is pinned in engine_receipt_pins below.
    let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay pin vm");
    let pin_cases: [(&str, Value); 9] = [
        ("pin_add", Value::Bool(u64::MAX.checked_add(1).is_some())),
        ("pin_sub", Value::Bool(0u64.checked_sub(1).is_some())),
        ("pin_mul", Value::Bool(0x1_0000_0000u64.checked_mul(0x1_0000_0000).is_some())),
        ("pin_wide_hi", Value::Int((((u64::MAX as u128) * (u64::MAX as u128)) >> 64) as u64 as i64)),
        ("pin_wide_add", Value::Bool((((u64::MAX as u128) << 64) | (u64::MAX as u128)).checked_add(1).is_some())),
        ("pin_div_u64", Value::Bool(3u64 != 0)),
        ("pin_mod_u64", Value::Int((u64::MAX % 3) as i64)),
        ("pin_wide_mul_i64", Value::Int(((((-1i128) * (-1i128)) >> 64) as i64))),
        ("pin_wide_add_i128", Value::Bool(((((i64::MAX as i128) << 64) + (u64::MAX as i128)).checked_add(1)).is_some())),
    ];
    for (name, want) in pin_cases {
        let mut fuel = 8_000_000usize;
        assert_eq!(evaluate(&pin, name, &[], &mut fuel), Ok(want.clone()), "reference_eval {name}");
        let mut fuel2 = 8_000_000usize;
        let mut sc = Scratch::default();
        assert_eq!(vm.execute(name, &[], &mut fuel2, &mut sc), Ok(want.clone()), "oracle_vm {name}");
        let mut fuel3 = 8_000_000usize;
        let mut sc3 = Scratch::default();
        assert_eq!(replay_vm.execute(name, &[], &mut fuel3, &mut sc3), Ok(want), "replay {name}");
    }
    run_scalar_engines();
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

// Struct-return slice (Agent 4): the same 20 receipt fields as
// memory_pins, but through reference_eval / oracle_vm / replay entry
// points with scalar args. Wrappers are plain fns (not main) returning
// the read field; expectations are the identical Rust spec closures and
// the identical tuples() grid as memory_pins (ok=256 per field measured
// on memory_oracle). Remaining measured gap: direct entry invocation of
// a struct-returning function (hidden __sret param -> Arity), pinned at
// the end of run().
mod engine_receipt_pins {
    use super::GRID;
    use golda::oracle_vm::{PreparedProgram, Scratch};
    use golda::reference_eval::{evaluate, EvalError, Value};

    const CORE: &str = super::CORE;

    fn tuples() -> Vec<[u64; 4]> {
        let mut out = Vec::new();
        for i in 0..16 { for j in 0..16 {
            out.push([GRID[i], GRID[(3 * i + 1) % 16], GRID[j], GRID[(5 * j + 2) % 16]]);
        }}
        out
    }

    type Spec = fn([u64; 4]) -> u64;
    struct Prog { name: &'static str, params: &'static str, ret: &'static str, body: &'static str, spec: Spec }
    fn s(x: u64) -> i64 { x as i64 }

    pub const PROGS: &[Prog] = &[
        Prog { name: "add_ok", params: "a: u64, b: u64", ret: "bool", body: "let r = chk_add_u64(a, b)\n    return r.ok", spec: |t| t[0].checked_add(t[2]).is_some() as u64 },
        Prog { name: "add_val", params: "a: u64, b: u64", ret: "u64", body: "let r = chk_add_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_add(t[2]) },
        Prog { name: "sub_ok", params: "a: u64, b: u64", ret: "bool", body: "let r = chk_sub_u64(a, b)\n    return r.ok", spec: |t| (t[0] >= t[2]) as u64 },
        Prog { name: "sub_val", params: "a: u64, b: u64", ret: "u64", body: "let r = chk_sub_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_sub(t[2]) },
        Prog { name: "mul_ok", params: "a: u64, b: u64", ret: "bool", body: "let r = chk_mul_u64(a, b)\n    return r.ok", spec: |t| t[0].checked_mul(t[2]).is_some() as u64 },
        Prog { name: "mul_val", params: "a: u64, b: u64", ret: "u64", body: "let r = chk_mul_u64(a, b)\n    return r.value", spec: |t| t[0].wrapping_mul(t[2]) },
        Prog { name: "div_ok", params: "a: u64, b: u64", ret: "bool", body: "let r = chk_div_u64(a, b)\n    return r.ok", spec: |t| (t[2] != 0) as u64 },
        Prog { name: "div_val", params: "a: u64, b: u64", ret: "u64", body: "let r = chk_div_u64(a, b)\n    return r.value", spec: |t| if t[2] == 0 { 0 } else { t[0] / t[2] } },
        Prog { name: "mod_ok", params: "a: u64, b: u64", ret: "bool", body: "let r = chk_mod_u64(a, b)\n    return r.ok", spec: |t| (t[2] != 0) as u64 },
        Prog { name: "mod_val", params: "a: u64, b: u64", ret: "u64", body: "let r = chk_mod_u64(a, b)\n    return r.value", spec: |t| if t[2] == 0 { 0 } else { t[0] % t[2] } },
        Prog { name: "wmul_u_hi", params: "a: u64, b: u64", ret: "u64", body: "let w = wide_mul_u64(a, b)\n    return w.hi", spec: |t| (((t[0] as u128) * (t[2] as u128)) >> 64) as u64 },
        Prog { name: "wmul_u_lo", params: "a: u64, b: u64", ret: "u64", body: "let w = wide_mul_u64(a, b)\n    return w.lo", spec: |t| t[0].wrapping_mul(t[2]) },
        Prog { name: "wadd_u_ok", params: "ah: u64, al: u64, bh: u64, bl: u64", ret: "bool", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.ok", spec: |t| { let x = ((t[0] as u128) << 64) | t[1] as u128; let y = ((t[2] as u128) << 64) | t[3] as u128; x.checked_add(y).is_some() as u64 } },
        Prog { name: "wadd_u_hi", params: "ah: u64, al: u64, bh: u64, bl: u64", ret: "u64", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.hi", spec: |t| { let x = ((t[0] as u128) << 64) | t[1] as u128; let y = ((t[2] as u128) << 64) | t[3] as u128; (x.wrapping_add(y) >> 64) as u64 } },
        Prog { name: "wadd_u_lo", params: "ah: u64, al: u64, bh: u64, bl: u64", ret: "u64", body: "let w = wide_add_u128(ah, al, bh, bl)\n    return w.lo", spec: |t| t[1].wrapping_add(t[3]) },
        Prog { name: "wmul_i_hi", params: "a: int, b: int", ret: "int", body: "let w = wide_mul_i64(a, b)\n    return w.hi", spec: |t| (((s(t[0]) as i128) * (s(t[2]) as i128)) >> 64) as i64 as u64 },
        Prog { name: "wmul_i_lo", params: "a: int, b: int", ret: "u64", body: "let w = wide_mul_i64(a, b)\n    return w.lo", spec: |t| (((s(t[0]) as i128) * (s(t[2]) as i128)) as u64) },
        Prog { name: "wadd_i_ok", params: "ah: int, al: u64, bh: int, bl: u64", ret: "bool", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.ok", spec: |t| { let x = ((s(t[0]) as i128) << 64) + t[1] as i128; let y = ((s(t[2]) as i128) << 64) + t[3] as i128; x.checked_add(y).is_some() as u64 } },
        Prog { name: "wadd_i_hi", params: "ah: int, al: u64, bh: int, bl: u64", ret: "int", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.hi", spec: |t| { let x = ((s(t[0]) as i128) << 64) + t[1] as i128; let y = ((s(t[2]) as i128) << 64) + t[3] as i128; ((x.wrapping_add(y)) >> 64) as i64 as u64 } },
        Prog { name: "wadd_i_lo", params: "ah: int, al: u64, bh: int, bl: u64", ret: "u64", body: "let w = wide_add_i128(ah, al, bh, bl)\n    return w.lo", spec: |t| t[1].wrapping_add(t[3]) },
    ];

    fn zero_args(params: &str) -> String {
        params.split(',').map(|p| {
            let ty = p.split(':').nth(1).unwrap().trim();
            if ty == "u64" { "(0x0)" } else { "(0)" }
        }).collect::<Vec<_>>().join(", ")
    }

    pub fn run() {
        let mut src = String::from(CORE);
        let mut main_calls = String::new();
        for p in PROGS {
            src.push_str(&format!("fn g_{}({}) -> {} {{\n    {}\n}}\n", p.name, p.params, p.ret, p.body));
            main_calls.push_str(&format!("    println(g_{}({}))\n", p.name, zero_args(p.params)));
        }
        src.push_str(&format!("fn main() {{\n{main_calls}}}\n"));
        let prog = golda::compile_to_sir_with_tier(&src, golda::ast::OptTier::O0)
            .unwrap_or_else(|e| panic!("engine receipts compile: {}", e.replace('\u{1b}', "")));
        let vm = PreparedProgram::new(&prog).expect("prepare engine receipts vm");
        let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay engine receipts vm");
        let ts = tuples();
        for p in PROGS {
            let entry = format!("g_{}", p.name);
            let arity4 = p.params.matches(',').count() == 3;
            let (mut ok_ref, mut ok_vm, mut ok_replay) = (0usize, 0usize, 0usize);
            let mut first: Option<String> = None;
            for t in &ts {
                let args: Vec<Value> = if arity4 {
                    t.iter().map(|x| Value::Int(*x as i64)).collect()
                } else {
                    vec![Value::Int(t[0] as i64), Value::Int(t[2] as i64)]
                };
                let want_u = (p.spec)(*t);
                let want = if p.ret == "bool" { Value::Bool(want_u != 0) } else { Value::Int(want_u as i64) };
                let mut fuel = 8_000_000usize;
                match evaluate(&prog, &entry, &args, &mut fuel) {
                    Ok(v) if v == want => ok_ref += 1,
                    other => { if first.is_none() { first = Some(format!("ref {t:x?} got={other:?} want={want:?}")); } }
                }
                let mut fuel2 = 8_000_000usize;
                match vm.execute(&entry, &args, &mut fuel2, &mut Scratch::default()) {
                    Ok(v) if v == want => ok_vm += 1,
                    other => { if first.is_none() { first = Some(format!("vm {t:x?} got={other:?} want={want:?}")); } }
                }
                let mut fuel3 = 8_000_000usize;
                match replay_vm.execute(&entry, &args, &mut fuel3, &mut Scratch::default()) {
                    Ok(v) if v == want => ok_replay += 1,
                    other => { if first.is_none() { first = Some(format!("replay {t:x?} got={other:?} want={want:?}")); } }
                }
            }
            assert!(ok_ref == 256 && ok_vm == 256 && ok_replay == 256,
                "engine receipts {} ref={ok_ref} vm={ok_vm} replay={ok_replay} first={}", p.name, first.unwrap_or_else(|| "-".into()));
        }
        // Remaining measured gap: direct entry invocation of a
        // struct-returning function. Its SIR signature carries the
        // hidden __sret parameter, so a scalar-only argument list is an
        // arity mismatch on every engine (a direct entry call cannot
        // supply the caller-side SRET backing slot). Receipts are
        // always read by a caller, never entered directly.
        let gap_src = "struct GS { ok: bool, value: int }\nfn gentry(a: int) -> GS { return GS::{ok: true, value: a} }\nfn main() { let r = gentry(7); println(r.value) }\n";
        let gap = golda::compile_to_sir_with_tier(gap_src, golda::ast::OptTier::O0).expect("gap compile");
        let gap_vm = PreparedProgram::new(&gap).expect("gap vm");
        let gap_replay = PreparedProgram::from_bytes(&gap_vm.to_bytes()).expect("gap replay");
        let mut fuel = 2_000_000usize;
        assert_eq!(evaluate(&gap, "gentry", &[Value::Int(7)], &mut fuel), Err(EvalError::Arity), "reference entry struct-return");
        let mut fuel2 = 2_000_000usize;
        assert_eq!(gap_vm.execute("gentry", &[Value::Int(7)], &mut fuel2, &mut Scratch::default()), Err(EvalError::Arity), "oracle_vm entry struct-return");
        let mut fuel3 = 2_000_000usize;
        assert_eq!(gap_replay.execute("gentry", &[Value::Int(7)], &mut fuel3, &mut Scratch::default()), Err(EvalError::Arity), "replay entry struct-return");
    }
}

#[test]
fn r2_engine_receipts_match_spec_grid() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(engine_receipt_pins::run).expect("spawn").join().expect("engine receipt pins");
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

// R2 slice 6: 128/64 division receipts (chk_div128_u64, chk_div128_i64), native on
// every tier O0..O3, engine pins (struct return: Unsupported), memory_oracle exact.
// Expected: Rust u128/i128 reference. Not ok (divisor 0, signed -2^127 / -1): all fields 0.
mod div128 {
    use super::{lit, lit_i64, native_output, norm, GRID};
    use golda::ast::OptTier;
    use golda::memory_oracle::{self, Limits};
    use golda::oracle_vm::{PreparedProgram, Scratch};
    use golda::reference_eval::{evaluate, EvalError};

    const MIN: u64 = 0x8000_0000_0000_0000;
    const MAX: u64 = u64::MAX;

    // Edge tuples (hi, lo, d): zero dividend/divisor, d = 1, d = MAX (-1 signed), d = MIN,
    // hi-only dividends, -2^127 / -1 (overflow), -2^127 / MIN, and the largest positive dividend.
    const EDGES: &[(u64, u64, u64)] = &[
        (0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1), (0, 5, 1), (0, MAX, 1), (0, MAX, MAX), (0, 0, MAX),
        (0, MAX, 2), (0, MAX, MIN), (0, 1, MIN), (1, 0, MAX), (1, 0, MIN), (1, 0, 1),
        (MIN, 0, MAX), (MIN, 0, 1), (MIN, 0, MIN), (MIN, 0, 0), (MIN, 1, MAX), (MIN, MAX, MAX),
        (MAX, MAX, MAX), (MAX, MAX, 2), (MAX, MAX, MIN), (MAX, 0, 1), (MAX, 0, MAX),
        (0x7FFF_FFFF_FFFF_FFFF, MAX, MIN), (0x7FFF_FFFF_FFFF_FFFF, MAX, 0x7FFF_FFFF_FFFF_FFFF),
    ];

    // 8x8 (hi, lo) pairs from GRID (even indices), one divisor per pair from GRID, plus EDGES.
    pub fn tuples() -> Vec<(u64, u64, u64)> {
        let mut out = Vec::new();
        for i in (0..16).step_by(2) {
            for j in (0..16).step_by(2) {
                out.push((GRID[i], GRID[j], GRID[(i + 5 * j) % 16]));
            }
        }
        out.extend_from_slice(EDGES);
        out
    }

    // Word k: 0 = ok, 1 = qhi, 2 = qlo, 3 = r. Values are u64 bit patterns (signed fields as bits).
    pub fn exp_u(hi: u64, lo: u64, d: u64) -> [u64; 4] {
        if d == 0 {
            return [0, 0, 0, 0];
        }
        let a = ((hi as u128) << 64) | (lo as u128);
        let q = a / (d as u128);
        let r = a % (d as u128);
        [1, (q >> 64) as u64, q as u64, r as u64]
    }

    pub fn exp_i(hi: u64, lo: u64, d: u64) -> [u64; 4] {
        let a: i128 = (((hi as i64) as i128) << 64) + (lo as i128);
        let dd = (d as i64) as i128;
        if dd == 0 || (a == i128::MIN && dd == -1) {
            return [0, 0, 0, 0];
        }
        let q = a / dd;
        let r = a % dd;
        [1, ((q >> 64) as i64) as u64, q as u64, (r as i64) as u64]
    }

    fn word(k: usize, w: u64) -> String {
        if k == 0 {
            if w == 1 { "true".into() } else { "false".into() }
        } else {
            w.to_string()
        }
    }

    fn program() -> String {
        let mut src = String::from(super::CORE);
        let ts = tuples();
        for (n, (h, l, d)) in ts.iter().enumerate() {
            let mut f = format!("fn q_{n}() {{\n");
            f.push_str(&format!("    let u = chk_div128_u64({}, {}, {})\n", lit(*h), lit(*l), lit(*d)));
            f.push_str("    println(u.ok)\n    println(u.qhi)\n    println(u.qlo)\n    println(u.r)\n");
            f.push_str(&format!("    let s = chk_div128_i64({}, {}, {})\n", lit_i64(*h), lit(*l), lit_i64(*d)));
            f.push_str("    println(s.ok)\n    println(s.qhi)\n    println(s.qlo)\n    println(s.r)\n");
            f.push_str("}\n");
            src.push_str(&f);
        }
        src.push_str("fn main() {\n");
        for n in 0..ts.len() {
            src.push_str(&format!("    q_{n}()\n"));
        }
        src.push_str("}\n");
        src
    }

    fn check_native(lines: &[String], tag: &str) {
        let ts = tuples();
        assert_eq!(lines.len(), ts.len() * 8, "{tag}: line count");
        for (n, (h, l, d)) in ts.iter().enumerate() {
            let u = exp_u(*h, *l, *d);
            let s = exp_i(*h, *l, *d);
            for k in 0..4 {
                let got = norm(&lines[n * 8 + k]);
                assert_eq!(got, word(k, u[k]), "{tag}: unsigned tuple {n} (hi={h:#x}, lo={l:#x}, d={d:#x}) field {k}");
                let got = norm(&lines[n * 8 + 4 + k]);
                assert_eq!(got, word(k, s[k]), "{tag}: signed tuple {n} (hi={h:#x}, lo={l:#x}, d={d:#x}) field {k}");
            }
        }
    }

    // One tier per call (separate #[test] fns so the four compiles run in parallel).
    pub fn run_native(tag: &str, tier: OptTier) {
        let src = program();
        let lines = native_output(&src, &format!("div128_{tag}"), tier);
        check_native(&lines, &format!("native_{}", tag.to_uppercase()));
    }

    // One program per pinned function: main calls exactly that function, so it is present in SIR
    // (an unreachable pin is MissingFunction, not a measurement of the engine gap).
    const PINS: &[(&str, &str, &str)] = &[
        ("pin_u_ok", "bool", "let q = chk_div128_u64((0x1), (0x0), (0x3))\n    return q.ok"),
        ("pin_u_r", "u64", "let q = chk_div128_u64((0x1), (0x0), (0x3))\n    return q.r"),
        ("pin_i_r", "int", "let q = chk_div128_i64((-1), (0x0), (0x7))\n    return q.r"),
    ];

    fn pin_src(name: &str, ret: &str, body: &str) -> String {
        let mut src = String::from(super::CORE);
        src.push_str(&format!("fn {name}() -> {ret} {{\n    {body}\n}}\n"));
        src.push_str(&format!("fn main() {{\n    println({name}())\n}}\n"));
        src
    }

    // Struct-return receipts (and their u64/int projections) in reference_eval / oracle_vm:
    // measured Unsupported for every pin. Support is owned by A4 and is not lifted here.
    pub fn run_engine_pins() {
        for (name, ret, body) in PINS {
            let pin = golda::compile_to_sir_with_tier(&pin_src(name, ret, body), OptTier::O0)
                .unwrap_or_else(|e| panic!("div128 pin {name} compile failed: {}", e.replace('\u{1b}', "")));
            let vm = PreparedProgram::new(&pin).expect("prepare oracle_vm");
            let mut fuel = 2_000_000usize;
            let r = evaluate(&pin, name, &[], &mut fuel);
            let mut fuel2 = 2_000_000usize;
            let mut sc = Scratch::default();
            let v = vm.execute(name, &[], &mut fuel2, &mut sc);
            // Measured (slice 6 diag, PR #305): all three are Unsupported in both engines.
            assert_eq!(r, Err(EvalError::Unsupported), "reference_eval {name}");
            assert_eq!(v, Err(EvalError::Unsupported), "oracle_vm {name}");
        }
    }

    pub fn run_memory(want_signed: bool) {
        let ts = tuples();
        // (label, params, return type, body, signed, field index)
        let progs: [(&str, &str, &str, &str, bool, usize); 8] = [
            ("u_ok", "hi: u64, lo: u64, d: u64", "bool", "let q = chk_div128_u64(hi, lo, d)\n    return q.ok", false, 0),
            ("u_qhi", "hi: u64, lo: u64, d: u64", "u64", "let q = chk_div128_u64(hi, lo, d)\n    return q.qhi", false, 1),
            ("u_qlo", "hi: u64, lo: u64, d: u64", "u64", "let q = chk_div128_u64(hi, lo, d)\n    return q.qlo", false, 2),
            ("u_r", "hi: u64, lo: u64, d: u64", "u64", "let q = chk_div128_u64(hi, lo, d)\n    return q.r", false, 3),
            ("i_ok", "hi: int, lo: u64, d: int", "bool", "let q = chk_div128_i64(hi, lo, d)\n    return q.ok", true, 0),
            ("i_qhi", "hi: int, lo: u64, d: int", "int", "let q = chk_div128_i64(hi, lo, d)\n    return q.qhi", true, 1),
            ("i_qlo", "hi: int, lo: u64, d: int", "u64", "let q = chk_div128_i64(hi, lo, d)\n    return q.qlo", true, 2),
            ("i_r", "hi: int, lo: u64, d: int", "int", "let q = chk_div128_i64(hi, lo, d)\n    return q.r", true, 3),
        ];
        for (label, params, ret, body, signed, idx) in progs {
            if signed != want_signed {
                continue;
            }
            let src = format!("{}fn main({params}) -> {ret} {{\n    {body}\n}}\n", super::CORE);
            let prog = golda::compile_to_sir_with_tier(&src, OptTier::O0)
                .unwrap_or_else(|e| panic!("memory_oracle {label} compile: {}", e.replace('\u{1b}', "")));
            let (mut ok, mut mism, mut unsup, mut other) = (0usize, 0usize, 0usize, 0usize);
            let mut first: Option<String> = None;
            for (h, l, d) in &ts {
                let w = if signed { exp_i(*h, *l, *d)[idx] } else { exp_u(*h, *l, *d)[idx] };
                let args = vec![*h as i64, *l as i64, *d as i64];
                match memory_oracle::execute(&prog, &args, Limits::default()) {
                    Ok(e) => {
                        if (e.return_code as u64) == w {
                            ok += 1;
                        } else {
                            mism += 1;
                            if first.is_none() {
                                first = Some(format!("hi={h:#x} lo={l:#x} d={d:#x} got={:#x} want={w:#x}", e.return_code as u64));
                            }
                        }
                    }
                    Err(e) => {
                        let msg = format!("{e:?}");
                        if msg.contains("Unsupported") {
                            unsup += 1;
                        } else {
                            other += 1;
                        }
                        if first.is_none() {
                            first = Some(format!("hi={h:#x} lo={l:#x} d={d:#x} err={}", msg.chars().take(120).collect::<String>()));
                        }
                    }
                }
            }
            assert!(
                ok == ts.len() && mism == 0 && unsup == 0 && other == 0,
                "memory_oracle {label}: ok={ok} mismatch={mism} unsupported={unsup} other={other} first={}",
                first.unwrap_or_else(|| "-".into())
            );
        }
    }
}

#[test]
fn r2_div128_native_o0_matches_rust_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_native("o0", OptTier::O0)).expect("spawn").join().expect("div128 o0");
}

#[test]
fn r2_div128_native_o1_matches_rust_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_native("o1", OptTier::O1)).expect("spawn").join().expect("div128 o1");
}

#[test]
fn r2_div128_native_o2_matches_rust_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_native("o2", OptTier::O2)).expect("spawn").join().expect("div128 o2");
}

#[test]
fn r2_div128_native_o3_matches_rust_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_native("o3", OptTier::O3)).expect("spawn").join().expect("div128 o3");
}

#[test]
fn r2_div128_engine_pins_unsupported_struct_return() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(div128::run_engine_pins).expect("spawn").join().expect("div128 pins");
}

#[test]
fn r2_div128_memory_oracle_unsigned_matches_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_memory(false)).expect("spawn").join().expect("div128 mem u");
}

#[test]
fn r2_div128_memory_oracle_signed_matches_spec() {
    std::thread::Builder::new().stack_size(16 << 20).spawn(|| div128::run_memory(true)).expect("spawn").join().expect("div128 mem i");
}
