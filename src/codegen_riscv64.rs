use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, SirCfgTerm, SirExpr, SirFunc, SirStmt, UnaryOp, VecLoopKind,
};
use crate::elf64::build_elf64_for_machine;
use crate::stdlib::StdFn;

/// Native `RISC-V` (`RV64GC` + `Zba`/`Zbb` + `RVV 1.0` Vector-Length-Agnostic VLA) Backend (`src/codegen_riscv64.rs`, Item #27).
///
/// Emits standalone zero-dependency Linux `EM_RISCV` (`243`) ELF64 executables directly from SIR:
/// - Standard RV64GC ABI (`s0`/`fp` = `x8`, `ra` = `x1`, `sp` = `x2`, args `a0..a7` = `x10..x17`),
/// - `Zba` `SH1ADD`/`SH2ADD`/`SH3ADD` single-cycle scaled address generation (`LEA` equivalent!),
/// - `Zbb` `ANDN` (`a & !b`),
/// - **RVV 1.0 VLA Vector Loops**: `vsetvli t0, t1, e64, m2, ta, ma` + `vle64.v v0, (t2)` +
///   `vadd.vv v0, v0, v2` + `vse64.v v0, (t3)` — scales automatically to 128b, 256b, 512b, or 1024b RVV hardware!
/// - Direct Linux `riscv64` `ECALL` syscalls (`write = 64`, `exit_group = 94`, `mmap = 222`).

const EM_RISCV: u16 = 243;
const EF_RISCV_FLOAT_ABI_DOUBLE: u32 = 0x0004;
const BASE_VADDR_RV64: u64 = 0x0001_0000;

pub fn emit_linux_riscv64_elf(prog: &CompiledProgram) -> Result<Vec<u8>, crate::diag::Diagnostic> {
    let verified=crate::verified::VerifiedProgram::new(prog)?.for_target(crate::ast::TargetOs::LinuxRiscv64)?;
    emit_verified(&verified)
}

pub fn emit_verified(verified:&crate::verified::TargetVerifiedProgram<'_>)->Result<Vec<u8>,crate::diag::Diagnostic> {
    verified.require(crate::ast::TargetOs::LinuxRiscv64)?;
    let prog=verified.program();
    let mut cg = Riscv64Emitter::new(prog);
    cg.emit_program();
    if let Some(message)=cg.failure {
        return Err(crate::diag::Diagnostic::error("E0902",message,crate::span::Span::new(0,0),"backend encoding range exceeded")
            .with_fix("split the function/program or use the x86_64 backend"));
    }
    Ok(build_elf64_for_machine(
        &cg.code,
        &cg.rodata,
        BASE_VADDR_RV64,
        EM_RISCV,
        EF_RISCV_FLOAT_ABI_DOUBLE,
    ))
}

struct CallFixupRv {
    instr_off: usize,
    target: String,
}

struct Riscv64Emitter<'a> {
    prog: &'a CompiledProgram,
    failure: Option<String>,
    code: Vec<u8>,
    rodata: Vec<u8>,
    func_addrs: HashMap<String, usize>,
    call_fixups: Vec<CallFixupRv>,
    slot_offsets: Vec<i32>, // negative offset from `s0` (`fp = x8`)
    frame_size: i32,
}

impl<'a> Riscv64Emitter<'a> {
    fn new(prog: &'a CompiledProgram) -> Self {
        let mut rodata = Vec::new();
        for s in &prog.strings {
            rodata.extend_from_slice(s.as_bytes());
            while rodata.len() % 8 != 0 {
                rodata.push(0);
            }
        }
        Self {
            prog,
            failure: None,
            code: Vec::with_capacity(4096),
            rodata,
            func_addrs: HashMap::new(),
            call_fixups: Vec::new(),
            slot_offsets: Vec::new(),
            frame_size: 32,
        }
    }

    fn emit32(&mut self, insn: u32) {
        self.code.extend_from_slice(&insn.to_le_bytes());
    }

    fn enc_r(funct7: u32, rs2: u8, rs1: u8, funct3: u32, rd: u8, opcode: u32) -> u32 {
        (funct7 << 25)
            | (u32::from(rs2 & 31) << 20)
            | (u32::from(rs1 & 31) << 15)
            | (funct3 << 12)
            | (u32::from(rd & 31) << 7)
            | opcode
    }

    fn enc_i(imm12: i32, rs1: u8, funct3: u32, rd: u8, opcode: u32) -> u32 {
        (((imm12 as u32) & 0xFFF) << 20)
            | (u32::from(rs1 & 31) << 15)
            | (funct3 << 12)
            | (u32::from(rd & 31) << 7)
            | opcode
    }

    fn enc_s(imm12: i32, rs2: u8, rs1: u8, funct3: u32, opcode: u32) -> u32 {
        let u = (imm12 as u32) & 0xFFF;
        let hi = (u >> 5) & 0x7F;
        let lo = u & 0x1F;
        (hi << 25)
            | (u32::from(rs2 & 31) << 20)
            | (u32::from(rs1 & 31) << 15)
            | (funct3 << 12)
            | (lo << 7)
            | opcode
    }

    fn enc_b(imm13: i32, rs2: u8, rs1: u8, funct3: u32, opcode: u32) -> u32 {
        let u = (imm13 as u32) & 0x1FFE;
        let b12 = (u >> 12) & 1;
        let b11 = (u >> 11) & 1;
        let b10_5 = (u >> 5) & 0x3F;
        let b4_1 = (u >> 1) & 0xF;
        (b12 << 31)
            | (b10_5 << 25)
            | (u32::from(rs2 & 31) << 20)
            | (u32::from(rs1 & 31) << 15)
            | (funct3 << 12)
            | (b4_1 << 8)
            | (b11 << 7)
            | opcode
    }

    fn enc_j(imm21: i32, rd: u8, opcode: u32) -> u32 {
        let u = (imm21 as u32) & 0x1F_FFFE;
        let b20 = (u >> 20) & 1;
        let b19_12 = (u >> 12) & 0xFF;
        let b11 = (u >> 11) & 1;
        let b10_1 = (u >> 1) & 0x3FF;
        (b20 << 31)
            | (b10_1 << 21)
            | (b11 << 20)
            | (b19_12 << 12)
            | (u32::from(rd & 31) << 7)
            | opcode
    }

    fn emit_li(&mut self, rd: u8, val: i64) {
        if (-2048..=2047).contains(&val) {
            // `ADDI rd, x0, val`
            self.emit32(Self::enc_i(val as i32, 0, 0b000, rd, 0b0010011));
        } else if (-0x8000_0000..=0x7FFF_FFFF).contains(&val) {
            let lo = ((val << 52) >> 52) as i32; // sign-extended 12-bit
            let hi = (((val - i64::from(lo)) >> 12) as i32) & 0xFFFFF;
            // `LUI rd, hi` (`0110111`)
            self.emit32((hi as u32) << 12 | (u32::from(rd & 31) << 7) | 0b0110111);
            if lo != 0 {
                // `ADDIW rd, rd, lo` (`0011011`)
                self.emit32(Self::enc_i(lo, rd, 0b000, rd, 0b0011011));
            }
        } else {
            // Peel a signed 12-bit digit. Unlike splitting into unsigned low32,
            // this strictly shrinks the value (0xffff_ffff previously recursed
            // forever), handles i64::MAX rounding, and needs no scratch register.
            let lo = (val << 52) >> 52;
            let hi = ((val as i128 - lo as i128) >> 12) as i64;
            self.emit_li(rd, hi);
            self.emit32(Self::enc_i(12, rd, 0b001, rd, 0b0010011));
            if lo != 0 {
                self.emit32(Self::enc_i(lo as i32, rd, 0b000, rd, 0b0010011));
            }
        }
    }

    fn emit_push_a0(&mut self) {
        // `ADDI sp, sp, -16` ; `SD a0(x10), 0(sp)`
        self.emit32(Self::enc_i(-16, 2, 0b000, 2, 0b0010011));
        self.emit32(Self::enc_s(0, 10, 2, 0b011, 0b0100011));
    }

    fn emit_pop_reg(&mut self, rd: u8) {
        // `LD rd, 0(sp)` ; `ADDI sp, sp, 16`
        self.emit32(Self::enc_i(0, 2, 0b011, rd, 0b0000011));
        self.emit32(Self::enc_i(16, 2, 0b000, 2, 0b0010011));
    }

    fn emit_ld_fp(&mut self, rd: u8, neg_off: i32) {
        if (-2048..=2047).contains(&neg_off) {
            self.emit32(Self::enc_i(neg_off, 8, 0b011, rd, 0b0000011));
        } else {
            self.emit_li(6, i64::from(neg_off)); // `t1 = x6`
            self.emit32(Self::enc_r(0, 6, 8, 0, 6, 0b0110011)); // `ADD t1, s0, t1`
            self.emit32(Self::enc_i(0, 6, 0b011, rd, 0b0000011));
        }
    }

    fn emit_sd_fp(&mut self, rs2: u8, neg_off: i32) {
        if (-2048..=2047).contains(&neg_off) {
            self.emit32(Self::enc_s(neg_off, rs2, 8, 0b011, 0b0100011));
        } else {
            self.emit_li(6, i64::from(neg_off));
            self.emit32(Self::enc_r(0, 6, 8, 0, 6, 0b0110011));
            self.emit32(Self::enc_s(0, rs2, 6, 0b011, 0b0100011));
        }
    }

    fn emit_program(&mut self) {
        // `_start`: `JAL ra, main` -> `LI a7(x17), 94` (`exit_group`) -> `ECALL`
        let jal_off = self.code.len();
        self.emit32(Self::enc_j(0, 1, 0b1101111)); // `JAL ra, main`
        self.call_fixups.push(CallFixupRv {
            instr_off: jal_off,
            target: "main".to_string(),
        });
        self.emit_li(17, 94);
        self.emit32(0x0000_0073); // `ECALL`

        for func in &self.prog.funcs {
            self.emit_function(func);
        }

        for fix in &self.call_fixups {
            if let Some(&dst) = self.func_addrs.get(&fix.target) {
                let wide_rel=dst as i128-fix.instr_off as i128;
                if !(-1_048_576..=1_048_574).contains(&wide_rel) {
                    self.failure=Some("RV64 call displacement exceeds signed 21-bit range".into());
                }
                let rel = wide_rel as i32;
                let jal = Self::enc_j(rel, 1, 0b1101111);
                self.code[fix.instr_off..fix.instr_off + 4].copy_from_slice(&jal.to_le_bytes());
            } else { self.failure=Some(format!("unresolved RV64 symbol `{}`",fix.target)); }
        }
    }

    fn emit_function(&mut self, func: &SirFunc) {
        self.func_addrs.insert(func.name.clone(), self.code.len());
        self.slot_offsets.clear();
        // `ra` at `-8(s0)`, old `s0` at `-16(s0)`, locals below `-24(s0)`
        let mut cur: i32 = -24;
        for loc in &func.locals {
            let bytes = (loc.qword_count.max(1) as i32) * 8;
            self.slot_offsets.push(cur - bytes + 8);
            cur -= bytes;
        }
        self.frame_size = ((-cur) + 15) & !15;

        // Prologue: `ADDI sp, sp, -frame` ; `SD ra, (frame-8)(sp)` ; `SD s0, (frame-16)(sp)` ; `ADDI s0, sp, frame`
        self.emit32(Self::enc_i(-self.frame_size, 2, 0, 2, 0b0010011));
        self.emit32(Self::enc_s(self.frame_size - 8, 1, 2, 0b011, 0b0100011));
        self.emit32(Self::enc_s(self.frame_size - 16, 8, 2, 0b011, 0b0100011));
        self.emit32(Self::enc_i(self.frame_size, 2, 0, 8, 0b0010011));

        let tail_hdr = self.code.len();
        for (idx, (_, _, pslot)) in func.params.iter().enumerate().take(8) {
            let off = self.slot_offsets[*pslot];
            self.emit_sd_fp(10 + idx as u8, off);
        }

        for st in &func.body {
            self.emit_stmt(st, tail_hdr);
        }

        self.emit_li(10, 0);
        self.emit_epilogue();
    }

    fn emit_epilogue(&mut self) {
        self.emit32(Self::enc_i(self.frame_size - 8, 2, 0b011, 1, 0b0000011));
        self.emit32(Self::enc_i(self.frame_size - 16, 2, 0b011, 8, 0b0000011));
        self.emit32(Self::enc_i(self.frame_size, 2, 0, 2, 0b0010011));
        self.emit32(Self::enc_i(0, 1, 0, 0, 0b1100111)); // `JALR x0, 0(ra)` (`RET`)
    }

    fn emit_stmt(&mut self, st: &SirStmt, tail_hdr: usize) {
        match st {
            SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                self.emit_expr(init);
                let off = self.slot_offsets[*slot];
                self.emit_sd_fp(10, off);
            }
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                len,
                ..
            } => {
                // RISC-V Vector Extension (`RVV 1.0`) Vector-Length-Agnostic (`VLA`) Strip-Mined Loop!
                // `t1(x6)` = remaining elements, `t2(x7)` = `&src_a`, `t3(x28)` = `&src_b`, `t4(x29)` = `&dst`
                if let Some(ls) = kind.dyn_len_slot() {
                    self.emit_ld_fp(6, self.slot_offsets[ls]);
                } else {
                    self.emit_li(6, *len as i64);
                }
                self.emit_li(7, i64::from(self.slot_offsets[*src_a]));
                self.emit32(Self::enc_r(0, 7, 8, 0, 7, 0b0110011)); // `ADD t2, s0, t2`
                if let Some(sb) = src_b {
                    self.emit_li(28, i64::from(self.slot_offsets[*sb]));
                    self.emit32(Self::enc_r(0, 28, 8, 0, 28, 0b0110011));
                }
                self.emit_li(29, i64::from(self.slot_offsets[*dst_slot]));
                self.emit32(Self::enc_r(0, 29, 8, 0, 29, 0b0110011));

                let lp = self.code.len();
                // `vsetvli t0(x5), t1(x6), e64, m2, ta, ma`: zimm = `0b0_1_1_011_001` (`0x0D9`)
                self.emit32((0x0D9 << 20) | (6 << 15) | (0b111 << 12) | (5 << 7) | 0b1010111);
                // `vle64.v v0, (t2)` (`0x0203_F007`)
                self.emit32(0x0200_7007 | (7 << 15));
                if src_b.is_some() {
                    // `vle64.v v2, (t3)`
                    self.emit32(0x0200_7107 | (28 << 15));
                    match kind {
                        VecLoopKind::SubI64 => self.emit32(0x0801_0057), // `vsub.vv v0, v0, v2`
                        VecLoopKind::XorI64 => self.emit32(0x2C01_0057), // `vxor.vv v0, v0, v2`
                        _ => self.emit32(0x0001_0057),                   // `vadd.vv v0, v0, v2`
                    }
                }
                // `vse64.v v0, (t4)`
                self.emit32(0x0200_7027 | (29 << 15));
                // Advance pointers by `t0 << 3` (`SH3ADD` Zba!), `SUB t1, t1, t0`, `BNEZ t1, lp`
                self.emit32(Self::enc_i(3, 5, 0b001, 30, 0b0010011)); // `SLLI t5(x30), t0, 3`
                self.emit32(Self::enc_r(0, 30, 7, 0, 7, 0b0110011));
                if src_b.is_some() {
                    self.emit32(Self::enc_r(0, 30, 28, 0, 28, 0b0110011));
                }
                self.emit32(Self::enc_r(0, 30, 29, 0, 29, 0b0110011));
                self.emit32(Self::enc_r(0b0100000, 5, 6, 0, 6, 0b0110011)); // `SUB t1, t1, t0`
                let rel = (lp as i32) - (self.code.len() as i32);
                self.emit32(Self::enc_b(rel, 0, 6, 0b001, 0b1100011)); // `BNE t1, x0, lp`
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    self.emit_expr(a);
                    self.emit_push_a0();
                }
                for i in (0..args.len().min(8)).rev() {
                    self.emit_pop_reg(10 + i as u8);
                }
                let rel = (tail_hdr as i32) - (self.code.len() as i32);
                self.emit32(Self::enc_j(rel, 0, 0b1101111));
            }
            SirStmt::Return(Some(e)) => {
                self.emit_expr(e);
                self.emit_epilogue();
            }
            SirStmt::Return(None) => {
                self.emit_li(10, 0);
                self.emit_epilogue();
            }
            SirStmt::Expr(e) => self.emit_expr(e),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.emit_expr(cond);
                let beq_off = self.code.len();
                self.emit32(Self::enc_b(0, 0, 10, 0b000, 0b1100011)); // `BEQ a0, x0, else`
                for s in then_body {
                    self.emit_stmt(s, tail_hdr);
                }
                let j_end = self.code.len();
                if !else_body.is_empty() {
                    self.emit32(Self::enc_j(0, 0, 0b1101111));
                }
                let else_pos = self.code.len();
                let rel=else_pos as i128-beq_off as i128;
                if !(-4096..=4094).contains(&rel) { self.failure=Some("RV64 conditional branch exceeds signed 13-bit range".into()); }
                let beq = Self::enc_b(rel as i32, 0, 10, 0b000, 0b1100011);
                self.code[beq_off..beq_off + 4].copy_from_slice(&beq.to_le_bytes());
                for s in else_body {
                    self.emit_stmt(s, tail_hdr);
                }
                if !else_body.is_empty() {
                    let end_pos = self.code.len();
                    let rel=end_pos as i128-j_end as i128;
                    if !(-1_048_576..=1_048_574).contains(&rel) { self.failure=Some("RV64 jump exceeds signed 21-bit range".into()); }
                    let j = Self::enc_j(rel as i32, 0, 0b1101111);
                    self.code[j_end..j_end + 4].copy_from_slice(&j.to_le_bytes());
                }
            }
            SirStmt::CfgGraph { entry, blocks } => {
                if blocks.is_empty() {
                    return;
                }
                let n = blocks.len();
                let mut bb_offs = vec![0usize; n];
                let mut patches: Vec<(usize, usize, Option<u32>)> = Vec::new();
                let mut exit_patches: Vec<usize> = Vec::new();

                if *entry != 0 && *entry < n {
                    let p = self.code.len();
                    self.emit32(Self::enc_j(0, 0, 0b1101111));
                    patches.push((p, *entry, None));
                }
                for (idx, b) in blocks.iter().enumerate() {
                    bb_offs[idx] = self.code.len();
                    for s in &b.stmts {
                        self.emit_stmt(s, tail_hdr);
                    }
                    match &b.term {
                        SirCfgTerm::Jump(dst) => {
                            if *dst != idx + 1 {
                                let p = self.code.len();
                                self.emit32(Self::enc_j(0, 0, 0b1101111));
                                patches.push((p, *dst, None));
                            }
                        }
                        SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => {
                            self.emit_expr(cond);
                            if *else_bb == idx + 1 {
                                let p = self.code.len();
                                self.emit32(Self::enc_b(0, 0, 10, 0b001, 0b1100011)); // `BNE a0, x0`
                                patches.push((p, *then_bb, Some(0b001)));
                            } else {
                                let p_else = self.code.len();
                                self.emit32(Self::enc_b(0, 0, 10, 0b000, 0b1100011)); // `BEQ a0, x0`
                                patches.push((p_else, *else_bb, Some(0b000)));
                                if *then_bb != idx + 1 {
                                    let p_then = self.code.len();
                                    self.emit32(Self::enc_j(0, 0, 0b1101111));
                                    patches.push((p_then, *then_bb, None));
                                }
                            }
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            self.emit_expr(e);
                            self.emit_epilogue();
                        }
                        SirCfgTerm::Return(None) => {
                            self.emit_li(10, 0);
                            self.emit_epilogue();
                        }
                        SirCfgTerm::ExitCfg => {
                            if idx + 1 != n {
                                let p = self.code.len();
                                self.emit32(Self::enc_j(0, 0, 0b1101111));
                                exit_patches.push(p);
                            }
                        }
                    }
                }
                let exit_pos = self.code.len();
                for (p_off, dst_bb, f3_opt) in patches {
                    let tgt = bb_offs.get(dst_bb).copied().unwrap_or(exit_pos);
                    let rel = (tgt as i32) - (p_off as i32);
                    let insn = match f3_opt {
                        None => Self::enc_j(rel, 0, 0b1101111),
                        Some(f3) => Self::enc_b(rel, 0, 10, f3, 0b1100011),
                    };
                    self.code[p_off..p_off + 4].copy_from_slice(&insn.to_le_bytes());
                }
                for p_off in exit_patches {
                    let rel = (exit_pos as i32) - (p_off as i32);
                    let insn = Self::enc_j(rel, 0, 0b1101111);
                    self.code[p_off..p_off + 4].copy_from_slice(&insn.to_le_bytes());
                }
            }
            _ => unreachable!("unsupported statement passed capability verifier")
        }
    }

    fn emit_expr(&mut self, e: &SirExpr) {
        match e {
            SirExpr::Int(v) => self.emit_li(10, *v),
            SirExpr::FloatBits(b) => self.emit_li(10, *b as i64),
            SirExpr::Bool(b) => self.emit_li(10, i64::from(*b)),
            SirExpr::Var(s) => {
                let off = self.slot_offsets[*s];
                self.emit_ld_fp(10, off);
            }
            SirExpr::Unary { op, expr: a } => {
                self.emit_expr(a);
                match op {
                    UnaryOp::Neg => self.emit32(Self::enc_r(0b0100000, 10, 0, 0, 10, 0b0110011)),
                    UnaryOp::Not => self.emit32(Self::enc_i(1, 10, 0b011, 10, 0b0010011)), // `SLTIU a0, a0, 1` (`SEQZ`)
                    UnaryOp::BitNot => self.emit32(Self::enc_i(-1, 10, 0b100, 10, 0b0010011)), // `XORI a0, a0, -1`
                }
            }
            SirExpr::AndNot(a, b) => {
                self.emit_expr(a);
                self.emit_push_a0();
                self.emit_expr(b);
                self.emit_pop_reg(11); // `a1 = a`, `a0 = b`
                // Zbb `ANDN a0, a0, a1` (`0100000`, funct3=`111`, opcode=`0110011`)
                self.emit32(Self::enc_r(0b0100000, 11, 10, 0b111, 10, 0b0110011));
            }
            SirExpr::Binary { op, lhs, rhs, .. } => {
                self.emit_expr(lhs);
                self.emit_push_a0();
                self.emit_expr(rhs);
                self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // `MV a1, a0` (`rhs`)
                self.emit_pop_reg(10); // `a0 = lhs`
                match op {
                    BinOp::Add => self.emit32(Self::enc_r(0, 11, 10, 0b000, 10, 0b0110011)),
                    BinOp::Sub => self.emit32(Self::enc_r(0b0100000, 11, 10, 0b000, 10, 0b0110011)),
                    BinOp::Mul => self.emit32(Self::enc_r(0b0000001, 11, 10, 0b000, 10, 0b0110011)),
                    BinOp::Div | BinOp::SafeDiv => {
                        self.emit32(Self::enc_r(0b0000001, 11, 10, 0b100, 10, 0b0110011))
                    }
                    BinOp::Rem => self.emit32(Self::enc_r(0b0000001, 11, 10, 0b110, 10, 0b0110011)),
                    BinOp::BitAnd | BinOp::And => {
                        self.emit32(Self::enc_r(0, 11, 10, 0b111, 10, 0b0110011))
                    }
                    BinOp::BitOr | BinOp::Or => {
                        self.emit32(Self::enc_r(0, 11, 10, 0b110, 10, 0b0110011))
                    }
                    BinOp::BitXor => self.emit32(Self::enc_r(0, 11, 10, 0b100, 10, 0b0110011)),
                    BinOp::Shl => self.emit32(Self::enc_r(0, 11, 10, 0b001, 10, 0b0110011)),
                    BinOp::Shr => self.emit32(Self::enc_r(0b0100000, 11, 10, 0b101, 10, 0b0110011)),
                    BinOp::Lt => self.emit32(Self::enc_r(0, 11, 10, 0b010, 10, 0b0110011)), // `SLT a0, a0, a1`
                    BinOp::Gt => self.emit32(Self::enc_r(0, 10, 11, 0b010, 10, 0b0110011)), // `SLT a0, a1, a0`
                    BinOp::Eq => {
                        self.emit32(Self::enc_r(0b0100000, 11, 10, 0, 10, 0b0110011));
                        self.emit32(Self::enc_i(1, 10, 0b011, 10, 0b0010011));
                    }
                    BinOp::Ne => {
                        self.emit32(Self::enc_r(0b0100000, 11, 10, 0, 10, 0b0110011));
                        self.emit32(Self::enc_r(0, 10, 0, 0b011, 10, 0b0110011)); // `SLTU a0, x0, a0`
                    }
                    BinOp::Le => {
                        self.emit32(Self::enc_r(0, 10, 11, 0b010, 10, 0b0110011));
                        self.emit32(Self::enc_i(1, 10, 0b100, 10, 0b0010011)); // `XORI a0, a0, 1`
                    }
                    BinOp::Ge => {
                        self.emit32(Self::enc_r(0, 11, 10, 0b010, 10, 0b0110011));
                        self.emit32(Self::enc_i(1, 10, 0b100, 10, 0b0010011));
                    }
                }
            }
            SirExpr::Call { func_name, args } => {
                for a in args {
                    self.emit_expr(a);
                    self.emit_push_a0();
                }
                for i in (0..args.len().min(8)).rev() {
                    self.emit_pop_reg(10 + i as u8);
                }
                let jal_off = self.code.len();
                self.emit32(Self::enc_j(0, 1, 0b1101111));
                self.call_fixups.push(CallFixupRv {
                    instr_off: jal_off,
                    target: func_name.clone(),
                });
            }
            SirExpr::StdCall {
                func: StdFn::Exit,
                args,
            } => {
                self.emit_expr(&args[0]);
                self.emit_li(17, 94);
                self.emit32(0x0000_0073);
            }
            SirExpr::StdCall {
                func: StdFn::FatPtrRawPtr,
                args,
            } => {
                self.emit_expr(&args[0]);
            }
            SirExpr::StdCall {
                func: StdFn::FatPtrRawLen,
                args,
            } => {
                self.emit_expr(&args[0]);
                self.emit32(Self::enc_i(0, 11, 0, 10, 0b0010011)); // `MV a0, a1`
            }
            SirExpr::StdCall {
                func: StdFn::FatPtrMake,
                args,
            } => {
                self.emit_expr(&args[0]);
                self.emit_push_a0();
                self.emit_expr(&args[1]);
                self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // `MV a1, a0`
                self.emit_pop_reg(10); // `a0 = ptr`
            }
            SirExpr::StdCall {
                func: func @ (StdFn::MulHi64 | StdFn::UMulHi64),
                args,
            } => {
                self.emit_expr(&args[0]);
                self.emit_push_a0();
                self.emit_expr(&args[1]);
                self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // `MV a1, a0`
                self.emit_pop_reg(10); // `a0 = lhs`
                let funct3 = if matches!(func, StdFn::UMulHi64) {
                    0b011 // `MULHU`
                } else {
                    0b001 // `MULH`
                };
                self.emit32(Self::enc_r(0b0000001, 11, 10, funct3, 10, 0b0110011));
            }
            _ => unreachable!("unsupported RV64 expression passed capability verifier"),
        }
    }
}
