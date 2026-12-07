//! Golda v0.6.0 True Register Machine IR (`LIR`), Machine LICM Constant Hoister,
//! Direct SIB `LEA` Encoder & Native `x86_64` Disassembler (`src/lir_x86_64.rs`).
//!
//! Eliminates accumulator (`rax`) ping-pong and loop-internal `movabs` reloads by:
//! 1. **Machine LICM (`collect_loop_hoistable_imm64`)**: scans `ForRange` and `While` loop bodies
//!    for 64-bit immediates (including synthesized Granlund–Montgomery magic division multipliers
//!    like `0x6666666666666667` for `/ 10` and 64-bit hash/PRNG constants like `0x9e3779b97f4a7c15`)
//!    and hoists them into free physical GPRs (`r8, r9, rsi, rdi, rbx, r12..r15`) in the loop preheader.
//! 2. **1-Instruction SIB `LEA` Synthesis (`encode_sib_lea_regs`)**: encodes arbitrary
//!    `dst = base_reg + idx_reg * scale + disp` directly from physical registers in a single `x86_64`
//!    instruction (`0` `mov rax` / `mov rcx` setup instructions).
//! 3. **Zero-Dependency `x86_64` Disassembler (`disassemble_x86_64_slice`)**: decodes real emitted
//!    machine code bytes per symbol for `golda disasm` inspection.

use crate::ast::{BinOp, SirCfgTerm, SirExpr, SirStmt};
use crate::superopt::magic_unsigned_i64;

/// Collects distinct 64-bit immediates (`!i32::try_from(v).is_ok()`) used inside `stmts`
/// (in order of frequency / appearance) that benefit from Machine LICM register hoisting!
pub fn collect_loop_hoistable_imm64(stmts: &[SirStmt]) -> Vec<i64> {
    let mut counts: Vec<(i64, usize)> = Vec::new();
    for st in stmts {
        scan_stmt_imm64(st, &mut counts);
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    counts.into_iter().map(|(v, _)| v).collect()
}

fn record_imm64(v: i64, counts: &mut Vec<(i64, usize)>) {
    if i32::try_from(v).is_ok() {
        return;
    }
    if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == v) {
        entry.1 += 1;
    } else {
        counts.push((v, 1));
    }
}

fn scan_stmt_imm64(st: &SirStmt, counts: &mut Vec<(i64, usize)>) {
    match st {
        SirStmt::Let { init, .. }
        | SirStmt::Assign { val: init, .. }
        | SirStmt::Expr(init)
        | SirStmt::Return(Some(init)) => scan_expr_imm64(init, counts),
        SirStmt::IndexAssign { idx, val, .. } => {
            scan_expr_imm64(idx, counts);
            scan_expr_imm64(val, counts);
        }
        SirStmt::FieldAssign { val, .. } => scan_expr_imm64(val, counts),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            scan_expr_imm64(cond, counts);
            for s in then_body {
                scan_stmt_imm64(s, counts);
            }
            for s in else_body {
                scan_stmt_imm64(s, counts);
            }
        }
        SirStmt::ForRange {
            start, end, body, ..
        } => {
            scan_expr_imm64(start, counts);
            scan_expr_imm64(end, counts);
            for s in body {
                scan_stmt_imm64(s, counts);
            }
        }
        SirStmt::While { cond, body } => {
            scan_expr_imm64(cond, counts);
            for s in body {
                scan_stmt_imm64(s, counts);
            }
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            scan_expr_imm64(scrut, counts);
            for (_, cb) in cases {
                for s in cb {
                    scan_stmt_imm64(s, counts);
                }
            }
            for s in default_body {
                scan_stmt_imm64(s, counts);
            }
        }
        SirStmt::CfgGraph { blocks, .. } => {
            for b in blocks {
                for s in &b.stmts {
                    scan_stmt_imm64(s, counts);
                }
                match &b.term {
                    SirCfgTerm::Branch { cond, .. } => scan_expr_imm64(cond, counts),
                    SirCfgTerm::Return(Some(e)) => scan_expr_imm64(e, counts),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn scan_expr_imm64(e: &SirExpr, counts: &mut Vec<(i64, usize)>) {
    match e {
        SirExpr::Int(v) => record_imm64(*v, counts),
        SirExpr::Binary { op, lhs, rhs, .. } => {
            // Check signed constant division `lhs / d` -> Granlund–Montgomery magic multiplier!
            if matches!(op, BinOp::Div | BinOp::Rem) {
                if let SirExpr::Int(d) = rhs.as_ref() {
                    let ad = d.unsigned_abs();
                    if *d >= 2 && !ad.is_power_of_two() {
                        // Hoist the *unsigned* magic multiplier (what the unsigned codegen path uses).
                        if let Some((magic_m, _)) = magic_unsigned_i64(*d) {
                            record_imm64(magic_m as i64, counts);
                        }
                    }
                }
            }
            scan_expr_imm64(lhs, counts);
            scan_expr_imm64(rhs, counts);
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::Index { idx: a, .. } => scan_expr_imm64(a, counts),
        SirExpr::Rotl(a, b)
        | SirExpr::Rotr(a, b)
        | SirExpr::AndNot(a, b)
        | SirExpr::Min(a, b)
        | SirExpr::Max(a, b)
        | SirExpr::FloatBin { lhs: a, rhs: b, .. } => {
            scan_expr_imm64(a, counts);
            scan_expr_imm64(b, counts);
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            scan_expr_imm64(a, counts);
            scan_expr_imm64(b, counts);
            scan_expr_imm64(c, counts);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                scan_expr_imm64(b, counts);
            }
            scan_expr_imm64(index, counts);
        }
        SirExpr::StdCall { args, .. } | SirExpr::Call { args, .. } => {
            for a in args {
                scan_expr_imm64(a, counts);
            }
        }
        _ => {}
    }
}

/// Encodes a 1-instruction 64-bit `lea dst_reg, [base_reg + idx_reg * scale + disp]`!
/// - `dst`: `(rex_r_bit: 0|1, low3: 0..7)` (e.g. `rax = (0, 0)`, `r10 = (1, 2)`, `r11 = (1, 3)`)
/// - `base`: `Option<(rex_b_bit: 0|1, low3: 0..7)>` (`low3 != 4`, i.e., not `rsp`/`r12`? `r12` IS supported via SIB `0x24`!)
/// - `idx`: `(rex_x_bit: 0|1, low3: 0..7)` (`idx` must NOT be `rsp`, i.e., `!(rex_x == 0 && low3 == 4)`)
pub fn encode_sib_lea_regs(
    dst: (u8, u8),
    base: Option<(u8, u8)>,
    idx: (u8, u8),
    scale: u8,
    disp: i32,
    out: &mut Vec<u8>,
) -> bool {
    // `rsp` `(0, 4)` cannot be a SIB index register in x86_64 (`r12` `(1, 4)` CAN be!)
    if idx == (0, 4) {
        return false;
    }
    let ss: u8 = match scale {
        1 => 0,
        2 => 1,
        4 => 2,
        8 => 3,
        _ => return false,
    };

    let (dst_ext, dst_low3) = dst;
    let (idx_ext, idx_low3) = idx;

    match base {
        None => {
            // `lea dst, [idx * scale + disp32]` -> Mod=00, RM=100 (SIB), SIB base=101 (no base + disp32)
            let rex = 0x48 | (dst_ext << 2) | (idx_ext << 1);
            let modrm = (dst_low3 << 3) | 0x04;
            let sib = (ss << 6) | (idx_low3 << 3) | 0x05;
            out.extend_from_slice(&[rex, 0x8D, modrm, sib]);
            out.extend_from_slice(&disp.to_le_bytes());
            true
        }
        Some((base_ext, base_low3)) => {
            let rex = 0x48 | (dst_ext << 2) | (idx_ext << 1) | base_ext;
            // Note: `base_low3 == 5` (`rbp`/`r13`) with Mod=00 means `[idx*S + disp32]` (no base!),
            // so for `disp == 0 && base_low3 == 5` we MUST use Mod=01 with `disp8 = 0`!
            if disp == 0 && base_low3 != 5 {
                let modrm = (dst_low3 << 3) | 0x04;
                let sib = (ss << 6) | (idx_low3 << 3) | base_low3;
                out.extend_from_slice(&[rex, 0x8D, modrm, sib]);
            } else if (-128..=127).contains(&disp) {
                let modrm = 0x40 | (dst_low3 << 3) | 0x04;
                let sib = (ss << 6) | (idx_low3 << 3) | base_low3;
                out.extend_from_slice(&[rex, 0x8D, modrm, sib, disp as u8]);
            } else {
                let modrm = 0x80 | (dst_low3 << 3) | 0x04;
                let sib = (ss << 6) | (idx_low3 << 3) | base_low3;
                out.extend_from_slice(&[rex, 0x8D, modrm, sib]);
                out.extend_from_slice(&disp.to_le_bytes());
            }
            true
        }
    }
}

// ==================== NATIVE x86_64 MACHINE DISASSEMBLER (`golda disasm`) ====================

const GPR64: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12",
    "r13", "r14", "r15",
];
const GPR32: [&str; 16] = [
    "eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "r8d", "r9d", "r10d", "r11d", "r12d",
    "r13d", "r14d", "r15d",
];
const JCC_NAMES: [&str; 16] = [
    "jo", "jno", "jb", "jae", "je", "jne", "jbe", "ja", "js", "jns", "jp", "jnp", "jl", "jge",
    "jle", "jg",
];
const CMOV_NAMES: [&str; 16] = [
    "cmovo", "cmovno", "cmovb", "cmovae", "cmove", "cmovne", "cmovbe", "cmova", "cmovs",
    "cmovns", "cmovp", "cmovnp", "cmovl", "cmovge", "cmovle", "cmovg",
];

/// Disassembles a slice of `x86_64` machine code at virtual address `base_vaddr`,
/// resolving `call`/`jcc`/`jmp` targets against `sym_map: &[(u64, &str)]`.
pub fn disassemble_x86_64_slice(
    bytes: &[u8],
    base_vaddr: u64,
    sym_map: &[(u64, &str)],
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut i = 0usize;
    // Trim trailing alignment `0x90` NOP padding at end of function
    let mut end = bytes.len();
    while end > 1 && bytes[end - 1] == 0x90 {
        end -= 1;
    }

    while i < end {
        let addr = base_vaddr + i as u64;
        let (len, text) = decode_one_x86_64(&bytes[i..end], addr, sym_map);
        let step = len.max(1).min(end - i);
        let mut hex = String::new();
        for &b in &bytes[i..i + step.min(8)] {
            hex.push_str(&format!("{b:02x} "));
        }
        lines.push(format!("  {addr:08x}:  {hex:<24} {text}"));
        i += step;
    }
    lines
}

fn resolve_sym(target: u64, sym_map: &[(u64, &str)]) -> String {
    if let Some((_, name)) = sym_map.iter().find(|(a, _)| *a == target) {
        format!("0x{target:x} <{name}>")
    } else {
        format!("0x{target:x}")
    }
}

fn decode_modrm_mem(
    b: &[u8],
    rex_r: u8,
    rex_x: u8,
    rex_b: u8,
    is_64: bool,
) -> (usize, usize, String) {
    if b.is_empty() {
        return (0, 0, "<?>".to_string());
    }
    let modrm = b[0];
    let md = modrm >> 6;
    let reg = (((modrm >> 3) & 7) | (rex_r << 3)) as usize;
    let rm_low = modrm & 7;
    let rm = (rm_low | (rex_b << 3)) as usize;

    if md == 3 {
        let rn = if is_64 { GPR64[rm] } else { GPR32[rm] };
        return (1, reg, rn.to_string());
    }

    let mut idx = 1usize;
    let base_expr = if rm_low == 4 {
        if idx >= b.len() {
            return (1, reg, "[sib?]".to_string());
        }
        let sib = b[idx];
        idx += 1;
        let scale = 1u8 << (sib >> 6);
        let s_idx_low = (sib >> 3) & 7;
        let s_base_low = sib & 7;
        let s_idx = (s_idx_low | (rex_x << 3)) as usize;
        let s_base = (s_base_low | (rex_b << 3)) as usize;
        let idx_part = if rex_x == 0 && s_idx_low == 4 {
            String::new()
        } else if scale == 1 {
            format!("+{}", GPR64[s_idx])
        } else {
            format!("+{}*{scale}", GPR64[s_idx])
        };
        if md == 0 && s_base_low == 5 {
            if idx + 4 <= b.len() {
                let d32 = i32::from_le_bytes([b[idx], b[idx + 1], b[idx + 2], b[idx + 3]]);
                idx += 4;
                let trimmed = idx_part.trim_start_matches('+');
                return (idx, reg, format!("[{trimmed}{d32:+}]"));
            }
            return (idx, reg, "[disp32]".to_string());
        }
        format!("{}{}", GPR64[s_base], idx_part)
    } else if md == 0 && rm_low == 5 {
        if idx + 4 <= b.len() {
            let d32 = i32::from_le_bytes([b[idx], b[idx + 1], b[idx + 2], b[idx + 3]]);
            idx += 4;
            return (idx, reg, format!("[rip{d32:+}]"));
        }
        return (idx, reg, "[rip]".to_string());
    } else {
        GPR64[rm].to_string()
    };

    match md {
        0 => (idx, reg, format!("[{base_expr}]")),
        1 => {
            if idx < b.len() {
                let d8 = b[idx] as i8;
                idx += 1;
                if d8 == 0 {
                    (idx, reg, format!("[{base_expr}]"))
                } else {
                    (idx, reg, format!("[{base_expr}{d8:+}]"))
                }
            } else {
                (idx, reg, format!("[{base_expr}]"))
            }
        }
        _ => {
            if idx + 4 <= b.len() {
                let d32 = i32::from_le_bytes([b[idx], b[idx + 1], b[idx + 2], b[idx + 3]]);
                idx += 4;
                if d32 == 0 {
                    (idx, reg, format!("[{base_expr}]"))
                } else {
                    (idx, reg, format!("[{base_expr}{d32:+}]"))
                }
            } else {
                (idx, reg, format!("[{base_expr}]"))
            }
        }
    }
}

fn decode_one_x86_64(b: &[u8], addr: u64, sym_map: &[(u64, &str)]) -> (usize, String) {
    if b.is_empty() {
        return (1, ".byte 0x00".to_string());
    }
    // Check AVX-512 EVEX (`0x62`)
    if b[0] == 0x62 && b.len() >= 6 {
        let op = b[4];
        return match op {
            0x6F => (
                if (b[5] >> 6) == 1 { 7 } else { 6 },
                "vmovdqu64 zmm, [mem]".to_string(),
            ),
            0x7F => (
                if (b[5] >> 6) == 1 { 7 } else { 6 },
                "vmovdqu64 [mem], zmm".to_string(),
            ),
            0xD4 => (6, "vpaddq zmm, zmm, zmm".to_string()),
            0x3B => (7, "vextracti64x4 ymm, zmm, imm8".to_string()),
            _ => (6, format!("evex.0x{op:02x}")),
        };
    }
    // Check 2-byte VEX (`0xC5`) and 3-byte VEX (`0xC4`)
    if b[0] == 0xC5 && b.len() >= 4 {
        let vvvv = ((!b[1]) >> 3) & 0x0F;
        let l = (b[1] >> 2) & 1;
        let op = b[2];
        let modrm = b[3];
        let reg = (modrm >> 3) & 7;
        let rm = modrm & 7;
        let vr = if l == 1 { "ymm" } else { "xmm" };
        let extra = if (modrm >> 6) == 3 {
            0
        } else if (modrm & 7) == 4 {
            1 + match modrm >> 6 {
                1 => 1,
                2 => 4,
                _ => 0,
            }
        } else {
            match modrm >> 6 {
                1 => 1,
                2 => 4,
                _ => 0,
            }
        };
        if op == 0x73 && b.len() >= 5 {
            return (5, format!("vpsrldq {vr}{vvvv}, {vr}{rm}, {}", b[4]));
        }
        let mnem = match op {
            0xD4 => "vpaddq",
            0xFE => "vpaddd",
            0xF9 => "vpsubq",
            0x6F | 0x7F => "vmovdqu",
            _ => "vex2",
        };
        return (4 + extra, format!("{mnem} {vr}{reg}, {vr}{vvvv}, {vr}{rm}"));
    }
    if b[0] == 0xC4 && b.len() >= 5 {
        let r_inv = (b[1] >> 7) & 1;
        let b_inv = (b[1] >> 5) & 1;
        let mmmmm = b[1] & 0x1F;
        let vvvv = ((!b[2]) >> 3) & 0x0F;
        let pp = b[2] & 3;
        let op = b[3];
        let modrm = b[4];
        let reg = (((modrm >> 3) & 7) | ((1 - r_inv) << 3)) as usize;
        let rm = ((modrm & 7) | ((1 - b_inv) << 3)) as usize;
        if mmmmm == 2 && pp == 3 && op == 0xF6 {
            return (
                5,
                format!(
                    "mulx {}, {}, {}",
                    GPR64[reg], GPR64[vvvv as usize], GPR64[rm]
                ),
            );
        }
        if mmmmm == 2 && op == 0xF7 {
            let mnem = match pp {
                1 => "shlx",
                2 => "sarx",
                3 => "shrx",
                _ => "bextr",
            };
            return (
                5,
                format!(
                    "{mnem} {}, {}, {}",
                    GPR64[reg], GPR64[rm], GPR64[vvvv as usize]
                ),
            );
        }
        if mmmmm == 2 && op == 0xF3 {
            let sub = (modrm >> 3) & 7;
            let mnem = match sub {
                1 => "blsr",
                2 => "blsmsk",
                3 => "blsi",
                _ => "bmi1",
            };
            return (5, format!("{mnem} {}, {}", GPR64[vvvv as usize], GPR64[rm]));
        }
        if mmmmm == 2 && op == 0xF2 {
            return (
                5,
                format!(
                    "andn {}, {}, {}",
                    GPR64[reg], GPR64[vvvv as usize], GPR64[rm]
                ),
            );
        }
        if mmmmm == 2 && (op == 0xB9 || op == 0xA9 || op == 0x99) {
            return (5, format!("vfmaddsd xmm{reg}, xmm{vvvv}, xmm{rm}"));
        }
        if mmmmm == 3 && op == 0x39 && b.len() >= 6 {
            return (6, format!("vextracti128 xmm{rm}, ymm{reg}, {}", b[5]));
        }
        if mmmmm == 1 && op == 0x7E {
            return (5, format!("vmovq {}, xmm{reg}", GPR64[rm]));
        }
    }

    // Standard prefixes (`F3`, `F2`, `66`, `F0` lock) + `REX` (`0x40..=0x4F`)
    let mut p = 0usize;
    let mut has_f3 = false;
    let mut has_f2 = false;
    let mut has_66 = false;
    let mut has_lock = false;
    while p < b.len() {
        match b[p] {
            0xF3 => has_f3 = true,
            0xF2 => has_f2 = true,
            0x66 => has_66 = true,
            0xF0 => has_lock = true,
            _ => break,
        }
        p += 1;
    }
    let mut rex = 0u8;
    if p < b.len() && (0x40..=0x4F).contains(&b[p]) {
        rex = b[p];
        p += 1;
    }
    if p >= b.len() {
        return (p, "prefix".to_string());
    }
    let rex_w = (rex >> 3) & 1;
    let rex_r = (rex >> 2) & 1;
    let rex_x = (rex >> 1) & 1;
    let rex_b = rex & 1;
    let is_64 = rex_w == 1;
    let rnames = if is_64 { &GPR64 } else { &GPR32 };
    let op = b[p];
    p += 1;

    if has_f3 && rex == 0 && op == 0x90 {
        return (p, "pause".to_string());
    }
    if has_f3 && op == 0xAB {
        return (p, if is_64 { "rep stosq" } else { "rep stosd" }.to_string());
    }
    if has_f3 && op == 0xAA {
        return (p, "rep stosb".to_string());
    }
    if has_f3 && op == 0xA5 {
        return (p, if is_64 { "rep movsq" } else { "rep movsd" }.to_string());
    }
    if has_f3 && op == 0xA4 {
        return (p, "rep movsb".to_string());
    }

    match op {
        0x90 => (p, "nop".to_string()),
        0xC3 => (p, "ret".to_string()),
        0xFC => (p, "cld".to_string()),
        0x99 => (p, if is_64 { "cqo" } else { "cdq" }.to_string()),
        0x50..=0x57 => {
            let r = ((op - 0x50) | (rex_b << 3)) as usize;
            (p, format!("push {}", GPR64[r]))
        }
        0x58..=0x5F => {
            let r = ((op - 0x58) | (rex_b << 3)) as usize;
            (p, format!("pop {}", GPR64[r]))
        }
        0xB8..=0xBF => {
            let r = ((op - 0xB8) | (rex_b << 3)) as usize;
            if is_64 && p + 8 <= b.len() {
                let imm = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
                (p + 8, format!("movabs {}, 0x{imm:x}", GPR64[r]))
            } else if p + 4 <= b.len() {
                let imm = u32::from_le_bytes(b[p..p + 4].try_into().unwrap());
                (p + 4, format!("mov {}, 0x{imm:x}", GPR32[r]))
            } else {
                (p, "mov imm".to_string())
            }
        }
        0x89 | 0x01 | 0x29 | 0x31 | 0x21 | 0x09 | 0x39 | 0x85 => {
            let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            let mnem = match op {
                0x89 => "mov",
                0x01 => "add",
                0x29 => "sub",
                0x31 => "xor",
                0x21 => "and",
                0x09 => "or",
                0x39 => "cmp",
                _ => "test",
            };
            let lock_p = if has_lock { "lock " } else { "" };
            (p + used, format!("{lock_p}{mnem} {rm_s}, {}", rnames[reg]))
        }
        0x8B | 0x8D | 0x03 | 0x2B | 0x33 | 0x23 | 0x0B | 0x3B => {
            let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            let mnem = match op {
                0x8B => "mov",
                0x8D => "lea",
                0x03 => "add",
                0x2B => "sub",
                0x33 => "xor",
                0x23 => "and",
                0x0B => "or",
                _ => "cmp",
            };
            (p + used, format!("{mnem} {}, {rm_s}", rnames[reg]))
        }
        0x83 if p + 2 <= b.len() => {
            let sub = (b[p] >> 3) & 7;
            let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            if p + used < b.len() {
                let imm = b[p + used] as i8;
                let mnem = match sub {
                    0 => "add",
                    1 => "or",
                    4 => "and",
                    5 => "sub",
                    6 => "xor",
                    7 => "cmp",
                    _ => "alu8",
                };
                return (p + used + 1, format!("{mnem} {rm_s}, {imm}"));
            }
            (p + used, "alu8".to_string())
        }
        0x81 if p + 5 <= b.len() => {
            let sub = (b[p] >> 3) & 7;
            let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            if p + used + 4 <= b.len() {
                let imm = i32::from_le_bytes(b[p + used..p + used + 4].try_into().unwrap());
                let mnem = match sub {
                    0 => "add",
                    1 => "or",
                    4 => "and",
                    5 => "sub",
                    6 => "xor",
                    7 => "cmp",
                    _ => "alu32",
                };
                return (p + used + 4, format!("{mnem} {rm_s}, 0x{imm:x}"));
            }
            (p + used, "alu32".to_string())
        }
        0x25 | 0x3D | 0x05 | 0x2D | 0x35 if p + 4 <= b.len() => {
            let imm = i32::from_le_bytes(b[p..p + 4].try_into().unwrap());
            let mnem = match op {
                0x25 => "and",
                0x3D => "cmp",
                0x05 => "add",
                0x2D => "sub",
                _ => "xor",
            };
            let dst = if is_64 { "rax" } else { "eax" };
            (p + 4, format!("{mnem} {dst}, 0x{imm:x}"))
        }
        0xC1 if p + 2 <= b.len() => {
            let sub = (b[p] >> 3) & 7;
            let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            let sh = b.get(p + used).copied().unwrap_or(0);
            let mnem = match sub {
                0 => "rol",
                1 => "ror",
                4 => "shl",
                5 => "shr",
                7 => "sar",
                _ => "shift",
            };
            (p + used + 1, format!("{mnem} {rm_s}, {sh}"))
        }
        0xFF if p < b.len() => {
            let sub = (b[p] >> 3) & 7;
            let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            let mnem = match sub {
                0 => "inc",
                1 => "dec",
                2 => "call",
                4 => "jmp",
                6 => "push",
                _ => "grp5",
            };
            (p + used, format!("{mnem} {rm_s}"))
        }
        0xF7 if p < b.len() => {
            let sub = (b[p] >> 3) & 7;
            let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            let mnem = match sub {
                2 => "not",
                3 => "neg",
                4 => "mul",
                5 => "imul",
                6 => "div",
                7 => "idiv",
                _ => "grp3",
            };
            (p + used, format!("{mnem} {rm_s}"))
        }
        0xA8 if p < b.len() => (p + 1, format!("test al, 0x{:x}", b[p])),
        0xF6 if p + 1 < b.len() && ((b[p] >> 3) & 7) == 0 && (b[p] >> 6) == 3 => {
            let rm = ((rex_b as usize) << 3) | ((b[p] & 7) as usize);
            let r8_rex = ["al", "cl", "dl", "bl", "spl", "bpl", "sil", "dil", "r8b", "r9b", "r10b", "r11b", "r12b", "r13b", "r14b", "r15b"];
            let r8_norex = ["al", "cl", "dl", "bl", "ah", "ch", "dh", "bh"];
            let rname = if rex != 0 { r8_rex[rm] } else { r8_norex[rm & 7] };
            (p + 2, format!("test {rname}, 0x{:x}", b[p + 1]))
        }
        0x70..=0x7F if p < b.len() => {
            let rel = b[p] as i8 as i64;
            let tgt = (addr as i64 + p as i64 + 1 + rel) as u64;
            let cc = (op - 0x70) as usize;
            (
                p + 1,
                format!("{} {}", JCC_NAMES[cc], resolve_sym(tgt, sym_map)),
            )
        }
        0xEB if p < b.len() => {
            let rel = b[p] as i8 as i64;
            let tgt = (addr as i64 + p as i64 + 1 + rel) as u64;
            (p + 1, format!("jmp {}", resolve_sym(tgt, sym_map)))
        }
        0xE8 | 0xE9 if p + 4 <= b.len() => {
            let rel = i32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as i64;
            let tgt = (addr as i64 + p as i64 + 4 + rel) as u64;
            let mnem = if op == 0xE8 { "call" } else { "jmp" };
            (p + 4, format!("{mnem} {}", resolve_sym(tgt, sym_map)))
        }
        0x88 | 0x8A if p < b.len() => {
            let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, false);
            let r8 = ["al", "cl", "dl", "bl", "spl", "bpl", "sil", "dil", "r8b", "r9b", "r10b", "r11b", "r12b", "r13b", "r14b", "r15b"];
            if op == 0x88 {
                (p + used, format!("mov byte {rm_s}, {}", r8[reg]))
            } else {
                (p + used, format!("mov {}, byte {rm_s}", r8[reg]))
            }
        }
        0x63 if p < b.len() => {
            let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            (p + used, format!("movsxd {}, {rm_s}", rnames[reg]))
        }
        0xC7 if p < b.len() => {
            let (used, _reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
            if p + used + 4 <= b.len() {
                let imm = i32::from_le_bytes(b[p + used..p + used + 4].try_into().unwrap());
                (p + used + 4, format!("mov {rm_s}, {imm}"))
            } else {
                (p + used, format!("mov {rm_s}, ?"))
            }
        }
        0x0F if p < b.len() => {
            let op2 = b[p];
            p += 1;
            match op2 {
                0x05 => (p, "syscall".to_string()),
                0xAE if p < b.len() => {
                    let m = b[p];
                    let mn = match m {
                        0xF0 => "mfence",
                        0xF8 => "sfence",
                        0xE8 => "lfence",
                        _ => "prefetcht0",
                    };
                    let (u, _, _) = if m < 0xC0 {
                        decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, true)
                    } else {
                        (1, 0, String::new())
                    };
                    (p + u, mn.to_string())
                }
                0x80..=0x8F if p + 4 <= b.len() => {
                    let rel = i32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as i64;
                    let tgt = (addr as i64 + p as i64 + 4 + rel) as u64;
                    let cc = (op2 - 0x80) as usize;
                    (
                        p + 4,
                        format!("{} {}", JCC_NAMES[cc], resolve_sym(tgt, sym_map)),
                    )
                }
                0x40..=0x4F => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    let cc = (op2 - 0x40) as usize;
                    (
                        p + used,
                        format!("{} {}, {rm_s}", CMOV_NAMES[cc], rnames[reg]),
                    )
                }
                0x90..=0x9F => {
                    let (used, _, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, false);
                    let cc = (op2 - 0x90) as usize;
                    (
                        p + used,
                        format!("set{} {rm_s}", &JCC_NAMES[cc][1..]),
                    )
                }
                0xAF => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    (p + used, format!("imul {}, {rm_s}", rnames[reg]))
                }
                0xAC if p + 1 < b.len() => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    let sh = b.get(p + used).copied().unwrap_or(0);
                    (
                        p + used + 1,
                        format!("shrd {rm_s}, {}, {sh}", rnames[reg]),
                    )
                }
                0xB6 | 0xB7 | 0xBE | 0xBF => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    let mnem = match op2 {
                        0xB6 => "movzx8",
                        0xB7 => "movzx16",
                        0xBE => "movsx8",
                        _ => "movsx16",
                    };
                    (p + used, format!("{mnem} {}, {rm_s}", rnames[reg]))
                }
                0xB8 | 0xBC | 0xBD if has_f3 => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    let mnem = match op2 {
                        0xB8 => "popcnt",
                        0xBC => "tzcnt",
                        _ => "lzcnt",
                    };
                    (p + used, format!("{mnem} {}, {rm_s}", rnames[reg]))
                }
                0xC1 | 0xB1 => {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, is_64);
                    let mnem = if op2 == 0xC1 { "xadd" } else { "cmpxchg" };
                    let lp = if has_lock { "lock " } else { "" };
                    (p + used, format!("{lp}{mnem} {rm_s}, {}", rnames[reg]))
                }
                0xC8..=0xCF => {
                    let r = ((op2 - 0xC8) | (rex_b << 3)) as usize;
                    (p, format!("bswap {}", rnames[r]))
                }
                0x10 | 0x11 | 0x28 | 0x29 | 0x2E | 0x51 | 0x58 | 0x59 | 0x5C | 0x5D | 0x5E
                | 0x5F
                    if has_f2 || has_f3 || has_66 =>
                {
                    let (used, reg, rm_s) = decode_modrm_mem(&b[p..], rex_r, rex_x, rex_b, true);
                    let mnem = match op2 {
                        0x10 => "movsd",
                        0x11 => "movsd_st",
                        0x2E => "ucomisd",
                        0x51 => "sqrtsd",
                        0x58 => "addsd",
                        0x59 => "mulsd",
                        0x5C => "subsd",
                        0x5D => "minsd",
                        0x5E => "divsd",
                        0x5F => "maxsd",
                        _ => "sse_mv",
                    };
                    (p + used, format!("{mnem} xmm{reg}, {rm_s}"))
                }
                _ => (p, format!("0f {op2:02x}")),
            }
        }
        _ => (p, format!(".byte 0x{op:02x}")),
    }
}
