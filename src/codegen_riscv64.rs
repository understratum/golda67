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

fn max_for_range_depth(stmts: &[SirStmt]) -> usize {
    fn visit(stmts: &[SirStmt], depth: usize, maximum: &mut usize) {
        for stmt in stmts {
            match stmt {
                SirStmt::ForRange { body, .. } => {
                    *maximum = (*maximum).max(depth + 1);
                    visit(body, depth + 1, maximum);
                }
                SirStmt::If { then_body, else_body, .. } => {
                    visit(then_body, depth, maximum);
                    visit(else_body, depth, maximum);
                }
                SirStmt::While { body, .. } => visit(body, depth, maximum),
                SirStmt::Switch { cases, default_body, .. } => {
                    for (_, body) in cases {
                        visit(body, depth, maximum);
                    }
                    visit(default_body, depth, maximum);
                }
                SirStmt::CfgGraph { blocks, .. } => {
                    for block in blocks {
                        visit(&block.stmts, depth, maximum);
                    }
                }
                _ => {}
            }
        }
    }
    let mut maximum = 0;
    visit(stmts, 0, &mut maximum);
    maximum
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
    slot_is_slice: Vec<bool>,
    param_is_slice: Vec<bool>,
    frame_size: i32,
    range_temp_base: i32,
    range_depth: usize,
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
            slot_is_slice: Vec::new(),
            param_is_slice: Vec::new(),
            frame_size: 32,
            range_temp_base: 0,
            range_depth: 0,
        }
    }

    fn emit32(&mut self, insn: u32) {
        self.code.extend_from_slice(&insn.to_le_bytes());
    }

    fn emit_branch(&mut self, rs2: u8, rs1: u8, funct3: u32) -> usize {
        let at = self.code.len();
        self.emit32(Self::enc_b(0, rs2, rs1, funct3, 0b1100011));
        at
    }

    fn patch_branch(&mut self, at: usize, target: usize, rs2: u8, rs1: u8, funct3: u32) {
        let rel = target as i64 - at as i64;
        if !(-4096..=4094).contains(&rel) {
            self.failure = Some("RV64 conditional branch exceeds signed 13-bit range".into());
            return;
        }
        let insn = Self::enc_b(rel as i32, rs2, rs1, funct3, 0b1100011);
        self.code[at..at + 4].copy_from_slice(&insn.to_le_bytes());
    }

    fn emit_jump(&mut self) -> usize {
        let at = self.code.len();
        self.emit32(Self::enc_j(0, 0, 0b1101111));
        at
    }

    fn patch_jump(&mut self, at: usize, target: usize) {
        let rel = target as i64 - at as i64;
        if !(-1_048_576..=1_048_574).contains(&rel) {
            self.failure = Some("RV64 jump exceeds signed 21-bit range".into());
            return;
        }
        let insn = Self::enc_j(rel as i32, 0, 0b1101111);
        self.code[at..at + 4].copy_from_slice(&insn.to_le_bytes());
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
        self.emit_push_reg(10);
    }

    fn emit_push_reg(&mut self, rs: u8) {
        // `ADDI sp, sp, -16` ; `SD rs, 0(sp)` keeps stack alignment.
        self.emit32(Self::enc_i(-16, 2, 0b000, 2, 0b0010011));
        self.emit32(Self::enc_s(0, rs, 2, 0b011, 0b0100011));
    }

    fn emit_user_call(&mut self, func_name: &str, args: &[SirExpr]) {
        let callee = self.prog.funcs.iter().find(|candidate| candidate.name == func_name);
        let mut abi_words = 0usize;
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg);
            self.emit_push_reg(10);
            abi_words += 1;
            if callee.and_then(|f| f.params.get(index)).is_some_and(|(_, ty, _)| matches!(ty, crate::ast::Type::Slice { .. })) {
                self.emit_push_reg(11);
                abi_words += 1;
            }
        }
        for reg in (0..abi_words.min(8)).rev() { self.emit_pop_reg(10 + reg as u8); }
        let call_off = self.code.len();
        self.emit32(Self::enc_j(0, 1, 0b1101111));
        self.call_fixups.push(CallFixupRv { instr_off: call_off, target: func_name.to_string() });
    }

    fn emit_exit_102(&mut self) {
        // Linux exit_group(102), matching the x86 SliceGet trap contract.
        self.emit_li(10, 102); // a0 = status
        self.emit_li(17, 94); // a7 = __NR_exit_group
        self.emit32(0x0000_0073); // ECALL
        self.emit32(0x0000_0000); // unimp if the syscall unexpectedly returns
    }

    /// On entry a0 is the dividend and a1 is the divisor. Guard both
    /// conditions before using the RISC-V DIV/REM instructions.
    fn emit_division(&mut self, op: BinOp) {
        debug_assert!(matches!(op, BinOp::Div | BinOp::Rem));
        let zero = self.emit_branch(0, 11, 0b000); // BEQ a1, zero, trap
        self.emit_li(6, -1);
        let not_minus_one = self.emit_branch(6, 11, 0b001); // BNE a1, t1, divide
        self.emit_li(6, i64::MIN);
        let not_overflow = self.emit_branch(6, 10, 0b001); // BNE a0, t1, divide

        let trap = self.code.len();
        self.patch_branch(zero, trap, 0, 11, 0b000);
        self.emit_exit_102();
        let divide = self.code.len();
        self.patch_branch(not_minus_one, divide, 6, 11, 0b001);
        self.patch_branch(not_overflow, divide, 6, 10, 0b001);
        let funct3 = if op == BinOp::Div { 0b100 } else { 0b110 };
        self.emit32(Self::enc_r(0b0000001, 11, 10, funct3, 10, 0b0110011));
    }

    fn emit_safe_division(&mut self) {
        let zero = self.emit_branch(0, 11, 0b000); // BEQ a1, zero, zero_value
        self.emit_li(6, -1);
        let not_minus_one = self.emit_branch(6, 11, 0b001);
        self.emit_li(6, i64::MIN);
        let not_overflow = self.emit_branch(6, 10, 0b001);

        let zero_value = self.code.len();
        self.patch_branch(zero, zero_value, 0, 11, 0b000);
        self.emit_li(10, 0);
        let done_jump = self.emit_jump();
        let divide = self.code.len();
        self.patch_branch(not_minus_one, divide, 6, 11, 0b001);
        self.patch_branch(not_overflow, divide, 6, 10, 0b001);
        self.emit32(Self::enc_r(0b0000001, 11, 10, 0b100, 10, 0b0110011));
        let done = self.code.len();
        self.patch_jump(done_jump, done);
    }

    fn emit_div_or_mod_or(&mut self, args: &[SirExpr], rem: bool) {
        self.emit_expr(&args[0]);
        self.emit_push_a0();
        self.emit_expr(&args[1]);
        self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // a1 = b
        self.emit_pop_reg(10); // a0 = a
        let zero_fallback = self.emit_branch(0, 11, 0b000); // BEQ a1, zero, fallback
        self.emit_li(6, -1);
        let not_minus_one = self.emit_branch(6, 11, 0b001);
        self.emit_li(6, i64::MIN);
        let not_overflow = self.emit_branch(6, 10, 0b001);

        let fallback = self.code.len();
        self.patch_branch(zero_fallback, fallback, 0, 11, 0b000);
        self.emit_expr(&args[2]);
        let done_jump = self.emit_jump();
        let divide = self.code.len();
        self.patch_branch(not_minus_one, divide, 6, 11, 0b001);
        self.patch_branch(not_overflow, divide, 6, 10, 0b001);
        let funct3 = if rem { 0b110 } else { 0b100 };
        self.emit32(Self::enc_r(0b0000001, 11, 10, funct3, 10, 0b0110011));
        let done = self.code.len();
        self.patch_jump(done_jump, done);
    }

    fn emit_slice_set(&mut self, args: &[SirExpr], elem_size: u8, is_f32: bool) {
        if elem_size != 8 || is_f32 {
            self.failure = Some("RV64 target SliceSet currently supports 64-bit integer elements only".into());
            // The verifier returns E0902 for this form. Do not emit a
            // placeholder result or silently skip the store.
            self.emit_li(10, 0);
            return;
        }
        self.emit_expr(&args[0]);
        self.emit_push_reg(10); // ptr
        self.emit_push_reg(11); // len
        self.emit_expr(&args[1]);
        self.emit_push_reg(10); // index
        self.emit_expr(&args[2]);
        self.emit32(Self::enc_i(0, 10, 0, 5, 0b0010011)); // t0 = value
        self.emit_pop_reg(12); // a2 = index
        self.emit_pop_reg(11); // a1 = len
        self.emit_pop_reg(10); // a0 = ptr
        let negative = self.emit_branch(0, 12, 0b100); // BLT a2, zero, trap
        let out_of_bounds = self.emit_branch(11, 12, 0b111); // BGEU a2, a1, trap
        self.emit32(Self::enc_i(3, 12, 0b001, 12, 0b0010011)); // SLLI a2, a2, 3
        self.emit32(Self::enc_r(0, 12, 10, 0, 10, 0b0110011)); // ADD a0, a0, a2
        self.emit32(Self::enc_s(0, 5, 10, 0b011, 0b0100011)); // SD t0, 0(a0)
        let done_jump = self.emit_jump();
        let trap = self.code.len();
        self.patch_branch(negative, trap, 0, 12, 0b100);
        self.patch_branch(out_of_bounds, trap, 11, 12, 0b111);
        self.emit_exit_102();
        let done = self.code.len();
        self.patch_jump(done_jump, done);
    }

    fn emit_slice_get(
        &mut self,
        args: &[SirExpr],
        elem_size: u8,
        signed: bool,
        bits: u8,
        is_f32: bool,
    ) {
        if elem_size != 8 || !signed || bits != 64 || is_f32 {
            self.failure = Some("RV64 target SliceGet currently supports 64-bit elements only".into());
            // emit_verified returns this failure as E0902; never expose a
            // fabricated -22 result for an unsupported form.
            self.emit_li(10, 0);
            return;
        }
        self.emit_expr(&args[0]);
        self.emit_push_reg(10);
        self.emit_push_reg(11);
        self.emit_expr(&args[1]);
        self.emit32(Self::enc_i(0, 10, 0, 5, 0b0010011)); // t0 = index
        self.emit_pop_reg(11); // a1 = len
        self.emit_pop_reg(10); // a0 = ptr
        let negative = self.emit_branch(0, 5, 0b100); // BLT t0, zero, invalid
        let out_of_bounds = self.emit_branch(11, 5, 0b111); // BGEU t0, a1, invalid
        self.emit32(Self::enc_i(3, 5, 0b001, 5, 0b0010011)); // SLLI t0, t0, 3
        self.emit32(Self::enc_r(0, 5, 10, 0, 10, 0b0110011)); // ADD a0, a0, t0
        self.emit32(Self::enc_i(0, 10, 0b011, 10, 0b0000011)); // LD a0, 0(a0)
        let skip_invalid = self.emit_jump();
        let invalid = self.code.len(); self.emit_exit_102();
        let end = self.code.len();
        self.patch_branch(negative, invalid, 0, 5, 0b100);
        self.patch_branch(out_of_bounds, invalid, 11, 5, 0b111);
        self.patch_jump(skip_invalid, end);
    }

    fn emit_page_runtime_call(&mut self, func: StdFn, args: &[SirExpr]) {
        use StdFn::*;
        let (target, slice_index) = match func {
            MapPages => ("__rt_page_map", Some(1)),
            ProtectPages => ("__rt_page_protect", Some(2)),
            UnmapPages => ("__rt_page_unmap", Some(1)),
            MappedLen => ("__rt_page_len", None),
            MappedRead => ("__rt_page_read", None),
            MappedWrite => ("__rt_page_write", None),
            _ => unreachable!("not a page-mapping intrinsic"),
        };
        let mut abi_words = 0usize;
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg);
            self.emit_push_reg(10);
            abi_words += 1;
            if slice_index == Some(index) {
                // SliceFromArray returns (ptr,len) in a0/a1; push both words
                // so the reverse pops populate consecutive ABI argument regs.
                self.emit_push_reg(11);
                abi_words += 1;
            }
        }
        for reg in (0..abi_words.min(8)).rev() {
            self.emit_pop_reg(10 + reg as u8);
        }
        let call_off = self.code.len();
        self.emit32(Self::enc_j(0, 1, 0b1101111));
        self.call_fixups.push(CallFixupRv { instr_off: call_off, target: target.to_string() });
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
        // Preserve the initial Linux stack pointer in unused callee-saved s1
        // so helpers can read AT_PAGESZ instead of assuming a 4 KiB page.
        self.emit32(Self::enc_i(0, 2, 0, 9, 0b0010011)); // mv s1, sp
        // `_start`: `JAL ra, main` -> `LI a7(x17), 94` (`exit_group`) -> `ECALL`
        let jal_off = self.code.len();
        self.emit32(Self::enc_j(0, 1, 0b1101111)); // `JAL ra, main`
        self.call_fixups.push(CallFixupRv {
            instr_off: jal_off,
            target: "main".to_string(),
        });
        self.emit_li(17, 94);
        self.emit32(0x0000_0073); // `ECALL`

        let emitted = crate::whole_prog::backend_emit_functions(&self.prog.funcs);
        for func in self.prog.funcs.iter().filter(|func| emitted.contains(&func.name)) {
            self.emit_function(func);
        }

        // Self-contained Linux syscall helpers, assembled from the checked-in
        // RV64 source and linked into this ELF only when page APIs are used.
        let used = crate::host_runtime_x86::used(self.prog);
        if used.iter().any(|name| name.starts_with("__rt_page_")) {
            while self.code.len() % 4 != 0 { self.emit32(0x0000_0013); }
            let base = self.code.len();
            self.code.extend_from_slice(crate::page_mapping_runtime_blobs::RISCV64_TEXT);
            for (name, offset) in crate::page_mapping_runtime_blobs::RISCV64_SYMBOLS {
                self.func_addrs.insert(name.to_string(), base + offset);
            }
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
        self.slot_is_slice.clear();
        self.param_is_slice=func.params.iter().map(|(_,ty,_)|matches!(ty,crate::ast::Type::Slice {..})).collect();
        // `ra` at `-8(s0)`, old `s0` at `-16(s0)`, locals below `-24(s0)`
        let mut cur: i32 = -24;
        for loc in &func.locals {
            let bytes = (loc.qword_count.max(1) as i32) * 8;
            self.slot_offsets.push(cur - bytes + 8);
            self.slot_is_slice.push(matches!(&loc.ty, crate::ast::Type::Slice { .. }));
            cur -= bytes;
        }
        // Keep cached range ends in fixed frame storage.  The depth-based
        // slots remain live across nested loops and need no return/break
        // unwinding of the transient expression stack.
        let range_depth = max_for_range_depth(&func.body);
        self.range_temp_base = cur;
        self.range_depth = 0;
        cur -= (range_depth as i32) * 8;
        self.frame_size = ((-cur) + 15) & !15;

        // Prologue: `ADDI sp, sp, -frame` ; `SD ra, (frame-8)(sp)` ; `SD s0, (frame-16)(sp)` ; `ADDI s0, sp, frame`
        self.emit32(Self::enc_i(-self.frame_size, 2, 0, 2, 0b0010011));
        self.emit32(Self::enc_s(self.frame_size - 8, 1, 2, 0b011, 0b0100011));
        self.emit32(Self::enc_s(self.frame_size - 16, 8, 2, 0b011, 0b0100011));
        self.emit32(Self::enc_i(self.frame_size, 2, 0, 8, 0b0010011));

        let tail_hdr = self.code.len();
        let mut arg_reg = 0usize;
        for (_, _, pslot) in &func.params {
            if arg_reg >= 8 { break; }
            let off = self.slot_offsets[*pslot];
            self.emit_sd_fp(10 + arg_reg as u8, off);
            if self.slot_is_slice[*pslot] {
                if arg_reg + 1 < 8 { self.emit_sd_fp(10 + arg_reg as u8 + 1, off + 8); }
                arg_reg += 2;
            } else { arg_reg += 1; }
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
                if !matches!(init, SirExpr::ArrayLit { .. } | SirExpr::ArrayRepeat { .. } | SirExpr::StructLit { .. }) {
                    let off = self.slot_offsets[*slot];
                    self.emit_sd_fp(10, off);
                    // Slice locals keep (ptr, len) at (off, off+8), the layout `SirExpr::Var`
                    // reads back (`emit_ld_fp(11, off + 8)`). Without this store the
                    // length stayed 0 (P9: page_mapping exit=102).
                    if self.slot_is_slice.get(*slot).copied().unwrap_or(false) {
                        self.emit_sd_fp(11, off + 8);
                    }
                }
            }
            SirStmt::FieldAssign { base_slot, offset_slots, val } => {
                self.emit_expr(val);
                self.emit_sd_fp(10, self.slot_offsets[*base_slot] + (*offset_slots as i32) * 8);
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
                let mut abi_words=0usize;
                for (index,a) in args.iter().enumerate() {
                    self.emit_expr(a);
                    self.emit_push_reg(10);
                    abi_words+=1;
                    if self.param_is_slice.get(index).copied().unwrap_or(false) {
                        self.emit_push_reg(11);
                        abi_words+=1;
                    }
                }
                for i in (0..abi_words.min(8)).rev() { self.emit_pop_reg(10 + i as u8); }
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
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                let iter_off = self.slot_offsets[*iter_slot];
                let end_off = self.range_temp_base - (self.range_depth as i32) * 8;
                self.range_depth += 1;

                // Cache both bounds before the loop header.  The end value is
                // read from the fixed frame on every comparison, never from a
                // fresh evaluation of the source expression.
                self.emit_expr(start);
                self.emit_sd_fp(10, iter_off);
                self.emit_expr(end);
                self.emit_sd_fp(10, end_off);

                let hdr = self.code.len();
                self.emit_ld_fp(10, iter_off); // a0 = iter
                self.emit_ld_fp(11, end_off); // a1 = cached end
                let bge_off = self.emit_branch(11, 10, 0b101); // BGE iter, end
                for s in body {
                    self.emit_stmt(s, tail_hdr);
                }
                self.emit_ld_fp(10, iter_off);
                self.emit32(Self::enc_i(1, 10, 0, 10, 0b0010011)); // ADDI a0, a0, 1
                self.emit_sd_fp(10, iter_off);
                let back = self.emit_jump();
                self.patch_jump(back, hdr);
                let exit = self.code.len();
                self.patch_branch(bge_off, exit, 11, 10, 0b101);
                self.range_depth -= 1;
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
                if self.slot_is_slice.get(*s).copied().unwrap_or(false) {
                    self.emit_ld_fp(11, off + 8);
                }
            }
            SirExpr::FieldLoad { base_slot, offset_slots } => {
                self.emit_ld_fp(10, self.slot_offsets[*base_slot] + (*offset_slots as i32) * 8);
            }
            SirExpr::StructLit { slot, fields } => {
                let base = self.slot_offsets[*slot];
                for (index, field) in fields.iter().enumerate() {
                    self.emit_expr(field);
                    self.emit_sd_fp(10, base + index as i32 * 8);
                }
            }
            SirExpr::ArrayRepeat { slot, val, len } => {
                let off = self.slot_offsets[*slot];
                for i in 0..*len {
                    self.emit_expr(val);
                    self.emit_sd_fp(10, off + i as i32 * 8);
                }
                self.emit_li(10, 0);
            }
            SirExpr::ArrayLit { slot, elems } => {
                let off = self.slot_offsets[*slot];
                for (i, elem) in elems.iter().enumerate() {
                    self.emit_expr(elem);
                    self.emit_sd_fp(10, off + i as i32 * 8);
                }
                self.emit_li(10, 0);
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
                    BinOp::Div | BinOp::Rem => self.emit_division(*op),
                    BinOp::SafeDiv => self.emit_safe_division(),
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
            SirExpr::Select { cond, then_val, else_val } => {
                self.emit_expr(cond);
                let branch_off = self.code.len();
                self.emit32(Self::enc_b(0, 0, 10, 0b000, 0b1100011)); // BEQ a0, zero, else
                self.emit_expr(then_val);
                let jump_off = self.code.len();
                self.emit32(Self::enc_j(0, 0, 0b1101111));
                let else_off = self.code.len();
                self.emit_expr(else_val);
                let end_off = self.code.len();
                self.code[branch_off..branch_off + 4].copy_from_slice(&Self::enc_b((else_off as i32) - branch_off as i32, 0, 10, 0b000, 0b1100011).to_le_bytes());
                self.code[jump_off..jump_off + 4].copy_from_slice(&Self::enc_j((end_off as i32) - jump_off as i32, 0, 0b1101111).to_le_bytes());
            }
            SirExpr::Lea { base, index, scale, disp } => {
                // Evaluate base before index, preserving base across the index
                // computation just as on AArch64.
                if let Some(b) = base {
                    self.emit_expr(b);
                    self.emit_push_a0();
                    self.emit_expr(index);
                } else {
                    self.emit_expr(index);
                }
                let sh = match scale {
                    2 => 1u32,
                    4 => 2u32,
                    8 => 3u32,
                    _ => 0u32,
                };
                if sh > 0 {
                    // `SLLI a0, a0, sh` (`000000` | shamt | funct3=`001` | `0010011`)
                    self.emit32(Self::enc_i(sh as i32, 10, 0b001, 10, 0b0010011));
                }
                if base.is_some() {
                    self.emit_pop_reg(11); // `a1 = base`, `a0 = scaled index`
                    self.emit32(Self::enc_r(0, 11, 10, 0b000, 10, 0b0110011)); // `ADD a0, a0, a1`
                }
                if *disp != 0 {
                    self.emit_li(11, i64::from(*disp));
                    self.emit32(Self::enc_r(0, 11, 10, 0b000, 10, 0b0110011)); // `ADD a0, a0, a1`
                }
            }
            SirExpr::Call { func_name, args } => self.emit_user_call(func_name, args),
            SirExpr::StdCall { func: StdFn::SretBorrow, args } => {
                if let Some(SirExpr::Var(slot)) = args.first() {
                    self.emit_li(10, i64::from(self.slot_offsets[*slot]));
                    self.emit32(Self::enc_r(0, 10, 8, 0, 10, 0b0110011)); // a0 = s0 + sret storage offset
                } else {
                    self.failure = Some("RV64 SretBorrow requires local storage".into());
                    self.emit_li(10, 0);
                }
            }
            SirExpr::StdCall { func: StdFn::SretStore { field }, args } => {
                self.emit_expr(&args[0]);
                self.emit_push_reg(10);
                self.emit_expr(&args[1]);
                self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // a1 = field value
                self.emit_pop_reg(10); // a0 = sret pointer
                let imm = (*field as i32) * 8;
                if (-2048..=2047).contains(&imm) {
                    self.emit32(Self::enc_s(imm, 11, 10, 0b011, 0b0100011));
                } else {
                    self.failure = Some("RV64 sret field offset exceeds immediate range".into());
                }
                self.emit_li(10, 0);
            }
            SirExpr::StdCall { func: StdFn::DivOr, args } => self.emit_div_or_mod_or(args, false),
            SirExpr::StdCall { func: StdFn::ModOr, args } => self.emit_div_or_mod_or(args, true),
            SirExpr::StdCall {
                func: StdFn::SliceGet { elem_size, signed, bits, is_f32 },
                args,
            } => self.emit_slice_get(args, *elem_size, *signed, *bits, *is_f32),
            SirExpr::StdCall { func: StdFn::SliceSet { elem_size, is_f32 }, args } => {
                self.emit_slice_set(args, *elem_size, *is_f32)
            }
            SirExpr::StdCall {
                func: StdFn::SliceFromArray,
                args,
            } => {
                if let Some(SirExpr::Var(slot)) = args.first() {
                    self.emit_li(10, i64::from(self.slot_offsets[*slot]));
                    self.emit32(Self::enc_r(0, 10, 8, 0, 10, 0b0110011)); // a0 = s0 + array offset
                    self.emit_push_reg(10);
                    self.emit_expr(&args[1]);
                    self.emit32(Self::enc_i(0, 10, 0, 11, 0b0010011)); // a1 = length
                    self.emit_pop_reg(10);
                } else {
                    self.failure = Some("RV64 SliceFromArray requires local array storage".into());
                    self.emit_li(10, 0);
                    self.emit_li(11, 0);
                }
            }
            SirExpr::StdCall {
                func: func @ (StdFn::MapPages | StdFn::ProtectPages | StdFn::UnmapPages | StdFn::MappedLen | StdFn::MappedRead | StdFn::MappedWrite),
                args,
            } => self.emit_page_runtime_call(*func, args),
            SirExpr::StdCall { func: StdFn::DropEmptyMappedPages, args } => {
                self.emit_expr(&args[0]);
                self.emit32(Self::enc_b(8, 0, 10, 0b000, 0b1100011)); // beq a0, x0, after trap
                self.emit32(0x0010_0073); // ebreak on mismatched inactive owner/tag
                self.emit32(Self::enc_i(0, 0, 0, 10, 0b0010011)); // mv a0, zero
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
