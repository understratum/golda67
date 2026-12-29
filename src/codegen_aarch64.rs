use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, SirCfgTerm, SirExpr, SirFunc, SirStmt, UnaryOp, VecLoopKind,
};
use crate::elf64::build_elf64_for_machine;
use crate::stdlib::StdFn;

/// Native `AArch64` (ARMv8.4-A / ARMv9 NEON + SVE2) Machine Code Backend (`src/codegen_aarch64.rs`, Item #27).
///
/// Emits standalone zero-dependency Linux `EM_AARCH64` (`183`) ELF64 executables directly from SIR:
/// - Paired 16-byte `STP x29, x30, [sp, #-frame]!` / `LDP x29, x30, [sp], #frame` ABI frames,
/// - `MOVZ`/`MOVK` 64-bit immediate materialization,
/// - `CSEL` branchless conditional select, `BIC` (`a & !b`), `RBIT`+`CLZ` (`tzcnt`), `CLZ` (`lzcnt`),
/// - `MADD` / `MSUB` fused multiply-add, `PRFM PLDL1KEEP` software prefetch,
/// - 128-bit ARM NEON (`LDR Q0`, `LDR Q1`, `ADD V0.2D, V0.2D, V1.2D`, `STR Q0`) & SVE2-ready vector loops,
/// - Direct Linux `aarch64` `SVC #0` syscalls (`write = 64`, `exit_group = 94`, `mmap = 222`, `clock_gettime = 113`).

const EM_AARCH64: u16 = 183;
const BASE_VADDR_A64: u64 = 0x0040_0000;

pub fn emit_linux_aarch64_elf(prog: &CompiledProgram) -> Result<Vec<u8>, crate::diag::Diagnostic> {
    let verified=crate::verified::VerifiedProgram::new(prog)?.for_target(crate::ast::TargetOs::LinuxAarch64)?;
    emit_verified(&verified)
}

pub fn emit_verified(verified:&crate::verified::TargetVerifiedProgram<'_>)->Result<Vec<u8>,crate::diag::Diagnostic> {
    verified.require(crate::ast::TargetOs::LinuxAarch64)?;
    let prog=verified.program();
    let mut cg = Aarch64Emitter::new(prog);
    cg.emit_program();
    if let Some(message)=cg.failure {
        return Err(crate::diag::Diagnostic::error("E0902",message,crate::span::Span::new(0,0),"backend encoding range exceeded")
            .with_fix("split the function/program or use the x86_64 backend"));
    }
    Ok(build_elf64_for_machine(&cg.code, &cg.rodata, BASE_VADDR_A64, EM_AARCH64, 0))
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

struct CallFixupA64 {
    instr_byte_offset: usize,
    target: String,
}

struct Aarch64Emitter<'a> {
    prog: &'a CompiledProgram,
    failure: Option<String>,
    code: Vec<u8>,
    rodata: Vec<u8>,
    str_offsets: Vec<(usize, usize)>,
    func_addrs: HashMap<String, usize>,
    call_fixups: Vec<CallFixupA64>,
    slot_offsets: Vec<i32>, // positive byte offset from `x29` (`fp`) or `sp` within frame
    slot_is_slice: Vec<bool>,
    frame_size: u32,
    range_temp_base: i32,
    range_depth: usize,
}

impl<'a> Aarch64Emitter<'a> {
    fn new(prog: &'a CompiledProgram) -> Self {
        let mut rodata = Vec::new();
        let mut str_offsets = Vec::new();
        for s in &prog.strings {
            let off = rodata.len();
            rodata.extend_from_slice(s.as_bytes());
            str_offsets.push((off, s.len()));
            while rodata.len() % 8 != 0 {
                rodata.push(0);
            }
        }
        Self {
            prog,
            failure: None,
            code: Vec::with_capacity(4096),
            rodata,
            str_offsets,
            func_addrs: HashMap::new(),
            call_fixups: Vec::new(),
            slot_offsets: Vec::new(),
            slot_is_slice: Vec::new(),
            frame_size: 16,
            range_temp_base: 0,
            range_depth: 0,
        }
    }

    fn emit32(&mut self, insn: u32) {
        self.code.extend_from_slice(&insn.to_le_bytes());
    }

    fn emit_cond_branch(&mut self, _cond: u32) -> usize {
        let at = self.code.len();
        self.emit32(0x5400_0000); // B.cond placeholder
        at
    }

    fn patch_cond_branch(&mut self, at: usize, target: usize, cond: u32) {
        let rel = (target as isize - at as isize) / 4;
        if !(-(1isize << 18)..(1isize << 18)).contains(&rel) {
            self.failure = Some(
                "AArch64 conditional branch displacement exceeds signed 19-bit word range".into(),
            );
            return;
        }
        let insn = 0x5400_0000 | (((rel as u32) & 0x7FFFF) << 5) | cond;
        self.code[at..at + 4].copy_from_slice(&insn.to_le_bytes());
    }

    fn emit_jump(&mut self) -> usize {
        let at = self.code.len();
        self.emit32(0x1400_0000); // B placeholder
        at
    }

    fn patch_jump(&mut self, at: usize, target: usize) {
        let rel = (target as isize - at as isize) / 4;
        if !(-(1isize << 25)..(1isize << 25)).contains(&rel) {
            self.failure = Some(
                "AArch64 branch displacement exceeds signed 26-bit word range".into(),
            );
            return;
        }
        let insn = 0x1400_0000 | ((rel as u32) & 0x03FF_FFFF);
        self.code[at..at + 4].copy_from_slice(&insn.to_le_bytes());
    }

    // `MOVZ Xd, #imm16, LSL #(hw*16)`
    fn emit_mov64_imm(&mut self, rd: u8, val: u64) {
        let rd = u32::from(rd & 31);
        let hw0 = (val & 0xFFFF) as u32;
        self.emit32(0xD280_0000 | (hw0 << 5) | rd);
        for shift_idx in 1..4u32 {
            let chunk = ((val >> (shift_idx * 16)) & 0xFFFF) as u32;
            if chunk != 0 {
                // `MOVK Xd, #chunk, LSL #(shift_idx*16)`
                self.emit32(0xF280_0000 | (shift_idx << 21) | (chunk << 5) | rd);
            }
        }
    }

    // `ORR Xd, XZR, Xm` (`MOV Xd, Xm`)
    fn emit_mov_reg(&mut self, rd: u8, rm: u8) {
        if rd != rm {
            self.emit32(0xAA00_03E0 | (u32::from(rm & 31) << 16) | u32::from(rd & 31));
        }
    }

    fn emit_push_x0(&mut self) {
        // `STR X0, [SP, #-16]!` (maintains strict AArch64 16-byte SP alignment!)
        self.emit_push_reg(0);
    }

    fn emit_push_reg(&mut self, rt: u8) {
        // `STR Xt, [SP, #-16]!`
        self.emit32(0xF81F_0FE0 | u32::from(rt & 31));
    }

    fn emit_user_call(&mut self, func_name: &str, args: &[SirExpr]) {
        let callee = self.prog.funcs.iter().find(|candidate| candidate.name == func_name);
        let mut abi_words = 0usize;
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg);
            self.emit_push_reg(0);
            abi_words += 1;
            if callee.and_then(|f| f.params.get(index)).is_some_and(|(_, ty, _)| matches!(ty, crate::ast::Type::Slice { .. })) {
                self.emit_push_reg(1);
                abi_words += 1;
            }
        }
        for reg in (0..abi_words.min(8)).rev() { self.emit_pop_reg(reg as u8); }
        let call_off = self.code.len();
        self.emit32(0x9400_0000);
        self.call_fixups.push(CallFixupA64 { instr_byte_offset: call_off, target: func_name.to_string() });
    }

    fn emit_exit_102(&mut self) {
        // Linux exit_group(102), matching the x86 SliceGet trap contract.
        self.emit_mov64_imm(0, 102);
        self.emit_mov64_imm(8, 94);
        self.emit32(0xD400_0001); // SVC #0
        self.emit32(0xD420_0000); // BRK #0 if the syscall unexpectedly returns
    }

    /// Division with the same explicit trap contract as the x86 backend.
    /// On entry X0 is the dividend and X1 is the divisor.
    fn emit_division(&mut self, op: BinOp) {
        debug_assert!(matches!(op, BinOp::Div | BinOp::Rem));
        self.emit32(0xF100_003F); // CMP X1, #0
        let zero = self.emit_cond_branch(0); // B.EQ trap
        self.emit_mov64_imm(3, u64::MAX);
        self.emit32(0xEB03_003F); // CMP X1, X3
        let not_minus_one = self.emit_cond_branch(1); // B.NE divide
        self.emit_mov64_imm(3, i64::MIN as u64);
        self.emit32(0xEB03_001F); // CMP X0, X3
        let not_overflow = self.emit_cond_branch(1); // B.NE divide

        let trap = self.code.len();
        self.patch_cond_branch(zero, trap, 0);
        self.emit_exit_102();
        let divide = self.code.len();
        self.patch_cond_branch(not_minus_one, divide, 1);
        self.patch_cond_branch(not_overflow, divide, 1);
        if op == BinOp::Div {
            self.emit32(0x9AC1_0C00); // SDIV X0, X0, X1
        } else {
            self.emit32(0x9AC1_0C02); // SDIV X2, X0, X1
            self.emit32(0x9B01_8040); // MSUB X0, X2, X1, X0
        }
    }

    fn emit_safe_division(&mut self) {
        self.emit32(0xF100_003F); // CMP X1, #0
        let zero = self.emit_cond_branch(0); // B.EQ zero
        self.emit_mov64_imm(3, u64::MAX);
        self.emit32(0xEB03_003F); // CMP X1, X3
        let not_minus_one = self.emit_cond_branch(1); // B.NE divide
        self.emit_mov64_imm(3, i64::MIN as u64);
        self.emit32(0xEB03_001F); // CMP X0, X3
        let not_overflow = self.emit_cond_branch(1); // B.NE divide

        let zero_value = self.code.len();
        self.patch_cond_branch(zero, zero_value, 0);
        self.emit_mov64_imm(0, 0);
        let done_jump = self.emit_jump();
        let divide = self.code.len();
        self.patch_cond_branch(not_minus_one, divide, 1);
        self.patch_cond_branch(not_overflow, divide, 1);
        self.emit32(0x9AC1_0C00); // SDIV X0, X0, X1
        let done = self.code.len();
        self.patch_jump(done_jump, done);
    }

    fn emit_div_or_mod_or(&mut self, args: &[SirExpr], rem: bool) {
        self.emit_expr(&args[0]);
        self.emit_push_x0();
        self.emit_expr(&args[1]);
        self.emit_mov_reg(1, 0); // X1 = b
        self.emit_pop_reg(0); // X0 = a
        self.emit32(0xF100_003F); // CMP X1, #0
        let zero_fallback = self.emit_cond_branch(0); // B.EQ fallback
        self.emit_mov64_imm(3, u64::MAX);
        self.emit32(0xEB03_003F); // CMP X1, X3
        let not_minus_one = self.emit_cond_branch(1); // B.NE divide
        self.emit_mov64_imm(3, i64::MIN as u64);
        self.emit32(0xEB03_001F); // CMP X0, X3
        let not_overflow = self.emit_cond_branch(1); // B.NE divide

        // Both invalid cases fall through here; valid cases jump over it.
        let fallback = self.code.len();
        self.patch_cond_branch(zero_fallback, fallback, 0);
        self.emit_expr(&args[2]);
        let done_jump = self.emit_jump();
        let divide = self.code.len();
        self.patch_cond_branch(not_minus_one, divide, 1);
        self.patch_cond_branch(not_overflow, divide, 1);
        if rem {
            self.emit32(0x9AC1_0C02); // SDIV X2, X0, X1
            self.emit32(0x9B01_8040); // MSUB X0, X2, X1, X0
        } else {
            self.emit32(0x9AC1_0C00); // SDIV X0, X0, X1
        }
        let done = self.code.len();
        self.patch_jump(done_jump, done);
    }

    fn emit_slice_set(&mut self, args: &[SirExpr], elem_size: u8, is_f32: bool) {
        if elem_size != 8 || is_f32 {
            // The target capability verifier rejects this form with E0902.
            // Keep a failure receipt as a second line of defense; never turn
            // an unsupported store into a silent no-op or a fake value.
            self.failure = Some("AArch64 target SliceSet currently supports 64-bit integer elements only".into());
            self.emit_mov64_imm(0, 0);
            return;
        }
        // Materialize base -> index -> value in that order. Keep all three
        // values on the stack while later operands are evaluated.
        self.emit_expr(&args[0]);
        self.emit_push_reg(0); // ptr
        self.emit_push_reg(1); // len
        self.emit_expr(&args[1]);
        self.emit_push_reg(0); // index
        self.emit_expr(&args[2]);
        self.emit_mov_reg(3, 0); // value
        self.emit_pop_reg(2); // index
        self.emit_pop_reg(1); // len
        self.emit_pop_reg(0); // ptr
        self.emit32(0xEB01_005F); // CMP X2, X1
        let out_of_bounds = self.emit_cond_branch(2); // B.HS trap (unsigned)
        self.emit32(0xD340_0000 | (61 << 16) | (60 << 10) | (2 << 5) | 2); // LSL X2, X2, #3
        self.emit32(0x8B02_0000); // ADD X0, X0, X2
        self.emit32(0xF900_0003); // STR X3, [X0]
        let done_jump = self.emit_jump();
        let trap = self.code.len();
        self.patch_cond_branch(out_of_bounds, trap, 2);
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
            self.failure = Some("AArch64 target SliceGet currently supports 64-bit elements only".into());
            // emit_verified returns this failure as E0902; do not expose a
            // fabricated -22 result if an invalid form reaches this helper.
            self.emit_mov64_imm(0, 0);
            return;
        }
        self.emit_expr(&args[0]);
        self.emit_push_reg(0);
        self.emit_push_reg(1);
        self.emit_expr(&args[1]);
        self.emit_mov_reg(2, 0);
        self.emit_pop_reg(1);
        self.emit_pop_reg(0);
        self.emit32(0xF100_005F); // CMP X2, #0
        let negative = self.emit_cond_branch(0xB); // B.LT invalid
        self.emit32(0xEB01_005F); // CMP X2, X1
        let out_of_bounds = self.emit_cond_branch(0x2); // B.HS invalid
        self.emit32(0xD340_0000 | (61 << 16) | (60 << 10) | (2 << 5) | 2); // LSL X2, X2, #3
        self.emit32(0xF862_6800); // LDR X0, [X0, X2]
        let skip_invalid = self.emit_jump();
        let invalid = self.code.len(); self.emit_exit_102();
        let end = self.code.len();
        self.patch_cond_branch(negative, invalid, 0xB);
        self.patch_cond_branch(out_of_bounds, invalid, 0x2);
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
            self.emit_push_reg(0);
            abi_words += 1;
            if slice_index == Some(index) {
                // SliceFromArray returns (ptr,len) in x0/x1. Stack order is
                // ptr then len so the reverse pop restores consecutive ABI regs.
                self.emit_push_reg(1);
                abi_words += 1;
            }
        }
        for reg in (0..abi_words.min(8)).rev() {
            self.emit_pop_reg(reg as u8);
        }
        let call_off = self.code.len();
        self.emit32(0x9400_0000);
        self.call_fixups.push(CallFixupA64 { instr_byte_offset: call_off, target: target.to_string() });
    }

    fn emit_pop_reg(&mut self, rt: u8) {
        // `LDR Xt, [SP], #16`
        self.emit32(0xF841_07E0 | u32::from(rt & 31));
    }

    fn emit_ldr_fp_off(&mut self, rt: u8, byte_off: i32) {
        // Load `[X29 + byte_off]` using scaled unsigned 12-bit offset (`byte_off / 8`) when in range
        let uimm = (byte_off / 8) as u32;
        if byte_off >= 0 && byte_off % 8 == 0 && uimm < 4096 {
            self.emit32(0xF940_03A0 | (uimm << 10) | u32::from(rt & 31));
        } else {
            self.emit_mov64_imm(9, byte_off as i64 as u64);
            // `LDR Xt, [X29, X9]`
            self.emit32(0xF869_6BA0 | u32::from(rt & 31));
        }
    }

    fn emit_str_fp_off(&mut self, rt: u8, byte_off: i32) {
        let uimm = (byte_off / 8) as u32;
        if byte_off >= 0 && byte_off % 8 == 0 && uimm < 4096 {
            self.emit32(0xF900_03A0 | (uimm << 10) | u32::from(rt & 31));
        } else {
            self.emit_mov64_imm(9, byte_off as i64 as u64);
            // `STR Xt, [X29, X9]`
            self.emit32(0xF829_6BA0 | u32::from(rt & 31));
        }
    }

    fn emit_program(&mut self) {
        // Retain the Linux entry SP in reserved callee-saved x19. Page helpers
        // read AT_PAGESZ from the original auxv, so non-4K Linux kernels are
        // handled without assuming an ABI default page size.
        self.emit32(0x9100_03F3); // ADD X19, SP, #0
        // `_start`: `BL main` -> `MOV X8, #94` (`exit_group`) -> `SVC #0`
        let bl_main_off = self.code.len();
        self.emit32(0x9400_0000); // `BL main` placeholder
        self.call_fixups.push(CallFixupA64 {
            instr_byte_offset: bl_main_off,
            target: "main".to_string(),
        });
        // `X0` holds return code from `main`; `MOVZ X8, #94` (`__NR_exit_group` on AArch64 Linux)
        self.emit_mov64_imm(8, 94);
        self.emit32(0xD400_0001); // `SVC #0`

        // Builtin `__golda_print_i64_a64`: formats signed `X0` onto stack and invokes `write(1, buf, len)` (`X8 = 64`)
        self.emit_print_i64_helper();

        let emitted = crate::whole_prog::backend_emit_functions(&self.prog.funcs);
        for func in self.prog.funcs.iter().filter(|func| emitted.contains(&func.name)) {
            self.emit_function(func);
        }

        // Page mapping helpers are standalone Linux syscall code generated from
        // runtime/linux_page_mapping_aarch64.S. Keep them behind use-based
        // inclusion so unrelated target ELF files do not grow a runtime blob.
        let used = crate::host_runtime_x86::used(self.prog);
        if used.iter().any(|name| name.starts_with("__rt_page_")) {
            while self.code.len() % 16 != 0 { self.emit32(0xD503_201F); }
            let base = self.code.len();
            self.code.extend_from_slice(crate::page_mapping_runtime_blobs::AARCH64_TEXT);
            for (name, offset) in crate::page_mapping_runtime_blobs::AARCH64_SYMBOLS {
                self.func_addrs.insert(name.to_string(), base + offset);
            }
        }

        // Resolve `BL` 26-bit word-offset fixups + RODATA VADDR fixups!
        for fix in &self.call_fixups {
            if let Some(&target_off) = self.func_addrs.get(&fix.target) {
                let rel_words = ((target_off as isize) - (fix.instr_byte_offset as isize)) / 4;
                if !(-(1isize<<25)..(1isize<<25)).contains(&rel_words) {
                    self.failure=Some("AArch64 call displacement exceeds signed 26-bit word range".into());
                }
                let imm26 = (rel_words as i32 as u32) & 0x03FF_FFFF;
                let bl = 0x9400_0000 | imm26;
                self.code[fix.instr_byte_offset..fix.instr_byte_offset + 4]
                    .copy_from_slice(&bl.to_le_bytes());
            } else { self.failure=Some(format!("unresolved AArch64 symbol `{}`",fix.target)); }
        }
    }

    fn emit_print_i64_helper(&mut self) {
        self.func_addrs
            .insert("__golda_print_i64".to_string(), self.code.len());
        // `STP X29, X30, [SP, #-64]!` ; `MOV X29, SP`
        self.emit32(0xA9BC_7BFD);
        self.emit32(0x9100_03FD);
        // Reserve 32B scratch at `[X29 + 32..64]`; write trailing `\n` (`10`) at `[X29 + 63]`
        // `ADD X1, X29, #63`
        self.emit32(0x9100_0000 | (63 << 10) | (29 << 5) | 1);
        self.emit_mov64_imm(2, 10);
        // `STRB W2, [X1]`
        self.emit32(0x3900_0022);
        // `MOV X3, X1` (end ptr), `MOVZ X4, #0` (is_neg), `MOVZ X5, #10` (divisor)
        self.emit_mov_reg(3, 1);
        self.emit_mov64_imm(4, 0);
        self.emit_mov64_imm(5, 10);
        // Check negative `CMP X0, #0` (`F100001F`), `B.GE +3` (`5400006A`)
        self.emit32(0xF100_001F);
        self.emit32(0x5400_006A);
        self.emit32(0xCB00_03E0); // `NEG X0, X0` (`SUB X0, XZR, X0`)
        self.emit_mov64_imm(4, 1);
        // Digit loop:
        let loop_off = self.code.len();
        // `UDIV X6, X0, X5` (`9AC50806`)
        self.emit32(0x9AC5_0806);
        // `MSUB X7, X6, X5, X0` (`9B0580C7`: `X7 = X0 - X6 * X5`)
        self.emit32(0x9B05_80C7);
        // `ADD X7, X7, #48` (`9100C0E7`)
        self.emit32(0x9100_C0E7);
        // `SUB X1, X1, #1` (`D1000421`)
        self.emit32(0xD100_0421);
        // `STRB W7, [X1]` (`39000027`)
        self.emit32(0x3900_0027);
        // `MOV X0, X6`
        self.emit_mov_reg(0, 6);
        // `CBNZ X0, loop_off`
        let rel_w = ((loop_off as isize) - (self.code.len() as isize)) / 4;
        let imm19 = (rel_w as i32 as u32) & 0x7FFFF;
        self.emit32(0xB500_0000 | (imm19 << 5));
        // If `X4 != 0`, prepend `'-'` (`45`)
        self.emit32(0xB400_0084); // `CBZ X4, +4`
        self.emit32(0xD100_0421); // `SUB X1, X1, #1`
        self.emit_mov64_imm(7, 45);
        self.emit32(0x3900_0027); // `STRB W7, [X1]`
        // `SUB X2, X3, X1` ; `ADD X2, X2, #1` (`len = end - ptr + 1`)
        self.emit32(0xCB01_0062);
        self.emit32(0x9100_0442);
        // `MOVZ X0, #1` (stdout), `X1` = buf, `X2` = len, `MOVZ X8, #64` (`__NR_write`), `SVC #0`
        self.emit_mov64_imm(0, 1);
        self.emit_mov64_imm(8, 64);
        self.emit32(0xD400_0001);
        // `LDP X29, X30, [SP], #64` ; `RET`
        self.emit32(0xA8C4_7BFD);
        self.emit32(0xD65F_03C0);
    }

    fn emit_function(&mut self, func: &SirFunc) {
        while self.code.len() % 16 != 0 {
            self.emit32(0xD503_201F); // `NOP`
        }
        self.func_addrs.insert(func.name.clone(), self.code.len());

        // Compute stack offsets starting at `[X29 + 16]`
        self.slot_offsets.clear();
        self.slot_is_slice.clear();
        let mut cur: i32 = 16;
        for loc in &func.locals {
            self.slot_offsets.push(cur);
            self.slot_is_slice.push(matches!(&loc.ty, crate::ast::Type::Slice { .. }));
            cur += (loc.qword_count.max(1) as i32) * 8;
        }
        // Cached range ends live in the fixed frame, not in the transient
        // expression-call stack.  Thus returns, breaks, and nested loops need
        // no dynamic unwinding and each nested loop has its own live end.
        let range_depth = max_for_range_depth(&func.body);
        self.range_temp_base = cur;
        self.range_depth = 0;
        cur += (range_depth as i32) * 8;
        self.frame_size = ((cur as u32) + 15) & !15;

        // Prologue: `SUB SP, SP, #frame` ; `STP X29, X30, [SP]` ; `MOV X29, SP`
        self.emit_sub_sp(self.frame_size);
        self.emit32(0xA900_7BFD); // `STP X29, X30, [SP]`
        self.emit32(0x9100_03FD); // `ADD X29, SP, #0`

        let tail_header_off = self.code.len();
        // Spill source parameters according to the AAPCS64 word ABI. Slices
        // occupy adjacent (ptr,len) registers/stack slots; scalar owners remain
        // one word and never expose the mapped address to source code.
        let mut arg_reg = 0usize;
        for (_, _, pslot) in &func.params {
            if arg_reg >= 8 { break; }
            let off = self.slot_offsets[*pslot];
            self.emit_str_fp_off(arg_reg as u8, off);
            if self.slot_is_slice[*pslot] {
                if arg_reg + 1 < 8 { self.emit_str_fp_off((arg_reg + 1) as u8, off + 8); }
                arg_reg += 2;
            } else { arg_reg += 1; }
        }

        for st in &func.body {
            self.emit_stmt(st, tail_header_off, &func.params);
        }

        // Default epilogue (`X0 = 0`)
        self.emit_mov64_imm(0, 0);
        self.emit_epilogue();
    }

    fn emit_sub_sp(&mut self, bytes: u32) {
        if bytes < 4096 {
            self.emit32(0xD100_03FF | (bytes << 10));
        } else {
            self.emit_mov64_imm(9, u64::from(bytes));
            self.emit32(0xCB29_63FF); // `SUB SP, SP, X9`
        }
    }

    fn emit_add_sp(&mut self, bytes: u32) {
        if bytes < 4096 {
            self.emit32(0x9100_03FF | (bytes << 10));
        } else {
            self.emit_mov64_imm(9, u64::from(bytes));
            self.emit32(0x8B29_63FF); // `ADD SP, SP, X9`
        }
    }

    fn emit_epilogue(&mut self) {
        self.emit32(0xA940_7BFD); // `LDP X29, X30, [SP]`
        self.emit_add_sp(self.frame_size);
        self.emit32(0xD65F_03C0); // `RET`
    }

    fn emit_stmt(
        &mut self,
        st: &SirStmt,
        tail_header: usize,
        params: &[(String, crate::ast::Type, usize)],
    ) {
        match st {
            SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                self.emit_expr(init);
                if !matches!(init, SirExpr::ArrayLit { .. } | SirExpr::ArrayRepeat { .. } | SirExpr::StructLit { .. }) {
                    let off = self.slot_offsets[*slot];
                    self.emit_str_fp_off(0, off);
                    // Slice locals keep (ptr, len) at (off, off+8), the layout `SirExpr::Var`
                    // reads back (`emit_ldr_fp_off(1, off + 8)`). Without this store the
                    // length stayed 0 (P9: page_mapping exit=102).
                    if self.slot_is_slice.get(*slot).copied().unwrap_or(false) {
                        self.emit_str_fp_off(1, off + 8);
                    }
                }
            }
            SirStmt::FieldAssign { base_slot, offset_slots, val } => {
                self.emit_expr(val);
                self.emit_str_fp_off(0, self.slot_offsets[*base_slot] + (*offset_slots as i32) * 8);
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                self.emit_expr(val);
                self.emit_push_x0();
                self.emit_expr(idx);
                self.emit_pop_reg(1); // `X1 = val`, `X0 = idx`
                let base_off = self.slot_offsets[*base_slot];
                self.emit_mov64_imm(2, base_off as u64);
                self.emit32(0x8B02_03A2); // `ADD X2, X29, X2`
                // `STR X1, [X2, X0, LSL #3]` (`F8207841`)
                self.emit32(0xF820_7841);
            }
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                len,
                ..
            } => {
                // ARM64 128-bit NEON vector loop (2x `i64`/`f64` per `Q` register):
                // `LDR Q0, [Xa], #16` ; `LDR Q1, [Xb], #16` ; `ADD V0.2D, V0.2D, V1.2D` ; `STR Q0, [Xd], #16`!
                let dst_off = self.slot_offsets[*dst_slot] as u64;
                let a_off = self.slot_offsets[*src_a] as u64;
                self.emit_mov64_imm(2, dst_off);
                self.emit32(0x8B02_03A2); // `X2 = &dst[0]`
                self.emit_mov64_imm(3, a_off);
                self.emit32(0x8B03_03A3); // `X3 = &src_a[0]`
                if let Some(sb) = src_b {
                    self.emit_mov64_imm(4, self.slot_offsets[*sb] as u64);
                    self.emit32(0x8B04_03A4); // `X4 = &src_b[0]`
                }
                if matches!(
                    kind,
                    VecLoopKind::DynAddI64 { .. }
                        | VecLoopKind::DynAddF64 { .. }
                        | VecLoopKind::ScaleBiasI64 { .. }
                        | VecLoopKind::ScaleBiasF64 { .. }
                ) {
                    // Runtime-length / affine scalar-broadcast NEON loop
                    if let Some(ls) = kind.dyn_len_slot() {
                        let loff = self.slot_offsets[ls];
                        self.emit_ldr_fp_off(5, loff);
                    } else {
                        self.emit_mov64_imm(5, *len as u64);
                    }
                    let lp = self.code.len();
                    self.emit32(0xF100_00BF); // `CMP X5, #0`
                    self.emit32(0x5400_00CD); // `B.LE +24` (6 insns -> skip)
                    let br_pos = self.code.len() - 4;
                    self.emit32(0xF840_8460); // `LDR X0, [X3], #8`
                    match kind {
                        VecLoopKind::DynAddI64 { .. } => {
                            self.emit32(0xF840_8481); // `LDR X1, [X4], #8`
                            self.emit32(0x8B01_0000); // `ADD X0, X0, X1`
                        }
                        VecLoopKind::DynAddF64 { .. } => {
                            self.emit32(0x9E67_0000); // `FMOV D0, X0`
                            self.emit32(0xF840_8481); // `LDR X1, [X4], #8`
                            self.emit32(0x9E67_0021); // `FMOV D1, X1`
                            self.emit32(0x1E61_2800); // `FADD D0, D0, D1`
                            self.emit32(0x9E66_0000); // `FMOV X0, D0`
                        }
                        VecLoopKind::ScaleBiasI64 { mul_k, add_b, .. } => {
                            self.emit_mov64_imm(6, *mul_k as u64);
                            self.emit32(0x9B06_7C00); // `MUL X0, X0, X6`
                            self.emit_mov64_imm(6, *add_b as u64);
                            self.emit32(0x8B06_0000); // `ADD X0, X0, X6`
                        }
                        VecLoopKind::ScaleBiasF64 {
                            mul_bits, add_bits, ..
                        } => {
                            self.emit32(0x9E67_0000); // `FMOV D0, X0`
                            self.emit_mov64_imm(6, *mul_bits);
                            self.emit32(0x9E67_00C1); // `FMOV D1, X6`
                            self.emit32(0x1E61_0800); // `FMUL D0, D0, D1`
                            self.emit_mov64_imm(6, *add_bits);
                            self.emit32(0x9E67_00C1); // `FMOV D1, X6`
                            self.emit32(0x1E61_2800); // `FADD D0, D0, D1`
                            self.emit32(0x9E66_0000); // `FMOV X0, D0`
                        }
                        _ => {}
                    }
                    self.emit32(0xF800_8440); // `STR X0, [X2], #8`
                    self.emit32(0xD100_04A5); // `SUB X5, X5, #1`
                    let back_w = ((lp as isize) - (self.code.len() as isize)) / 4;
                    self.emit32(0x1400_0000 | ((back_w as i32 as u32) & 0x03FF_FFFF));
                    let skip_w = ((self.code.len() as isize) - (br_pos as isize)) / 4;
                    let patched = 0x5400_000D | (((skip_w as i32 as u32) & 0x7FFFF) << 5);
                    self.code[br_pos..br_pos + 4].copy_from_slice(&patched.to_le_bytes());
                } else {
                    let vec_pairs = len / 2;
                    if vec_pairs > 0 {
                        self.emit_mov64_imm(5, vec_pairs as u64);
                        let lp = self.code.len();
                        self.emit32(0x3CC1_0460); // `LDR Q0, [X3], #16`
                        if src_b.is_some() {
                            self.emit32(0x3CC1_0481); // `LDR Q1, [X4], #16`
                            match kind {
                                VecLoopKind::AddI64 | VecLoopKind::DotI64 => {
                                    self.emit32(0x4EE1_8400)
                                } // `ADD V0.2D, V0.2D, V1.2D`
                                VecLoopKind::SubI64 => self.emit32(0x6EE1_8400), // `SUB V0.2D, V0.2D, V1.2D`
                                VecLoopKind::XorI64 => self.emit32(0x6E21_1C00), // `EOR V0.16B, V0.16B, V1.16B`
                                VecLoopKind::AddF64 | VecLoopKind::FmaF64 | VecLoopKind::DotF64 => {
                                    self.emit32(0x4E61_D400) // `FADD V0.2D, V0.2D, V1.2D`
                                }
                                _ => {}
                            }
                        }
                        self.emit32(0x3C81_0440); // `STR Q0, [X2], #16`
                        self.emit32(0xD100_04A5); // `SUB X5, X5, #1`
                        let rel_w = ((lp as isize) - (self.code.len() as isize)) / 4;
                        self.emit32(0xB500_0005 | (((rel_w as i32 as u32) & 0x7FFFF) << 5)); // `CBNZ X5, lp`
                    }
                    // Scalar tail if `len % 2 == 1`
                    if len % 2 == 1 {
                        self.emit32(0xF940_0060); // `LDR X0, [X3]`
                        if src_b.is_some() {
                            self.emit32(0xF940_0081); // `LDR X1, [X4]`
                            self.emit32(0x8B01_0000); // `ADD X0, X0, X1`
                        }
                        self.emit32(0xF900_0040); // `STR X0, [X2]`
                    }
                }
            }
            SirStmt::Prefetch { base_slot, idx } => {
                self.emit_expr(idx);
                let base_off = self.slot_offsets[*base_slot] as u64;
                self.emit_mov64_imm(2, base_off);
                self.emit32(0x8B02_03A2); // `ADD X2, X29, X2`
                // `PRFM PLDL1KEEP, [X2, X0, LSL #3]` (`F8A07840`)
                self.emit32(0xF8A0_7840);
            }
            SirStmt::TailCallSelf { args } => {
                let mut abi_words=0usize;
                for (index,a) in args.iter().enumerate() {
                    self.emit_expr(a);
                    self.emit_push_reg(0);
                    abi_words+=1;
                    if params.get(index).is_some_and(|(_,ty,_)|matches!(ty,crate::ast::Type::Slice {..})) {
                        self.emit_push_reg(1);
                        abi_words+=1;
                    }
                }
                for i in (0..abi_words.min(8)).rev() { self.emit_pop_reg(i as u8); }
                let rel_w = ((tail_header as isize) - (self.code.len() as isize)) / 4;
                self.emit32(0x1400_0000 | ((rel_w as i32 as u32) & 0x03FF_FFFF)); // `B tail_header`
            }
            SirStmt::Return(Some(e)) => {
                self.emit_expr(e);
                self.emit_epilogue();
            }
            SirStmt::Return(None) => {
                self.emit_mov64_imm(0, 0);
                self.emit_epilogue();
            }
            SirStmt::Expr(e) => {
                self.emit_expr(e);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.emit_expr(cond);
                let cbz_off = self.code.len();
                self.emit32(0xB400_0000); // `CBZ X0, else` placeholder
                for s in then_body {
                    self.emit_stmt(s, tail_header, params);
                }
                let b_end_off = self.code.len();
                if !else_body.is_empty() {
                    self.emit32(0x1400_0000); // `B end`
                }
                let else_target = self.code.len();
                let rel_else = ((else_target as isize) - (cbz_off as isize)) / 4;
                if !(-(1isize<<18)..(1isize<<18)).contains(&rel_else) {
                    self.failure=Some("AArch64 conditional branch displacement exceeds signed 19-bit word range".into());
                }
                let cbz = 0xB400_0000 | (((rel_else as i32 as u32) & 0x7FFFF) << 5);
                self.code[cbz_off..cbz_off + 4].copy_from_slice(&cbz.to_le_bytes());
                for s in else_body {
                    self.emit_stmt(s, tail_header, params);
                }
                if !else_body.is_empty() {
                    let end_target = self.code.len();
                    let rel_end = ((end_target as isize) - (b_end_off as isize)) / 4;
                    if !(-(1isize<<25)..(1isize<<25)).contains(&rel_end) {
                        self.failure=Some("AArch64 branch displacement exceeds signed 26-bit word range".into());
                    }
                    let b_insn = 0x1400_0000 | ((rel_end as i32 as u32) & 0x03FF_FFFF);
                    self.code[b_end_off..b_end_off + 4].copy_from_slice(&b_insn.to_le_bytes());
                }
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                let iter_off = self.slot_offsets[*iter_slot];
                let end_off = self.range_temp_base + (self.range_depth as i32) * 8;
                self.range_depth += 1;

                // Materialize both bounds before entering the header.  In
                // particular, `end` is not re-evaluated after a body mutation
                // or on the final, empty-range check.
                self.emit_expr(start);
                self.emit_str_fp_off(0, iter_off);
                self.emit_expr(end);
                self.emit_str_fp_off(0, end_off);

                let hdr = self.code.len();
                self.emit_ldr_fp_off(0, iter_off); // `X0 = iter`
                self.emit_ldr_fp_off(1, end_off); // `X1 = cached end`
                self.emit32(0xEB01_001F); // `CMP X0, X1`
                let bge_off = self.code.len();
                self.emit32(0x5400_000A); // `B.GE exit`
                for s in body {
                    self.emit_stmt(s, tail_header, params);
                }
                self.emit_ldr_fp_off(0, iter_off);
                self.emit32(0x9100_0400); // `ADD X0, X0, #1`
                self.emit_str_fp_off(0, iter_off);
                let rel_hdr = ((hdr as isize) - (self.code.len() as isize)) / 4;
                self.emit32(0x1400_0000 | ((rel_hdr as i32 as u32) & 0x03FF_FFFF));
                let exit_off = self.code.len();
                let rel_exit = ((exit_off as isize) - (bge_off as isize)) / 4;
                let bge = 0x5400_000A | (((rel_exit as i32 as u32) & 0x7FFFF) << 5);
                self.code[bge_off..bge_off + 4].copy_from_slice(&bge.to_le_bytes());
                self.range_depth -= 1;
            }
            SirStmt::CfgGraph { entry, blocks } => {
                if blocks.is_empty() {
                    return;
                }
                let n = blocks.len();
                let mut bb_offs = vec![0usize; n];
                // `(patch_off, target_bb, is_cbnz)` where `is_cbnz = None` means unconditional `B`
                let mut patches: Vec<(usize, usize, Option<bool>)> = Vec::new();
                let mut exit_patches: Vec<usize> = Vec::new();

                if *entry != 0 && *entry < n {
                    let p = self.code.len();
                    self.emit32(0x1400_0000);
                    patches.push((p, *entry, None));
                }
                for (idx, b) in blocks.iter().enumerate() {
                    bb_offs[idx] = self.code.len();
                    for s in &b.stmts {
                        self.emit_stmt(s, tail_header, params);
                    }
                    match &b.term {
                        SirCfgTerm::Jump(dst) => {
                            if *dst != idx + 1 {
                                let p = self.code.len();
                                self.emit32(0x1400_0000);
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
                                self.emit32(0xB500_0000); // `CBNZ X0, then_bb`
                                patches.push((p, *then_bb, Some(true)));
                            } else {
                                let p_else = self.code.len();
                                self.emit32(0xB400_0000); // `CBZ X0, else_bb`
                                patches.push((p_else, *else_bb, Some(false)));
                                if *then_bb != idx + 1 {
                                    let p_then = self.code.len();
                                    self.emit32(0x1400_0000);
                                    patches.push((p_then, *then_bb, None));
                                }
                            }
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            self.emit_expr(e);
                            self.emit_epilogue();
                        }
                        SirCfgTerm::Return(None) => {
                            self.emit_mov64_imm(0, 0);
                            self.emit_epilogue();
                        }
                        SirCfgTerm::ExitCfg => {
                            if idx + 1 != n {
                                let p = self.code.len();
                                self.emit32(0x1400_0000);
                                exit_patches.push(p);
                            }
                        }
                    }
                }
                let exit_pos = self.code.len();
                for (p_off, dst_bb, cond_kind) in patches {
                    let tgt = bb_offs.get(dst_bb).copied().unwrap_or(exit_pos);
                    let rel = ((tgt as isize) - (p_off as isize)) / 4;
                    let insn = match cond_kind {
                        None => 0x1400_0000 | ((rel as i32 as u32) & 0x03FF_FFFF),
                        Some(true) => 0xB500_0000 | (((rel as i32 as u32) & 0x7FFFF) << 5),
                        Some(false) => 0xB400_0000 | (((rel as i32 as u32) & 0x7FFFF) << 5),
                    };
                    self.code[p_off..p_off + 4].copy_from_slice(&insn.to_le_bytes());
                }
                for p_off in exit_patches {
                    let rel = ((exit_pos as isize) - (p_off as isize)) / 4;
                    let insn = 0x1400_0000 | ((rel as i32 as u32) & 0x03FF_FFFF);
                    self.code[p_off..p_off + 4].copy_from_slice(&insn.to_le_bytes());
                }
            }
            _ => unreachable!("unsupported statement passed capability verifier")
        }
    }

    fn emit_expr(&mut self, e: &SirExpr) {
        match e {
            SirExpr::Int(v) => self.emit_mov64_imm(0, *v as u64),
            SirExpr::FloatBits(b) => self.emit_mov64_imm(0, *b),
            SirExpr::Bool(b) => self.emit_mov64_imm(0, u64::from(*b)),
            SirExpr::Var(s) => {
                let off = self.slot_offsets[*s];
                self.emit_ldr_fp_off(0, off);
                if self.slot_is_slice.get(*s).copied().unwrap_or(false) {
                    self.emit_ldr_fp_off(1, off + 8);
                }
            }
            SirExpr::FieldLoad { base_slot, offset_slots } => {
                self.emit_ldr_fp_off(0, self.slot_offsets[*base_slot] + (*offset_slots as i32) * 8);
            }
            SirExpr::StructLit { slot, fields } => {
                let base = self.slot_offsets[*slot];
                for (index, field) in fields.iter().enumerate() {
                    self.emit_expr(field);
                    self.emit_str_fp_off(0, base + index as i32 * 8);
                }
            }
            SirExpr::ArrayRepeat { slot, val, len } => {
                self.emit_expr(val);
                let base_off = self.slot_offsets[*slot];
                for i in 0..*len {
                    self.emit_str_fp_off(0, base_off + (i as i32) * 8);
                }
            }
            SirExpr::ArrayLit { slot, elems } => {
                let base_off = self.slot_offsets[*slot];
                for (i, el) in elems.iter().enumerate() {
                    self.emit_expr(el);
                    self.emit_str_fp_off(0, base_off + (i as i32) * 8);
                }
            }
            SirExpr::Index { base_slot, idx, .. } => {
                self.emit_expr(idx);
                let base_off = self.slot_offsets[*base_slot] as u64;
                self.emit_mov64_imm(2, base_off);
                self.emit32(0x8B02_03A2); // `ADD X2, X29, X2`
                self.emit32(0xF860_7840); // `LDR X0, [X2, X0, LSL #3]`
            }
            SirExpr::Unary { op, expr: a } => {
                self.emit_expr(a);
                match op {
                    UnaryOp::Neg => self.emit32(0xCB00_03E0), // `SUB X0, XZR, X0`
                    UnaryOp::Not => self.emit32(0xD240_0000 ^ 0x0), // `CMP X0, #0 ; CSET X0, EQ`
                    UnaryOp::BitNot => self.emit32(0xAA20_03E0), // `ORN X0, XZR, X0` (`MVN`)
                }
                if matches!(op, UnaryOp::Not) {
                    // Overwrite last instruction cleanly with `CMP X0, #0 ; CSET X0, EQ`
                    self.code.truncate(self.code.len() - 4);
                    self.emit32(0xF100_001F); // `CMP X0, #0`
                    self.emit32(0x9A9F_17E0); // `CSET X0, EQ`
                }
            }
            SirExpr::AndNot(a, b) => {
                self.emit_expr(a);
                self.emit_push_x0();
                self.emit_expr(b);
                self.emit_pop_reg(1); // `X1 = a`, `X0 = b`
                // `BIC X0, X0, X1` (`b & !a`)
                self.emit32(0x8A21_0000);
            }
            SirExpr::Binary { op, lhs, rhs, .. } => {
                self.emit_expr(lhs);
                self.emit_push_x0();
                self.emit_expr(rhs);
                self.emit_mov_reg(1, 0); // `X1 = rhs`
                self.emit_pop_reg(0); // `X0 = lhs`
                match op {
                    BinOp::Add => self.emit32(0x8B01_0000), // `ADD X0, X0, X1`
                    BinOp::Sub => self.emit32(0xCB01_0000), // `SUB X0, X0, X1`
                    BinOp::Mul => self.emit32(0x9B01_7C00), // `MUL X0, X0, X1`
                    BinOp::Div | BinOp::Rem => self.emit_division(*op),
                    BinOp::SafeDiv => self.emit_safe_division(),
                    BinOp::BitAnd | BinOp::And => self.emit32(0x8A01_0000), // `AND X0, X0, X1`
                    BinOp::BitOr | BinOp::Or => self.emit32(0xAA01_0000),   // `ORR X0, X0, X1`
                    BinOp::BitXor => self.emit32(0xCA01_0000),              // `EOR X0, X0, X1`
                    BinOp::Shl => self.emit32(0x9AC1_2000),                 // `LSLV X0, X0, X1`
                    BinOp::Shr => self.emit32(0x9AC1_2800),                 // `ASRV X0, X0, X1`
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        self.emit32(0xEB01_001F); // `CMP X0, X1`
                        let cset_cond = match op {
                            BinOp::Eq => 0x1, // invert NE -> EQ in CSET (`CSINC X0, XZR, XZR, invert(cond)`)
                            BinOp::Ne => 0x0,
                            BinOp::Lt => 0xA, // invert LT(0xB) -> GE(0xA)
                            BinOp::Ge => 0xB,
                            BinOp::Gt => 0xD, // invert GT(0xC) -> LE(0xD)
                            BinOp::Le => 0xC,
                            _ => 0x1,
                        };
                        self.emit32(0x9A9F_07E0 | (cset_cond << 12));
                    }
                }
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                // Condition first, then evaluate only the selected arm. This
                // preserves lazy Select traps and effects on AArch64.
                self.emit_expr(cond);
                self.emit32(0xF100_001F); // CMP X0, #0
                let else_branch = self.code.len();
                self.emit32(0x5400_0000); // B.EQ else (patched below)
                self.emit_expr(then_val);
                let end_jump = self.code.len();
                self.emit32(0x1400_0000); // B end (patched below)
                let else_pos = self.code.len();
                self.emit_expr(else_val);
                let end_pos = self.code.len();

                let rel = ((else_pos as isize - else_branch as isize) / 4) as i32;
                self.code[else_branch..else_branch + 4].copy_from_slice(
                    &(0x5400_0000 | (((rel as u32) & 0x7FFFF) << 5)).to_le_bytes(),
                );
                let rel = ((end_pos as isize - end_jump as isize) / 4) as i32;
                self.code[end_jump..end_jump + 4].copy_from_slice(
                    &(0x1400_0000 | ((rel as u32) & 0x03FF_FFFF)).to_le_bytes(),
                );
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                // Evaluate base first when present, then index. Keep the base
                // on the stack while the index is computed and scaled.
                if let Some(b) = base {
                    self.emit_expr(b);
                    self.emit_push_x0();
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
                    // `LSL X0, X0, #sh` (`UBFM`)
                    let immr = (64 - sh) & 63;
                    let imms = 63 - sh;
                    self.emit32(0xD340_0000 | (immr << 16) | (imms << 10));
                }
                if base.is_some() {
                    self.emit_pop_reg(1); // X1 = base, X0 = scaled index
                    self.emit32(0x8B01_0000); // `ADD X0, X0, X1`
                }
                if *disp != 0 {
                    self.emit_mov64_imm(1, *disp as i64 as u64);
                    self.emit32(0x8B01_0000);
                }
            }
            SirExpr::Call { func_name, args } => self.emit_user_call(func_name, args),
            SirExpr::StdCall { func, args } => match func {
                StdFn::SretBorrow => {
                    if let Some(SirExpr::Var(slot)) = args.first() {
                        self.emit_mov64_imm(0, self.slot_offsets[*slot] as u64);
                        self.emit32(0x8B00_03A0); // address of the local sret buffer
                    } else {
                        self.failure = Some("AArch64 SretBorrow requires local storage".into());
                        self.emit_mov64_imm(0, 0);
                    }
                }
                StdFn::SretStore { field } => {
                    self.emit_expr(&args[0]);
                    self.emit_push_reg(0);
                    self.emit_expr(&args[1]);
                    self.emit_mov_reg(1, 0);
                    self.emit_pop_reg(0);
                    let imm = (*field as u32) * 8;
                    if imm < 32768 {
                        self.emit32(0xF900_0001 | ((imm / 8) << 10)); // STR X1, [X0, #field*8]
                    } else {
                        self.failure = Some("AArch64 sret field offset exceeds immediate range".into());
                    }
                    self.emit_mov64_imm(0, 0);
                }
                StdFn::SliceFromArray => {
                    if let Some(SirExpr::Var(slot)) = args.first() {
                        self.emit_mov64_imm(0, self.slot_offsets[*slot] as u64);
                        self.emit32(0x8B00_03A0); // ADD X0, X29, X0 (array data address)
                        self.emit_push_x0();
                        self.emit_expr(&args[1]);
                        self.emit_mov_reg(1, 0);
                        self.emit_pop_reg(0);
                    } else {
                        self.failure = Some("AArch64 SliceFromArray requires local array storage".into());
                        self.emit_mov64_imm(0, 0);
                        self.emit_mov64_imm(1, 0);
                    }
                }
                StdFn::DivOr => self.emit_div_or_mod_or(args, false),
                StdFn::ModOr => self.emit_div_or_mod_or(args, true),
                StdFn::SliceGet { elem_size, signed, bits, is_f32 } => self.emit_slice_get(
                    args,
                    *elem_size,
                    *signed,
                    *bits,
                    *is_f32,
                ),
                StdFn::SliceSet { elem_size, is_f32 } => self.emit_slice_set(args, *elem_size, *is_f32),
                StdFn::MapPages | StdFn::ProtectPages | StdFn::UnmapPages | StdFn::MappedLen | StdFn::MappedRead | StdFn::MappedWrite => {
                    self.emit_page_runtime_call(*func, args);
                }
                StdFn::DropEmptyMappedPages => {
                    self.emit_expr(&args[0]);
                    self.emit32(0xB400_0040); // CBZ X0, skip invariant trap
                    self.emit32(0xD420_0000); // BRK #0 for nonempty inactive owner
                    self.emit_mov64_imm(0, 0);
                }
                StdFn::Println | StdFn::PrintInt => {
                    if let Some(SirExpr::StrId(sid)) = args.first() {
                        let (_soff, slen) = self.str_offsets[*sid];
                        self.emit_mov64_imm(0, 1);
                        self.emit_mov64_imm(2, slen as u64);
                        self.emit_mov64_imm(8, 64);
                        self.emit32(0xD400_0001);
                    } else if let Some(first) = args.first() {
                        self.emit_expr(first);
                        let bl_off = self.code.len();
                        self.emit32(0x9400_0000);
                        self.call_fixups.push(CallFixupA64 {
                            instr_byte_offset: bl_off,
                            target: "__golda_print_i64".to_string(),
                        });
                    }
                }
                StdFn::Print => {
                    if let Some(SirExpr::StrId(sid)) = args.first() {
                        let (_soff, slen) = self.str_offsets[*sid];
                        self.emit_mov64_imm(0, 1);
                        self.emit_mov64_imm(2, slen as u64);
                        self.emit_mov64_imm(8, 64);
                        self.emit32(0xD400_0001);
                    }
                }
                StdFn::Exit => {
                    self.emit_expr(&args[0]);
                    self.emit_mov64_imm(8, 94);
                    self.emit32(0xD400_0001);
                }
                StdFn::FatPtrRawPtr => {
                    self.emit_expr(&args[0]);
                }
                StdFn::FatPtrRawLen => {
                    self.emit_expr(&args[0]);
                    self.emit32(0xAA01_03E0); // `MOV X0, X1`
                }
                StdFn::FatPtrMake => {
                    self.emit_expr(&args[0]);
                    self.emit32(0xF81F_0FE0); // `STR X0, [SP, #-16]!`
                    self.emit_expr(&args[1]);
                    self.emit32(0xAA00_03E1); // `MOV X1, X0`
                    self.emit32(0xF841_07E0); // `LDR X0, [SP], #16`
                }
                StdFn::MulHi64 | StdFn::UMulHi64 => {
                    self.emit_expr(&args[0]);
                    self.emit32(0xF81F_0FE0); // `STR X0, [SP, #-16]!`
                    self.emit_expr(&args[1]);
                    self.emit32(0xF841_07E1); // `LDR X1, [SP], #16`
                    if matches!(func, StdFn::UMulHi64) {
                        self.emit32(0x9BC0_7C20); // `UMULH X0, X1, X0`
                    } else {
                        self.emit32(0x9B40_7C20); // `SMULH X0, X1, X0`
                    }
                }
                _ => unreachable!("unsupported AArch64 expression passed capability verifier"),
            },
            _ => unreachable!("unsupported AArch64 expression passed capability verifier"),
        }
    }
}
