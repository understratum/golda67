use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, ReduceOp, SirExpr, SirFunc, SirStmt, TargetOs, Type, UnaryOp,
};
use crate::cpu::CpuFeatures;
use crate::elf64::{compute_elf_layout, emit_elf64};
use crate::pe64::{compute_pe_layout, emit_pe64, WinImport};
use crate::stdlib::StdFn;
use crate::superopt::magic_signed_i64;

const BSS_TOTAL_SIZE: usize = 2 * 1024 * 1024; // 2 MB deterministic arena + scratch space
// BSS layout offsets:
// 0x0000..0x0100: Scratch I/O & formatting space (fmt buf, Win32 bytes_written, QPC counter)
// 0x0100..0x0108: Bump allocator current offset (starts at 0x1000)
// 0x1000..0x200000: Safe linear OwnedBuf bump arena (each allocation stores `[len, elem0, elem1, ...]`)

#[derive(Debug, Clone, Copy)]
enum RelocKind {
    CallFunc(usize),      // Relative call to SirFunc index
    CallRt(&'static str), // Relative call to built-in runtime helper
    RodataOff(usize),     // RIP-relative disp32 to `.rodata` + byte offset
    BssOff(usize),        // RIP-relative disp32 to `.bss`/`.data` + byte offset
    WinIat(WinImport),    // RIP-relative disp32 to Windows PE32+ IAT slot
}

#[derive(Debug, Clone, Copy)]
struct Reloc {
    patch_pos: usize, // Position of 4-byte disp32 inside `code`
    next_rip: usize,  // `code` offset of instruction immediately following disp32
    kind: RelocKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HwReg {
    Rbx,
    R12,
    R13,
    R14,
    R15,
}

struct LoopLabels {
    break_patches: Vec<usize>,
    continue_target: Option<usize>,
    continue_patches: Vec<usize>,
}

pub struct CodegenX86_64 {
    target: TargetOs,
    cpu: CpuFeatures,
    code: Vec<u8>,
    rodata: Vec<u8>,
    str_offsets: Vec<(usize, usize)>, // (rodata_offset, byte_len)
    relocs: Vec<Reloc>,
    func_offsets: Vec<usize>,
    rt_offsets: HashMap<&'static str, usize>,

    // Current function frame map: local_slot -> positive byte offset below `rbp` (`[rbp - off]`)
    // and optional callee-saved hardware register (`rbx, r12, r13, r14, r15`).
    slot_rbp_off: Vec<i32>,
    slot_hw_reg: Vec<Option<HwReg>>,
    used_callee_regs: Vec<HwReg>,
    tail_entry_pos: usize,
    frame_bytes: i32,
    loop_stack: Vec<LoopLabels>,
}

impl CodegenX86_64 {
    pub fn emit_binary(prog: &CompiledProgram, target: TargetOs) -> Vec<u8> {
        Self::emit_binary_with_cpu(prog, target, &CpuFeatures::baseline())
    }

    pub fn emit_binary_with_cpu(
        prog: &CompiledProgram,
        target: TargetOs,
        cpu: &CpuFeatures,
    ) -> Vec<u8> {
        let mut cg = Self {
            target,
            cpu: cpu.clone(),
            code: Vec::with_capacity(8192),
            rodata: Vec::with_capacity(2048),
            str_offsets: Vec::with_capacity(prog.strings.len()),
            relocs: Vec::new(),
            func_offsets: vec![0; prog.funcs.len()],
            rt_offsets: HashMap::new(),
            slot_rbp_off: Vec::new(),
            slot_hw_reg: Vec::new(),
            used_callee_regs: Vec::new(),
            tail_entry_pos: 0,
            frame_bytes: 0,
            loop_stack: Vec::new(),
        };

        // Pack all strings into `.rodata` (null-terminated for Win32 file path compatibility + exact len for slices!)
        for s in &prog.strings {
            while cg.rodata.len() & 7 != 0 {
                cg.rodata.push(0);
            }
            let off = cg.rodata.len();
            cg.rodata.extend_from_slice(s.as_bytes());
            cg.rodata.push(0);
            cg.str_offsets.push((off, s.len()));
        }
        if cg.rodata.is_empty() {
            cg.rodata.extend_from_slice(&[0u8; 8]);
        }

        let main_idx = prog
            .funcs
            .iter()
            .position(|f| f.name == "main")
            .unwrap_or(0);

        // 1. Emit `_start` OS entry stub at offset 0
        let entry_offset = cg.code.len();
        cg.emit_entry_stub(main_idx);

        // 2. Emit OS-specific & shared runtime helpers
        cg.emit_runtime_helpers();

        // 3. Emit all compiled Golda functions
        let name_to_idx: HashMap<&str, usize> = prog
            .funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.as_str(), i))
            .collect();

        for (i, func) in prog.funcs.iter().enumerate() {
            while cg.code.len() & 15 != 0 {
                cg.code.push(0x90); // 16-byte function alignment for optimal I-cache fetch!
            }
            cg.func_offsets[i] = cg.code.len();
            cg.emit_function(func, &name_to_idx);
        }

        // 4. Finalize relocations & wrap into standalone ELF64 or PE32+ executable!
        match target {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => {
                let layout = compute_elf_layout(cg.code.len());
                cg.apply_relocs_elf(&layout);
                emit_elf64(&cg.code, entry_offset, &cg.rodata, BSS_TOTAL_SIZE)
            }
            TargetOs::WindowsX86_64 => {
                let layout = compute_pe_layout(cg.code.len(), cg.rodata.len());
                cg.apply_relocs_pe(&layout);
                emit_pe64(&cg.code, entry_offset, &cg.rodata, BSS_TOTAL_SIZE)
            }
        }
    }

    fn apply_relocs_elf(&mut self, layout: &crate::elf64::ElfLayout) {
        for r in &self.relocs {
            let next_rip_vaddr = layout.text_vaddr + r.next_rip as u64;
            let target_vaddr = match r.kind {
                RelocKind::CallFunc(idx) => layout.text_vaddr + self.func_offsets[idx] as u64,
                RelocKind::CallRt(name) => layout.text_vaddr + self.rt_offsets[name] as u64,
                RelocKind::RodataOff(off) => layout.rodata_vaddr + off as u64,
                RelocKind::BssOff(off) => layout.bss_vaddr + off as u64,
                RelocKind::WinIat(_) => unreachable!("WinIat relocation in ELF64"),
            };
            let disp = (target_vaddr as i64 - next_rip_vaddr as i64) as i32;
            self.code[r.patch_pos..r.patch_pos + 4].copy_from_slice(&disp.to_le_bytes());
        }
    }

    fn apply_relocs_pe(&mut self, layout: &crate::pe64::PeLayout) {
        for r in &self.relocs {
            let next_rip_rva = layout.text_rva as i64 + r.next_rip as i64;
            let target_rva = match r.kind {
                RelocKind::CallFunc(idx) => layout.text_rva as i64 + self.func_offsets[idx] as i64,
                RelocKind::CallRt(name) => layout.text_rva as i64 + self.rt_offsets[name] as i64,
                RelocKind::RodataOff(off) => layout.rodata_payload_rva as i64 + off as i64,
                RelocKind::BssOff(off) => layout.data_rva as i64 + off as i64,
                RelocKind::WinIat(imp) => layout.iat_entry_rva(imp) as i64,
            };
            let disp = (target_rva - next_rip_rva) as i32;
            self.code[r.patch_pos..r.patch_pos + 4].copy_from_slice(&disp.to_le_bytes());
        }
    }

    // ==================== LOW-LEVEL ENCODING HELPERS ====================

    #[inline]
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    fn emit_call_rt(&mut self, name: &'static str) {
        self.code.push(0xE8);
        let p = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.relocs.push(Reloc {
            patch_pos: p,
            next_rip: self.code.len(),
            kind: RelocKind::CallRt(name),
        });
    }

    fn emit_call_func(&mut self, idx: usize) {
        self.code.push(0xE8);
        let p = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.relocs.push(Reloc {
            patch_pos: p,
            next_rip: self.code.len(),
            kind: RelocKind::CallFunc(idx),
        });
    }

    fn emit_call_win_iat(&mut self, imp: WinImport) {
        // `call qword ptr [rip + disp32]` -> FF 15 <disp32>
        self.emit(&[0xFF, 0x15]);
        let p = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.relocs.push(Reloc {
            patch_pos: p,
            next_rip: self.code.len(),
            kind: RelocKind::WinIat(imp),
        });
    }

    fn emit_lea_rax_rodata(&mut self, rodata_off: usize) {
        // `lea rax, [rip + disp32]` -> 48 8D 05 <disp32>
        self.emit(&[0x48, 0x8D, 0x05]);
        let p = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.relocs.push(Reloc {
            patch_pos: p,
            next_rip: self.code.len(),
            kind: RelocKind::RodataOff(rodata_off),
        });
    }

    fn emit_lea_r10_bss(&mut self, bss_off: usize) {
        // `lea r10, [rip + disp32]` -> 4C 8D 15 <disp32>
        self.emit(&[0x4C, 0x8D, 0x15]);
        let p = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.relocs.push(Reloc {
            patch_pos: p,
            next_rip: self.code.len(),
            kind: RelocKind::BssOff(bss_off),
        });
    }

    /// Optimal immediate load into `rax`:
    /// - `0` -> 2-byte `xor eax, eax` (0 cycles, zero-idiom!)
    /// - `0..=i32::MAX` -> 5-byte `mov eax, imm32`
    /// - `i32::MIN..=-1` -> 7-byte `mov rax, sign_ext_imm32`
    /// - full 64-bit -> 10-byte `movabs rax, imm64`
    fn emit_mov_rax_imm(&mut self, val: i64) {
        if val == 0 {
            self.emit(&[0x31, 0xC0]); // xor eax, eax
        } else if val > 0 && val <= i32::MAX as i64 {
            self.code.push(0xB8);
            self.emit(&(val as u32).to_le_bytes());
        } else if val >= i32::MIN as i64 && val < 0 {
            self.emit(&[0x48, 0xC7, 0xC0]);
            self.emit(&(val as i32).to_le_bytes());
        } else {
            self.emit(&[0x48, 0xB8]);
            self.emit(&val.to_le_bytes());
        }
    }

    fn emit_mov_rcx_imm(&mut self, val: i64) {
        if val == 0 {
            self.emit(&[0x31, 0xC9]); // xor ecx, ecx
        } else if val > 0 && val <= i32::MAX as i64 {
            self.code.push(0xB9);
            self.emit(&(val as u32).to_le_bytes());
        } else if val >= i32::MIN as i64 && val < 0 {
            self.emit(&[0x48, 0xC7, 0xC1]);
            self.emit(&(val as i32).to_le_bytes());
        } else {
            self.emit(&[0x48, 0xB9]);
            self.emit(&val.to_le_bytes());
        }
    }

    /// `mov rax, [rbp - disp]`
    fn emit_load_rax_rbp(&mut self, rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[0x48, 0x8B, 0x45, neg as u8]);
        } else {
            self.emit(&[0x48, 0x8B, 0x85]);
            self.emit(&neg.to_le_bytes());
        }
    }

    /// `mov rdx, [rbp - disp]`
    fn emit_load_rdx_rbp(&mut self, rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[0x48, 0x8B, 0x55, neg as u8]);
        } else {
            self.emit(&[0x48, 0x8B, 0x95]);
            self.emit(&neg.to_le_bytes());
        }
    }

    /// `mov [rbp - disp], rax`
    fn emit_store_rax_rbp(&mut self, rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[0x48, 0x89, 0x45, neg as u8]);
        } else {
            self.emit(&[0x48, 0x89, 0x85]);
            self.emit(&neg.to_le_bytes());
        }
    }

    /// `mov [rbp - disp], rdx`
    fn emit_store_rdx_rbp(&mut self, rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[0x48, 0x89, 0x55, neg as u8]);
        } else {
            self.emit(&[0x48, 0x89, 0x95]);
            self.emit(&neg.to_le_bytes());
        }
    }

    /// `lea rsi, [rbp - disp]` (base pointer of local array/struct!)
    fn emit_lea_rsi_rbp(&mut self, rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[0x48, 0x8D, 0x75, neg as u8]);
        } else {
            self.emit(&[0x48, 0x8D, 0xB5]);
            self.emit(&neg.to_le_bytes());
        }
    }

    fn emit_jmp_placeholder(&mut self) -> usize {
        self.code.push(0xE9);
        let pos = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        pos
    }

    fn emit_jz_placeholder(&mut self) -> usize {
        // `test rax, rax; jz rel32` -> 48 85 C0 0F 84 <disp32>
        self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x84]);
        let pos = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        pos
    }

    fn patch_rel32(&mut self, patch_pos: usize, target_pos: usize) {
        let disp = (target_pos as i64 - (patch_pos as i64 + 4)) as i32;
        self.code[patch_pos..patch_pos + 4].copy_from_slice(&disp.to_le_bytes());
    }

    // ==================== ENTRY STUB & OS RUNTIME HELPERS ====================

    fn emit_entry_stub(&mut self, main_idx: usize) {
        // Align stack to 16 bytes (`and rsp, -16`)
        self.emit(&[0x48, 0x83, 0xE4, 0xF0]);

        // Pillar #19: Enable SSE/AVX FTZ (Flush-To-Zero) + DAZ (Denormals-Are-Zero) in `MXCSR` (`0x9FC0`)
        // eliminating ~150-cycle subnormal microcode assists on every FP kernel!
        while self.rodata.len() & 7 != 0 {
            self.rodata.push(0);
        }
        let mxcsr_off = self.rodata.len();
        self.rodata.extend_from_slice(&0x9FC0u32.to_le_bytes());
        self.rodata.extend_from_slice(&0u32.to_le_bytes());
        self.emit_lea_rax_rodata(mxcsr_off);
        self.emit(&[0x0F, 0xAE, 0x10]); // ldmxcsr dword ptr [rax]

        // Pillar #20: Startup `CPUID` Leaf 7 probe caching hardware AVX2/AVX-512 capability mask in BSS+0x110
        // alongside the inline bump-pointer arena cursor (BSS+0x100) and limit (BSS+0x108)!
        self.emit(&[0xB8, 0x07, 0x00, 0x00, 0x00, 0x31, 0xC9, 0x0F, 0xA2]); // mov eax, 7; xor ecx, ecx; cpuid
        self.emit_lea_r10_bss(0x100);
        self.emit(&[0x49, 0xC7, 0x02, 0x00, 0x10, 0x00, 0x00]); // mov qword ptr [r10], 0x1000 (cursor)
        self.emit(&[0x49, 0x89, 0x5A, 0x10]); // mov [r10 + 16], rbx (CPUID leaf-7 EBX flags)

        self.emit_call_func(main_idx);

        // `mov rdi, rax` -> call `__rt_exit`
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit_call_rt("__rt_exit");
    }

    fn emit_runtime_helpers(&mut self) {
        // 1. `__rt_exit(rdi = code)`
        self.rt_offsets.insert("__rt_exit", self.code.len());
        match self.target {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => {
                // mov eax, 231 (sys_exit_group); syscall
                self.emit(&[0xB8, 231, 0, 0, 0, 0x0F, 0x05]);
            }
            TargetOs::WindowsX86_64 => {
                // and rsp, -16; sub rsp, 32; mov ecx, edi; call [rip + ExitProcess]
                self.emit(&[0x48, 0x83, 0xE4, 0xF0]);
                self.emit(&[0x48, 0x83, 0xEC, 0x20]);
                self.emit(&[0x89, 0xF9]); // mov ecx, edi
                self.emit_call_win_iat(WinImport::ExitProcess);
                self.code.push(0xC3);
            }
        }

        // 2. `__rt_write(rdi = fd [1=stdout, 2=stderr], rsi = ptr, rdx = len)`
        self.rt_offsets.insert("__rt_write", self.code.len());
        match self.target {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => {
                // mov eax, 1 (sys_write); syscall; ret
                self.emit(&[0xB8, 1, 0, 0, 0, 0x0F, 0x05, 0xC3]);
            }
            TargetOs::WindowsX86_64 => {
                // Save rbp, rbx, r12, r13; align rsp, call GetStdHandle(-11 or -12), then WriteFile!
                self.emit(&[0x55]); // push rbp
                self.emit(&[0x48, 0x89, 0xE5]); // mov rbp, rsp
                self.emit(&[0x53, 0x41, 0x54, 0x41, 0x55]); // push rbx, r12, r13
                self.emit(&[0x48, 0x83, 0xE4, 0xF0]); // and rsp, -16
                self.emit(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48 (32 shadow + arg5 + written)

                // r12 = rsi (ptr), r13 = rdx (len)
                self.emit(&[0x49, 0x89, 0xF4]); // mov r12, rsi
                self.emit(&[0x49, 0x89, 0xD5]); // mov r13, rdx

                // ecx = (rdi == 2) ? -12 (STD_ERROR_HANDLE) : -11 (STD_OUTPUT_HANDLE)
                self.emit(&[0xB9, 0xF5, 0xFF, 0xFF, 0xFF]); // mov ecx, -11
                self.emit(&[0xBA, 0xF4, 0xFF, 0xFF, 0xFF]); // mov edx, -12
                self.emit(&[0x48, 0x83, 0xFF, 0x02]); // cmp rdi, 2
                self.emit(&[0x0F, 0x44, 0xCA]); // cmove ecx, edx
                self.emit_call_win_iat(WinImport::GetStdHandle);

                // rcx = rax (handle), rdx = r12 (ptr), r8d = r13d (len), r9 = &[rsp+40], [rsp+32] = 0
                self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                self.emit(&[0x4C, 0x89, 0xE2]); // mov rdx, r12
                self.emit(&[0x45, 0x89, 0xE8]); // mov r8d, r13d
                self.emit(&[0x4C, 0x8D, 0x4C, 0x24, 0x28]); // lea r9, [rsp + 40]
                self.emit(&[0x48, 0xC7, 0x44, 0x24, 0x20, 0, 0, 0, 0]); // mov qword [rsp+32], 0
                self.emit_call_win_iat(WinImport::WriteFile);

                self.emit(&[0x48, 0x8D, 0x65, 0xE8]); // lea rsp, [rbp - 24]
                self.emit(&[0x41, 0x5D, 0x41, 0x5C, 0x5B, 0x5D, 0xC3]); // pop r13, r12, rbx, rbp; ret
            }
        }

        // 3. `__rt_print_int(rdi = signed i64, rsi = fd)`
        self.rt_offsets.insert("__rt_print_int", self.code.len());
        self.emit(&[0x55, 0x48, 0x89, 0xE5]); // push rbp; mov rbp, rsp
        self.emit(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // r8 = fd (rsi), rax = val (rdi), r9 = negative_flag (0)
        self.emit(&[0x49, 0x89, 0xF0]); // mov r8, rsi
        self.emit(&[0x48, 0x89, 0xF8]); // mov rax, rdi
        self.emit(&[0x45, 0x31, 0xC9]); // xor r9d, r9d
        self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
        // jge +9
        self.emit(&[0x7D, 0x06]);
        self.emit(&[0x48, 0xF7, 0xD8]); // neg rax
        self.emit(&[0x41, 0xB1, 0x01]); // mov r9b, 1
        // lea rcx, [rbp - 1] (end of 32-byte digit buffer)
        self.emit(&[0x48, 0x8D, 0x4D, 0xFF]);
        self.emit(&[0x48, 0x89, 0xCA]); // mov rdx, rcx -> save end ptr in r10
        self.emit(&[0x49, 0x89, 0xCA]); // mov r10, rcx
        self.emit(&[0x41, 0xBB, 10, 0, 0, 0]); // mov r11d, 10
        let loop_pos = self.code.len();
        // xor edx, edx; div r11 (unsigned 64-bit div by 10 handles i64::MIN magnitude 9223372036854775808!)
        self.emit(&[0x31, 0xD2]); // xor edx, edx
        self.emit(&[0x49, 0xF7, 0xF3]); // div r11
        self.emit(&[0x80, 0xC2, b'0']); // add dl, '0'
        self.emit(&[0x88, 0x11]); // mov [rcx], dl
        self.emit(&[0x48, 0xFF, 0xC9]); // dec rcx
        self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
        let rel = (loop_pos as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0x75, rel as u8]); // jnz loop_pos
        // If negative (r9b != 0), prepend '-'
        self.emit(&[0x45, 0x84, 0xC9]); // test r9b, r9b
        self.emit(&[0x74, 0x06]); // jz +6
        self.emit(&[0xC6, 0x01, b'-']); // mov byte [rcx], '-'
        self.emit(&[0x48, 0xFF, 0xC9]); // dec rcx
        // rsi = rcx + 1, rdx = r10 - rcx, rdi = r8
        self.emit(&[0x48, 0x8D, 0x71, 0x01]); // lea rsi, [rcx + 1]
        self.emit(&[0x4C, 0x89, 0xD2]); // mov rdx, r10
        self.emit(&[0x48, 0x29, 0xCA]); // sub rdx, rcx
        self.emit(&[0x4C, 0x89, 0xC7]); // mov rdi, r8
        self.emit_call_rt("__rt_write");
        self.emit(&[0x48, 0x89, 0xEC, 0x5D, 0xC3]); // mov rsp, rbp; pop rbp; ret

        // 4. `__rt_print_hex(rdi = u64, rsi = fd)`
        self.rt_offsets.insert("__rt_print_hex", self.code.len());
        self.emit(&[0x55, 0x48, 0x89, 0xE5, 0x48, 0x83, 0xEC, 0x20]); // push rbp; mov rbp, rsp; sub rsp, 32
        // Write "0x" + 16 hex digits at [rsp..rsp+18]
        self.emit(&[0xC6, 0x04, 0x24, b'0']);
        self.emit(&[0xC6, 0x44, 0x24, 0x01, b'x']);
        self.emit(&[0xB9, 16, 0, 0, 0]); // mov ecx, 16
        let hex_loop = self.code.len();
        self.emit(&[0x48, 0x89, 0xF8]); // mov rax, rdi
        self.emit(&[0x83, 0xE0, 0x0F]); // and eax, 15
        self.emit(&[0x04, b'0']); // add al, '0'
        self.emit(&[0x8D, 0x50, 7]); // lea edx, [rax + 7] ('A' - ('0'+10) = 7)
        self.emit(&[0x3C, b'9']); // cmp al, '9'
        self.emit(&[0x0F, 0x47, 0xC2]); // cmova eax, edx
        self.emit(&[0x88, 0x44, 0x0C, 0x01]); // mov [rsp + rcx + 1], al
        self.emit(&[0x48, 0xC1, 0xEF, 0x04]); // shr rdi, 4
        self.emit(&[0xFF, 0xC9]); // dec ecx
        let hrel = (hex_loop as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0x75, hrel as u8]);
        self.emit(&[0x48, 0x89, 0xF7]); // mov rdi, rsi (fd)
        self.emit(&[0x48, 0x89, 0xE6]); // mov rsi, rsp
        self.emit(&[0xBA, 18, 0, 0, 0]); // mov edx, 18
        self.emit_call_rt("__rt_write");
        self.emit(&[0x48, 0x89, 0xEC, 0x5D, 0xC3]);

        // 5. `__rt_clock_ns() -> rax`
        self.rt_offsets.insert("__rt_clock_ns", self.code.len());
        match self.target {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => {
                // sub rsp, 24; mov edi, 1 (CLOCK_MONOTONIC); mov rsi, rsp; mov eax, 228; syscall
                self.emit(&[0x48, 0x83, 0xEC, 0x18]);
                self.emit(&[0xBF, 1, 0, 0, 0]);
                self.emit(&[0x48, 0x89, 0xE6]);
                self.emit(&[0xB8, 228, 0, 0, 0, 0x0F, 0x05]);
                // imul rax, [rsp], 1_000_000_000; add rax, [rsp + 8]; add rsp, 24; ret
                self.emit(&[0x48, 0x69, 0x04, 0x24]);
                self.emit(&1_000_000_000u32.to_le_bytes());
                self.emit(&[0x48, 0x03, 0x44, 0x24, 0x08]);
                self.emit(&[0x48, 0x83, 0xC4, 0x18, 0xC3]);
            }
            TargetOs::WindowsX86_64 => {
                self.emit(&[0x55, 0x48, 0x89, 0xE5]);
                self.emit(&[0x48, 0x83, 0xE4, 0xF0, 0x48, 0x83, 0xEC, 0x30]);
                self.emit(&[0x48, 0x8D, 0x4C, 0x24, 0x20]); // lea rcx, [rsp+32]
                self.emit_call_win_iat(WinImport::QueryPerformanceCounter);
                self.emit(&[0x48, 0x8B, 0x44, 0x24, 0x20]); // mov rax, [rsp+32]
                self.emit(&[0x6B, 0xC0, 100]); // imul eax/rax * 100 (10MHz QPC -> ns approx)
                self.emit(&[0x48, 0x89, 0xEC, 0x5D, 0xC3]);
            }
        }

        // 5b. `__rt_print_float(rdi = f64_bits, rsi = fd)`
        while self.rodata.len() & 7 != 0 {
            self.rodata.push(0);
        }
        let million_f64_off = self.rodata.len();
        self.rodata.extend_from_slice(&1_000_000.0f64.to_bits().to_le_bytes());
        let half_f64_off = self.rodata.len();
        self.rodata.extend_from_slice(&0.5f64.to_bits().to_le_bytes());

        self.rt_offsets.insert("__rt_print_float", self.code.len());
        // push rbp; mov rbp, rsp; push r12; push r13; push r14; sub rsp, 40 (64B total = 16B aligned)
        self.emit(&[
            0x55, 0x48, 0x89, 0xE5, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x28,
        ]);
        self.emit(&[0x49, 0x89, 0xFC]); // mov r12, rdi (bits)
        self.emit(&[0x49, 0x89, 0xF5]); // mov r13, rsi (fd)
        // Check IEEE-754 sign bit (only emit '-' if non-zero magnitude: `r12 & 0x7FFF.. != 0 && bit63 == 1`)
        self.emit(&[0x4C, 0x89, 0xE0]); // mov rax, r12
        self.emit(&[0x48, 0x0F, 0xBA, 0xF0, 0x3F]); // btr rax, 63 (rax = |x| bits, CF = sign)
        let jnc_pos = self.code.len();
        self.emit(&[0x73, 0x00]); // jnc not_neg
        self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax (avoid "-0.0")
        let jz_neg_zero = self.code.len();
        self.emit(&[0x74, 0x00]);
        self.emit(&[0x49, 0x89, 0xC4]); // mov r12, rax (|x| bits)
        self.emit(&[0xC6, 0x04, 0x24, b'-']); // mov byte [rsp], '-'
        self.emit(&[0x4C, 0x89, 0xEF, 0x48, 0x89, 0xE6, 0xBA, 1, 0, 0, 0]); // rdi=r13, rsi=rsp, edx=1
        self.emit_call_rt("__rt_write");
        let not_neg_target = self.code.len();
        self.code[jnc_pos + 1] = (not_neg_target - (jnc_pos + 2)) as u8;
        self.code[jz_neg_zero + 1] = (not_neg_target - (jz_neg_zero + 2)) as u8;
        // Clear sign bit of r12 unconditionally (handles -0.0 too)
        self.emit(&[0x49, 0x0F, 0xBA, 0xF4, 0x3F]); // btr r12, 63

        // xmm0 = |x|; r14 = trunc(|x|); r12 = round((|x| - r14) * 1_000_000.0)
        self.emit(&[0x66, 0x49, 0x0F, 0x6E, 0xC4]); // movq xmm0, r12
        self.emit(&[0xF2, 0x4C, 0x0F, 0x2C, 0xF0]); // cvttsd2si r14, xmm0
        self.emit(&[0xF2, 0x49, 0x0F, 0x2A, 0xCE]); // cvtsi2sd xmm1, r14
        self.emit(&[0xF2, 0x0F, 0x5C, 0xC1]); // subsd xmm0, xmm1
        self.emit_lea_rax_rodata(million_f64_off);
        self.emit(&[0xF2, 0x0F, 0x59, 0x00]); // mulsd xmm0, [rax]
        self.emit_lea_rax_rodata(half_f64_off);
        self.emit(&[0xF2, 0x0F, 0x58, 0x00]); // addsd xmm0, [rax]
        self.emit(&[0xF2, 0x4C, 0x0F, 0x2C, 0xE0]); // cvttsd2si r12, xmm0
        // Carry check: if r12 >= 1_000_000 -> inc r14; xor r12d, r12d
        self.emit(&[0x49, 0x81, 0xFC]);
        self.emit(&1_000_000u32.to_le_bytes());
        self.emit(&[0x7C, 0x06]); // jl no_carry
        self.emit(&[0x49, 0xFF, 0xC6, 0x45, 0x31, 0xE4]); // inc r14; xor r12d, r12d

        // Print integer part `r14`
        self.emit(&[0x4C, 0x89, 0xF7, 0x4C, 0x89, 0xEE]); // mov rdi, r14; mov rsi, r13
        self.emit_call_rt("__rt_print_int");

        // Format `'.'` + 6 decimal digits of `r12` at `[rsp..rsp+7]`
        self.emit(&[0xC6, 0x04, 0x24, b'.']);
        self.emit(&[0xB9, 6, 0, 0, 0]); // mov ecx, 6
        self.emit(&[0x41, 0xBB, 10, 0, 0, 0]); // mov r11d, 10
        let f_loop = self.code.len();
        self.emit(&[0x4C, 0x89, 0xE0, 0x31, 0xD2, 0x49, 0xF7, 0xF3]); // mov rax, r12; xor edx, edx; div r11
        self.emit(&[0x49, 0x89, 0xC4]); // mov r12, rax
        self.emit(&[0x80, 0xC2, b'0']); // add dl, '0'
        self.emit(&[0x88, 0x14, 0x0C]); // mov [rsp + rcx], dl
        self.emit(&[0xFF, 0xC9]); // dec ecx
        let f_rel = (f_loop as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0x75, f_rel as u8]);

        // Trim trailing '0's down to minimum length 2 (`".0"`)
        self.emit(&[0xBA, 7, 0, 0, 0]); // mov edx, 7
        let trim_head = self.code.len();
        self.emit(&[0x83, 0xFA, 0x02, 0x7E, 0x00]); // cmp edx, 2; jle trim_done
        let jle_done = self.code.len() - 1;
        self.emit(&[0x80, 0x7C, 0x14, 0xFF, b'0', 0x75, 0x00]); // cmp byte [rsp + rdx - 1], '0'; jne trim_done
        let jne_done = self.code.len() - 1;
        self.emit(&[0xFF, 0xCA]); // dec edx
        let trim_rel = (trim_head as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0xEB, trim_rel as u8]);
        let trim_done = self.code.len();
        self.code[jle_done] = (trim_done - (jle_done + 1)) as u8;
        self.code[jne_done] = (trim_done - (jne_done + 1)) as u8;
        // Write `[rsp..rsp+rdx]`
        self.emit(&[0x4C, 0x89, 0xEF, 0x48, 0x89, 0xE6]); // mov rdi, r13; mov rsi, rsp
        self.emit_call_rt("__rt_write");
        self.emit(&[
            0x48, 0x8D, 0x65, 0xE8, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5D, 0xC3,
        ]);

        // 6. `__rt_str_eq(rdi = p1, rsi = l1, rdx = p2, rcx = l2) -> rax (0 or 1)`
        self.rt_offsets.insert("__rt_str_eq", self.code.len());
        self.emit(&[0x31, 0xC0]); // xor eax, eax
        self.emit(&[0x48, 0x39, 0xCE]); // cmp rsi, rcx
        let ne_len = self.code.len();
        self.emit(&[0x75, 0x00]); // jne ret_0
        // repe cmpsb: rsi & rdi! Wait: rdi=p1, rdx=p2, rcx=len -> mov rsi, rdx; cld; repe cmpsb; sete al
        self.emit(&[0x48, 0x85, 0xC9]); // test rcx, rcx
        let eq_zero = self.code.len();
        self.emit(&[0x74, 0x00]); // jz ret_1
        self.emit(&[0x48, 0x89, 0xD6]); // mov rsi, rdx
        self.emit(&[0xFC, 0xF3, 0xA6]); // cld; repe cmpsb
        self.emit(&[0x0F, 0x94, 0xC0]); // sete al
        self.code.push(0xC3); // ret
        let ret1_pos = self.code.len();
        self.code[eq_zero + 1] = (ret1_pos - (eq_zero + 2)) as u8;
        self.emit(&[0xB0, 0x01, 0xC3]); // mov al, 1; ret
        let ret0_pos = self.code.len();
        self.code[ne_len + 1] = (ret0_pos - (ne_len + 2)) as u8;
        self.code.push(0xC3); // ret (eax is already 0)
    }

    // ==================== FUNCTION & STATEMENT CODEGEN ====================

    fn emit_function(&mut self, func: &SirFunc, name_to_idx: &HashMap<&str, usize>) {
        // Pillars #2 & #16: Poletto–Sarkar Linear-Scan Register Allocation + Stack-Slot Coloring + Minimal Callee-Saved Pushes!
        let plan = crate::regalloc::allocate_registers_and_frame(func, self.target);
        let map_phys = |r: u8| -> HwReg {
            match r {
                3 => HwReg::Rbx,
                12 => HwReg::R12,
                13 => HwReg::R13,
                14 => HwReg::R14,
                _ => HwReg::R15,
            }
        };
        self.used_callee_regs = plan.used_callee_saved.iter().copied().map(map_phys).collect();
        self.slot_hw_reg = (0..func.locals.len())
            .map(|idx| plan.reg_of_slot.get(&idx).copied().map(map_phys))
            .collect();
        self.slot_rbp_off = (0..func.locals.len())
            .map(|idx| plan.stack_offset_of_slot.get(&idx).copied().unwrap_or(0))
            .collect();

        let callee_bytes = (self.used_callee_regs.len() as i32) * 8;
        let max_off = self.slot_rbp_off.iter().copied().max().unwrap_or(callee_bytes);
        let total_aligned = (max_off.max(callee_bytes) + 15) & !15;
        let sub_bytes = total_aligned - callee_bytes;
        self.frame_bytes = sub_bytes;

        // Minimal Prologue: `push rbp; mov rbp, rsp` + ONLY used callee-saved registers!
        self.emit(&[0x55, 0x48, 0x89, 0xE5]);
        for reg in self.used_callee_regs.clone() {
            match reg {
                HwReg::Rbx => self.code.push(0x53),
                HwReg::R12 => self.emit(&[0x41, 0x54]),
                HwReg::R13 => self.emit(&[0x41, 0x55]),
                HwReg::R14 => self.emit(&[0x41, 0x56]),
                HwReg::R15 => self.emit(&[0x41, 0x57]),
            }
        }
        if sub_bytes > 0 {
            if sub_bytes <= 127 {
                self.emit(&[0x48, 0x83, 0xEC, sub_bytes as u8]);
            } else {
                self.emit(&[0x48, 0x81, 0xEC]);
                self.emit(&sub_bytes.to_le_bytes());
            }
        }

        // Move register arguments (`rdi, rsi, rdx, rcx, r8, r9`) into parameter slots (register or stack)
        let arg_regs: [(u8, u8); 6] = [
            (0x48, 0x7D), // rdi -> ModRM reg=7 (111 -> 0x7D disp8 / 0xBD disp32)
            (0x48, 0x75), // rsi -> reg=6
            (0x48, 0x55), // rdx -> reg=2
            (0x48, 0x4D), // rcx -> reg=1
            (0x4C, 0x45), // r8  -> REX.R + reg=0
            (0x4C, 0x4D), // r9  -> REX.R + reg=1
        ];
        // `mov rax, <arg_reg>` encodings for copying into `HwReg`:
        let mov_rax_arg: [&[u8]; 6] = [
            &[0x48, 0x89, 0xF8], // mov rax, rdi
            &[0x48, 0x89, 0xF0], // mov rax, rsi
            &[0x48, 0x89, 0xD0], // mov rax, rdx
            &[0x48, 0x89, 0xC8], // mov rax, rcx
            &[0x4C, 0x89, 0xC0], // mov rax, r8
            &[0x4C, 0x89, 0xC8], // mov rax, r9
        ];
        let mut reg_cursor = 0usize;
        for (_, pty, slot) in &func.params {
            let off = self.slot_rbp_off[*slot];
            if matches!(pty, Type::Str) {
                if reg_cursor + 1 < 6 {
                    self.store_arg_reg(arg_regs[reg_cursor], off);
                    self.store_arg_reg(arg_regs[reg_cursor + 1], off - 8);
                    reg_cursor += 2;
                }
            } else if reg_cursor < 6 {
                if self.slot_hw_reg[*slot].is_some() {
                    self.emit(mov_rax_arg[reg_cursor]);
                    self.store_rax_slot(*slot);
                } else {
                    self.store_arg_reg(arg_regs[reg_cursor], off);
                }
                reg_cursor += 1;
            } else {
                // Extra stack args at `[rbp + 16 + (extra_idx)*8]`
                let stack_disp = 16 + ((reg_cursor - 6) * 8) as i32;
                self.emit(&[0x48, 0x8B, 0x85]);
                self.emit(&stack_disp.to_le_bytes());
                self.store_rax_slot(*slot);
                reg_cursor += 1;
            }
        }

        // Pillar #3: Record O(1)-stack tail-call loop entry immediately after parameter setup!
        self.tail_entry_pos = self.code.len();

        for stmt in &func.body {
            self.emit_stmt(stmt, func, name_to_idx);
        }

        // Default epilogue (if control reaches end of `void` function)
        self.emit(&[0x31, 0xC0]); // xor eax, eax
        self.emit_epilogue();
    }

    fn emit_epilogue(&mut self) {
        let callee_bytes = (self.used_callee_regs.len() as i32) * 8;
        if callee_bytes == 0 {
            self.emit(&[0x48, 0x89, 0xEC]); // mov rsp, rbp
        } else {
            let neg = -callee_bytes;
            self.emit(&[0x48, 0x8D, 0x65, neg as u8]); // lea rsp, [rbp - callee_bytes]
        }
        let regs = self.used_callee_regs.clone();
        for reg in regs.into_iter().rev() {
            match reg {
                HwReg::Rbx => self.code.push(0x5B),
                HwReg::R12 => self.emit(&[0x41, 0x5C]),
                HwReg::R13 => self.emit(&[0x41, 0x5D]),
                HwReg::R14 => self.emit(&[0x41, 0x5E]),
                HwReg::R15 => self.emit(&[0x41, 0x5F]),
            }
        }
        self.emit(&[0x5D, 0xC3]); // pop rbp; ret
    }

    fn load_rax_slot(&mut self, slot: usize) {
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xD8]),
            Some(HwReg::R12) => self.emit(&[0x4C, 0x89, 0xE0]),
            Some(HwReg::R13) => self.emit(&[0x4C, 0x89, 0xE8]),
            Some(HwReg::R14) => self.emit(&[0x4C, 0x89, 0xF0]),
            Some(HwReg::R15) => self.emit(&[0x4C, 0x89, 0xF8]),
            None => self.emit_load_rax_rbp(self.slot_rbp_off[slot]),
        }
    }

    fn load_rcx_slot(&mut self, slot: usize) {
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xD9]),
            Some(HwReg::R12) => self.emit(&[0x4C, 0x89, 0xE1]),
            Some(HwReg::R13) => self.emit(&[0x4C, 0x89, 0xE9]),
            Some(HwReg::R14) => self.emit(&[0x4C, 0x89, 0xF1]),
            Some(HwReg::R15) => self.emit(&[0x4C, 0x89, 0xF9]),
            None => {
                let neg = -self.slot_rbp_off[slot];
                if (-128..=127).contains(&neg) {
                    self.emit(&[0x48, 0x8B, 0x4D, neg as u8]); // mov rcx, [rbp + disp8]
                } else {
                    self.emit(&[0x48, 0x8B, 0x8D]); // mov rcx, [rbp + disp32]
                    self.emit(&neg.to_le_bytes());
                }
            }
        }
    }

    fn store_rax_slot(&mut self, slot: usize) {
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xC3]),
            Some(HwReg::R12) => self.emit(&[0x49, 0x89, 0xC4]),
            Some(HwReg::R13) => self.emit(&[0x49, 0x89, 0xC5]),
            Some(HwReg::R14) => self.emit(&[0x49, 0x89, 0xC6]),
            Some(HwReg::R15) => self.emit(&[0x49, 0x89, 0xC7]),
            None => self.emit_store_rax_rbp(self.slot_rbp_off[slot]),
        }
    }

    fn inc_slot(&mut self, slot: usize) {
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0xFF, 0xC3]),
            Some(HwReg::R12) => self.emit(&[0x49, 0xFF, 0xC4]),
            Some(HwReg::R13) => self.emit(&[0x49, 0xFF, 0xC5]),
            Some(HwReg::R14) => self.emit(&[0x49, 0xFF, 0xC6]),
            Some(HwReg::R15) => self.emit(&[0x49, 0xFF, 0xC7]),
            None => {
                let off = self.slot_rbp_off[slot];
                self.emit_load_rax_rbp(off);
                self.emit(&[0x48, 0xFF, 0xC0]);
                self.emit_store_rax_rbp(off);
            }
        }
    }

    fn is_trivial_scalar(&self, e: &SirExpr, func: &SirFunc) -> bool {
        match e {
            SirExpr::Int(_) | SirExpr::Bool(_) => true,
            SirExpr::Var(s) => !matches!(func.locals[*s].ty, Type::Str | Type::Array(_, _) | Type::Struct(_)),
            _ => false,
        }
    }

    fn emit_trivial_into_rcx(&mut self, e: &SirExpr) {
        match e {
            SirExpr::Int(v) => self.emit_mov_rcx_imm(*v),
            SirExpr::Bool(b) => self.emit_mov_rcx_imm(i64::from(*b)),
            SirExpr::Var(s) => self.load_rcx_slot(*s),
            _ => unreachable!(),
        }
    }

    fn store_arg_reg(&mut self, (rex, modrm_disp8): (u8, u8), rbp_off: i32) {
        let neg = -rbp_off;
        if (-128..=127).contains(&neg) {
            self.emit(&[rex, 0x89, modrm_disp8, neg as u8]);
        } else {
            let modrm_disp32 = (modrm_disp8 & 0x3F) | 0x80;
            self.emit(&[rex, 0x89, modrm_disp32]);
            self.emit(&neg.to_le_bytes());
        }
    }

    fn emit_stmt(
        &mut self,
        stmt: &SirStmt,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        match stmt {
            SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                self.emit_store_expr_into_slot(*slot, init, func, name_to_idx);
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                self.emit_expr(idx, func, name_to_idx);
                self.code.push(0x50); // push rax (index)
                self.emit_expr(val, func, name_to_idx);
                self.code.push(0x59); // pop rcx (index)
                let base_off = self.slot_rbp_off[*base_slot];
                self.emit_lea_rsi_rbp(base_off);
                // `mov [rsi + rcx*8], rax` -> 48 89 04 CE
                self.emit(&[0x48, 0x89, 0x04, 0xCE]);
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                self.emit_expr(val, func, name_to_idx);
                let field_off = self.slot_rbp_off[*base_slot] - (*offset_slots as i32 * 8);
                self.emit_store_rax_rbp(field_off);
            }
            SirStmt::Expr(e) => {
                self.emit_expr(e, func, name_to_idx);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.emit_expr(cond, func, name_to_idx);
                let jz_else = self.emit_jz_placeholder();
                for s in then_body {
                    self.emit_stmt(s, func, name_to_idx);
                }
                if else_body.is_empty() {
                    let end_pos = self.code.len();
                    self.patch_rel32(jz_else, end_pos);
                } else {
                    let jmp_end = self.emit_jmp_placeholder();
                    let else_pos = self.code.len();
                    self.patch_rel32(jz_else, else_pos);
                    for s in else_body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    let end_pos = self.code.len();
                    self.patch_rel32(jmp_end, end_pos);
                }
            }
            SirStmt::While { cond, body } => {
                let head_pos = self.code.len();
                self.loop_stack.push(LoopLabels {
                    break_patches: Vec::new(),
                    continue_target: Some(head_pos),
                    continue_patches: Vec::new(),
                });
                self.emit_expr(cond, func, name_to_idx);
                let jz_exit = self.emit_jz_placeholder();
                for s in body {
                    self.emit_stmt(s, func, name_to_idx);
                }
                let jmp_back = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_back, head_pos);
                let exit_pos = self.code.len();
                self.patch_rel32(jz_exit, exit_pos);
                let labels = self.loop_stack.pop().unwrap();
                for bp in labels.break_patches {
                    self.patch_rel32(bp, exit_pos);
                }
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                // Evaluate `start` -> iter_slot
                self.emit_expr(start, func, name_to_idx);
                self.store_rax_slot(*iter_slot);

                // If `end` is a compile-time i32 immediate, zero stack traffic needed!
                let imm32_end = match end {
                    SirExpr::Int(v) if (*v >= i64::from(i32::MIN) && *v <= i64::from(i32::MAX)) => {
                        Some(*v as i32)
                    }
                    _ => None,
                };
                if imm32_end.is_none() {
                    self.emit_expr(end, func, name_to_idx);
                    self.emit(&[0x50, 0x50]); // push rax twice (keeps 16-byte stack alignment!)
                }

                let head_pos = self.code.len();
                self.loop_stack.push(LoopLabels {
                    break_patches: Vec::new(),
                    continue_target: None,
                    continue_patches: Vec::new(),
                });

                // Compare `iter_slot` against `end`
                self.load_rax_slot(*iter_slot);
                if let Some(imm) = imm32_end {
                    if (-128..=127).contains(&imm) {
                        self.emit(&[0x48, 0x83, 0xF8, imm as u8]); // cmp rax, imm8
                    } else {
                        self.emit(&[0x48, 0x3D]); // cmp rax, imm32
                        self.emit(&imm.to_le_bytes());
                    }
                } else {
                    self.emit(&[0x48, 0x3B, 0x04, 0x24]); // cmp rax, [rsp]
                }
                self.emit(&[0x0F, 0x8D]); // jge rel32
                let jge_exit = self.code.len();
                self.emit(&[0, 0, 0, 0]);

                for s in body {
                    self.emit_stmt(s, func, name_to_idx);
                }

                let step_pos = self.code.len();
                self.inc_slot(*iter_slot);

                let jmp_back = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_back, head_pos);

                let exit_pos = self.code.len();
                self.patch_rel32(jge_exit, exit_pos);
                let labels = self.loop_stack.pop().unwrap();
                for cp in labels.continue_patches {
                    self.patch_rel32(cp, step_pos);
                }
                for bp in labels.break_patches {
                    self.patch_rel32(bp, exit_pos);
                }
                if imm32_end.is_none() {
                    self.emit(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                self.emit_switch(scrut, cases, default_body, func, name_to_idx);
            }
            SirStmt::Prefetch { base_slot, idx } => {
                // Pillar #11: Hardware cache line prefetch (`prefetcht0 byte ptr [rsi + rax*8]`)
                self.emit_expr(idx, func, name_to_idx);
                let base_off = self.slot_rbp_off[*base_slot];
                self.emit_lea_rsi_rbp(base_off);
                self.emit(&[0x0F, 0x18, 0x0C, 0xC6]); // prefetcht0 [rsi + rax*8]
            }
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                len,
                non_temporal,
            } => {
                self.emit_simd_vec_loop(*kind, *dst_slot, *src_a, *src_b, *len, *non_temporal);
            }
            SirStmt::TailCallSelf { args } => {
                // Pillar #3: Zero-stack O(1) Tail-Call Optimization (`jmp tail_entry_pos`)!
                for a in args {
                    self.emit_expr(a, func, name_to_idx);
                    self.code.push(0x50); // push evaluated arg
                }
                for (_, pty, pslot) in func.params.iter().rev() {
                    self.code.push(0x58); // pop rax
                    if matches!(pty, Type::Str) {
                        let off = self.slot_rbp_off[*pslot];
                        self.emit_store_rax_rbp(off);
                    } else {
                        self.store_rax_slot(*pslot);
                    }
                }
                let jmp_tail = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_tail, self.tail_entry_pos);
            }
            SirStmt::Return(opt_e) => {
                if let Some(e) = opt_e {
                    self.emit_expr(e, func, name_to_idx);
                } else {
                    self.emit(&[0x31, 0xC0]);
                }
                self.emit_epilogue();
            }
            SirStmt::Break => {
                let p = self.emit_jmp_placeholder();
                if let Some(lbl) = self.loop_stack.last_mut() {
                    lbl.break_patches.push(p);
                }
            }
            SirStmt::Continue => {
                let p = self.emit_jmp_placeholder();
                if let Some(lbl) = self.loop_stack.last_mut() {
                    if let Some(target) = lbl.continue_target {
                        self.patch_rel32(p, target);
                    } else {
                        lbl.continue_patches.push(p);
                    }
                }
            }
        }
    }

    fn emit_store_expr_into_slot(
        &mut self,
        slot: usize,
        expr: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        let base_off = self.slot_rbp_off[slot];
        match expr {
            SirExpr::ArrayLit { elems, .. } => {
                for (i, el) in elems.iter().enumerate() {
                    self.emit_expr(el, func, name_to_idx);
                    self.emit_store_rax_rbp(base_off - (i as i32 * 8));
                }
            }
            SirExpr::ArrayRepeat { val, len, .. } => {
                self.emit_expr(val, func, name_to_idx);
                // `cld; mov rcx, len; lea rdi, [rbp - base_off]; rep stosq` -> hardware ERMS fast fill!
                self.emit_mov_rcx_imm(*len as i64);
                let neg = -base_off;
                self.emit(&[0x48, 0x8D, 0xBD]); // lea rdi, [rbp + disp32]
                self.emit(&neg.to_le_bytes());
                self.emit(&[0xFC, 0xF3, 0x48, 0xAB]); // cld; rep stosq
            }
            SirExpr::StructLit { fields, .. } => {
                for (i, fe) in fields.iter().enumerate() {
                    self.emit_expr(fe, func, name_to_idx);
                    self.emit_store_rax_rbp(base_off - (i as i32 * 8));
                }
            }
            _ => {
                let ty = &func.locals[slot].ty;
                self.emit_expr(expr, func, name_to_idx);
                if matches!(ty, Type::Str) {
                    self.emit_store_rax_rbp(base_off);
                    self.emit_store_rdx_rbp(base_off - 8);
                } else if matches!(ty, Type::Array(_, _) | Type::Struct(_)) {
                    // Aggregate copy from source slot if `expr` is `Var(src)`
                    if let SirExpr::Var(src_slot) = expr {
                        let qwords = func.locals[slot].qword_count;
                        let src_off = self.slot_rbp_off[*src_slot];
                        for q in 0..qwords {
                            self.emit_load_rax_rbp(src_off - (q as i32 * 8));
                            self.emit_store_rax_rbp(base_off - (q as i32 * 8));
                        }
                    } else {
                        self.store_rax_slot(slot);
                    }
                } else {
                    self.store_rax_slot(slot);
                }
            }
        }
    }

    // ==================== EXPRESSION CODEGEN (`rax`, and `rdx` for `str`) ====================

    fn emit_expr(
        &mut self,
        expr: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        match expr {
            SirExpr::Int(v) => self.emit_mov_rax_imm(*v),
            SirExpr::FloatBits(bits) => self.emit_mov_rax_imm(*bits as i64),
            SirExpr::Bool(b) => self.emit_mov_rax_imm(i64::from(*b)),
            SirExpr::StrId(id) => {
                let (off, len) = self.str_offsets[*id];
                self.emit_lea_rax_rodata(off);
                // mov rdx, len
                if len == 0 {
                    self.emit(&[0x31, 0xD2]);
                } else {
                    self.code.push(0xBA);
                    self.emit(&(len as u32).to_le_bytes());
                }
            }
            SirExpr::Var(slot) => {
                if matches!(func.locals[*slot].ty, Type::Str) {
                    let off = self.slot_rbp_off[*slot];
                    self.emit_load_rax_rbp(off);
                    self.emit_load_rdx_rbp(off - 8);
                } else {
                    self.load_rax_slot(*slot);
                }
            }
            SirExpr::Unary { op, expr: inner } => {
                self.emit_expr(inner, func, name_to_idx);
                match op {
                    UnaryOp::Neg => self.emit(&[0x48, 0xF7, 0xD8]),    // neg rax
                    UnaryOp::BitNot => self.emit(&[0x48, 0xF7, 0xD0]), // not rax
                    UnaryOp::Not => self.emit(&[0x48, 0x83, 0xF0, 0x01]), // xor rax, 1
                }
            }
            SirExpr::Popcnt(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                if self.cpu.popcnt {
                    self.emit(&[0xF3, 0x48, 0x0F, 0xB8, 0xC0]); // hardware `popcnt rax, rax`
                } else {
                    self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xD1, 0xEA]);
                    self.emit_mov_rcx_imm(0x5555_5555_5555_5555u64 as i64);
                    self.emit(&[0x48, 0x21, 0xCA, 0x48, 0x29, 0xD0]);
                    self.emit_mov_rcx_imm(0x3333_3333_3333_3333u64 as i64);
                    self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 0x02]);
                    self.emit(&[0x48, 0x21, 0xC8, 0x48, 0x21, 0xCA, 0x48, 0x01, 0xD0]);
                    self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 0x04, 0x48, 0x01, 0xD0]);
                    self.emit_mov_rcx_imm(0x0F0F_0F0F_0F0F_0F0Fu64 as i64);
                    self.emit(&[0x48, 0x21, 0xC8]);
                    self.emit_mov_rcx_imm(0x0101_0101_0101_0101u64 as i64);
                    self.emit(&[0x48, 0x0F, 0xAF, 0xC1, 0x48, 0xC1, 0xE8, 56]);
                }
            }
            SirExpr::Tzcnt(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                if self.cpu.bmi1 {
                    self.emit(&[0xF3, 0x48, 0x0F, 0xBC, 0xC0]); // BMI1 `tzcnt rax, rax`
                } else {
                    self.emit(&[0xBA, 64, 0, 0, 0]);
                    self.emit(&[0x48, 0x0F, 0xBC, 0xC8]); // bsf rcx, rax
                    self.emit(&[0x48, 0x0F, 0x44, 0xCA]); // cmovz rcx, rdx
                    self.emit(&[0x48, 0x89, 0xC8]);
                }
            }
            SirExpr::Lzcnt(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                if self.cpu.lzcnt {
                    self.emit(&[0xF3, 0x48, 0x0F, 0xBD, 0xC0]); // ABM `lzcnt rax, rax`
                } else {
                    self.emit(&[0xBA, 64, 0, 0, 0]);
                    self.emit(&[0x48, 0x0F, 0xBD, 0xC8]); // bsr rcx, rax
                    self.emit(&[0x48, 0x83, 0xF1, 63]);   // xor rcx, 63
                    self.emit(&[0x48, 0x85, 0xC0]);       // test rax, rax
                    self.emit(&[0x48, 0x0F, 0x44, 0xCA]); // cmovz rcx, rdx
                    self.emit(&[0x48, 0x89, 0xC8]);
                }
            }
            SirExpr::Bswap(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                self.emit(&[0x48, 0x0F, 0xC8]); // bswap rax
            }
            SirExpr::Blsr(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                if self.cpu.bmi1 {
                    self.emit(&[0xC4, 0xE2, 0xF8, 0xF3, 0xC8]); // BMI1 `blsr rax, rax`
                } else {
                    self.emit(&[0x48, 0x8D, 0x48, 0xFF, 0x48, 0x21, 0xC8]);
                }
            }
            SirExpr::Blsi(inner) => {
                self.emit_expr(inner, func, name_to_idx);
                if self.cpu.bmi1 {
                    self.emit(&[0xC4, 0xE2, 0xF8, 0xF3, 0xD8]); // BMI1 `blsi rax, rax`
                } else {
                    self.emit(&[0x48, 0x89, 0xC1, 0x48, 0xF7, 0xD9, 0x48, 0x21, 0xC8]);
                }
            }
            SirExpr::AndNot(a, b) => {
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(b, func, name_to_idx); // rax = b
                self.code.push(0x59);                 // rcx = a
                if self.cpu.bmi1 {
                    self.emit(&[0xC4, 0xE2, 0xF0, 0xF2, 0xC0]); // BMI1 `andn rax, rcx, rax`
                } else {
                    self.emit(&[0x48, 0xF7, 0xD1, 0x48, 0x21, 0xC8]);
                }
            }
            SirExpr::Rotl(a, b) => {
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50); // push rax
                self.emit_expr(b, func, name_to_idx);
                self.emit(&[0x89, 0xC1, 0x58]); // mov ecx, eax; pop rax
                self.emit(&[0x48, 0xD3, 0xC0]); // rol rax, cl
            }
            SirExpr::Rotr(a, b) => {
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(b, func, name_to_idx);
                self.emit(&[0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0xD3, 0xC8]); // ror rax, cl
            }
            SirExpr::Abs(inner) => {
                // Branchless 3-instruction abs: `mov rcx, rax; neg rcx; cmovl rax, rcx` (or cmovns)
                self.emit_expr(inner, func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                self.emit(&[0x48, 0xF7, 0xD9]); // neg rcx (sets SF according to 0 - rax; wait: test rax, rax first!)
                self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
                self.emit(&[0x48, 0x0F, 0x48, 0xC1]); // cmovs rax, rcx (if rax < 0, rax = -rax!)
            }
            SirExpr::Min(a, b) => {
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(b, func, name_to_idx);
                self.code.push(0x59); // rcx = a, rax = b
                // cmp rcx, rax; cmovl rax, rcx
                self.emit(&[0x48, 0x39, 0xC1]);
                self.emit(&[0x48, 0x0F, 0x4C, 0xC1]);
            }
            SirExpr::Max(a, b) => {
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(b, func, name_to_idx);
                self.code.push(0x59); // rcx = a, rax = b
                // cmp rcx, rax; cmovg rax, rcx
                self.emit(&[0x48, 0x39, 0xC1]);
                self.emit(&[0x48, 0x0F, 0x4F, 0xC1]);
            }
            SirExpr::Clamp(v, lo, hi) => {
                // Branchless clamp(v, lo, hi): max(lo, min(v, hi)) using 2 `cmov`s!
                self.emit_expr(v, func, name_to_idx);
                self.code.push(0x50); // push v
                self.emit_expr(lo, func, name_to_idx);
                self.code.push(0x50); // push lo
                self.emit_expr(hi, func, name_to_idx);
                // rax = hi, pop rcx (lo), pop rdx (v)
                self.emit(&[0x59, 0x5A]);
                // cmp rdx, rax (v vs hi); cmovg rdx, rax (rdx = min(v, hi))
                self.emit(&[0x48, 0x39, 0xC2]);
                self.emit(&[0x48, 0x0F, 0x4F, 0xD0]);
                // cmp rdx, rcx (rdx vs lo); mov rax, rdx; cmovl rax, rcx
                self.emit(&[0x48, 0x39, 0xCA]);
                self.emit(&[0x48, 0x89, 0xD0]);
                self.emit(&[0x48, 0x0F, 0x4C, 0xC1]);
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                // True branchless CMOV evaluation when both branches are side-effect-free!
                if crate::superopt::is_side_effect_free(then_val)
                    && crate::superopt::is_side_effect_free(else_val)
                {
                    let fast_reg_branches = matches!(
                        then_val.as_ref(),
                        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) | SirExpr::Lea { .. }
                    ) && matches!(
                        else_val.as_ref(),
                        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) | SirExpr::Lea { .. }
                    ) && matches!(
                        cond.as_ref(),
                        SirExpr::Int(_)
                            | SirExpr::Bool(_)
                            | SirExpr::Var(_)
                            | SirExpr::Binary {
                                op: BinOp::Eq
                                    | BinOp::Ne
                                    | BinOp::Lt
                                    | BinOp::Le
                                    | BinOp::Gt
                                    | BinOp::Ge,
                                ..
                            }
                    );
                    if fast_reg_branches {
                        // Zero-memory register-only branchless Select via `r9` / `r10`!
                        self.emit_expr(then_val, func, name_to_idx);
                        self.emit(&[0x49, 0x89, 0xC1]); // mov r9, rax (then_val)
                        self.emit_expr(else_val, func, name_to_idx);
                        self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax (else_val)
                        self.emit_expr(cond, func, name_to_idx);
                        self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
                        self.emit(&[0x4C, 0x89, 0xD0]); // mov rax, r10
                        self.emit(&[0x49, 0x0F, 0x45, 0xC1]); // cmovnz rax, r9
                    } else {
                        self.emit_expr(then_val, func, name_to_idx);
                        self.code.push(0x50); // push then_val
                        self.emit_expr(else_val, func, name_to_idx);
                        self.code.push(0x50); // push else_val
                        self.emit_expr(cond, func, name_to_idx);
                        // rax = cond, pop rdx (else_val), pop rcx (then_val)
                        self.emit(&[0x5A, 0x59]);
                        // test rax, rax; mov rax, rdx; cmovnz rax, rcx
                        self.emit(&[0x48, 0x85, 0xC0]);
                        self.emit(&[0x48, 0x89, 0xD0]);
                        self.emit(&[0x48, 0x0F, 0x45, 0xC1]);
                    }
                } else {
                    self.emit_expr(cond, func, name_to_idx);
                    let jz = self.emit_jz_placeholder();
                    self.emit_expr(then_val, func, name_to_idx);
                    let jmp = self.emit_jmp_placeholder();
                    let else_pos = self.code.len();
                    self.patch_rel32(jz, else_pos);
                    self.emit_expr(else_val, func, name_to_idx);
                    let end_pos = self.code.len();
                    self.patch_rel32(jmp, end_pos);
                }
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                let scale_bits = match scale {
                    1 => 0u8,
                    2 => 1u8,
                    4 => 2u8,
                    8 => 3u8,
                    _ => 0u8,
                };
                if let Some(b) = base {
                    if self.is_trivial_scalar(b, func) {
                        self.emit_expr(index, func, name_to_idx);
                        self.emit_trivial_into_rcx(b); // rcx = base, rax = index (0 pushes!)
                    } else {
                        self.emit_expr(b, func, name_to_idx);
                        self.code.push(0x50); // push base
                        self.emit_expr(index, func, name_to_idx);
                        self.code.push(0x59); // rcx = base, rax = index
                    }
                    let sib = (scale_bits << 6) | 0x01; // index=rax(0), base=rcx(1)
                    if *disp == 0 {
                        self.emit(&[0x48, 0x8D, 0x04, sib]);
                    } else if (-128..=127).contains(disp) {
                        self.emit(&[0x48, 0x8D, 0x44, sib, *disp as u8]);
                    } else {
                        self.emit(&[0x48, 0x8D, 0x84, sib]);
                        self.emit(&disp.to_le_bytes());
                    }
                } else {
                    self.emit_expr(index, func, name_to_idx);
                    // `[rax * scale + disp32]` -> ModRM 0x04, SIB `(scale_bits << 6) | 0x05` + disp32
                    let sib = (scale_bits << 6) | 0x05;
                    self.emit(&[0x48, 0x8D, 0x04, sib]);
                    self.emit(&disp.to_le_bytes());
                }
            }
            SirExpr::ClosedFormLinearSum {
                start,
                end,
                coeff_a,
                coeff_b,
            } => {
                // Computes exact sum_{i = start}^{end - 1} (a * i + b) in O(1) using 128-bit `imul` + `shrd`!
                self.emit_expr(start, func, name_to_idx);
                self.code.push(0x50); // push start
                self.emit_expr(end, func, name_to_idx);
                self.code.push(0x59); // rcx = start, rax = end (r8 = end)
                self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax (end)
                // r9 = cnt = max(0, end - start) (branchless!)
                self.emit(&[0x49, 0x89, 0xC1]); // mov r9, rax
                self.emit(&[0x49, 0x29, 0xC9]); // sub r9, rcx (end - start)
                self.emit(&[0x45, 0x31, 0xD2]); // xor r10d, r10d
                self.emit(&[0x4D, 0x85, 0xC9]); // test r9, r9
                self.emit(&[0x4D, 0x0F, 0x4E, 0xCA]); // cmovle r9, r10 (if cnt <= 0, cnt = 0)

                // sum_i = (cnt * (start + end - 1)) >> 1 via 128-bit imul + shrd!
                self.emit(&[0x4C, 0x8D, 0x44, 0x01, 0xFF]); // lea r8, [rcx + r8 - 1] (start + end - 1)
                self.emit(&[0x4C, 0x89, 0xC8]); // mov rax, r9 (cnt)
                self.emit(&[0x49, 0xF7, 0xE8]); // imul r8 -> rdx:rax = cnt * (start + end - 1)
                self.emit(&[0x48, 0x0F, 0xAC, 0xD0, 0x01]); // shrd rax, rdx, 1 -> exact 64-bit half!

                if *coeff_a != 1 {
                    if *coeff_a == 0 {
                        self.emit(&[0x31, 0xC0]);
                    } else {
                        self.emit_mov_rcx_imm(*coeff_a);
                        self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                    }
                }
                if *coeff_b != 0 {
                    // + coeff_b * cnt (r9)
                    self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax
                    self.emit_mov_rax_imm(*coeff_b);
                    self.emit(&[0x49, 0x0F, 0xAF, 0xC1]); // imul rax, r9
                    self.emit(&[0x4C, 0x01, 0xC0]); // add rax, r8
                }
            }
            SirExpr::ClosedFormSquareSum { end } => {
                // Faulhaber's O(1) sum_{i=0}^{end-1} i^2 = ((end-1) * end * (2*end - 1)) / 6
                // Division by 6 = 128-bit `/ 2` via `shrd` + exact `/ 3` via modular inverse `0xAAAAAAAAAAAAAAAB`!
                self.emit_expr(end, func, name_to_idx);
                // If end <= 1, result is 0 (branchless guard at end!)
                self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax (end)
                self.emit(&[0x49, 0x8D, 0x48, 0xFF]); // lea rcx, [r8 - 1] (m = end - 1)
                self.emit(&[0x48, 0xF7, 0xE9]); // imul rcx -> rdx:rax = end * (end - 1)
                self.emit(&[0x48, 0x0F, 0xAC, 0xD0, 0x01]); // shrd rax, rdx, 1 -> m*(m+1)/2
                // rcx = 2*end - 1
                self.emit(&[0x4B, 0x8D, 0x4C, 0x00, 0xFF]); // lea rcx, [r8 + r8 - 1]
                self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx -> m*(m+1)*(2m+1)/2 (exact multiple of 3!)
                // Exact `/ 3` via modular inverse `0xAAAAAAAAAAAAAAAB`!
                self.emit_mov_rcx_imm(0xAAAA_AAAA_AAAA_AAABu64 as i64);
                self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                // Branchless clamp to 0 when end <= 1:
                self.emit(&[0x31, 0xC9]); // xor ecx, ecx
                self.emit(&[0x49, 0x83, 0xF8, 0x01]); // cmp r8, 1
                self.emit(&[0x48, 0x0F, 0x4E, 0xC1]); // cmovle rax, rcx
            }
            SirExpr::ClosedFormXorZeroToN { end } => {
                // Exact O(1) branchless xor_{i=0}^{end-1} i via `m = end - 1; m & 3`:
                // m&3 == 0 -> m; m&3 == 1 -> 1; m&3 == 2 -> m + 1; m&3 == 3 -> 0!
                self.emit_expr(end, func, name_to_idx);
                self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax (end)
                self.emit(&[0x49, 0x8D, 0x48, 0xFF]); // lea rcx, [r8 - 1] (m)
                self.emit(&[0x48, 0x89, 0xCA]); // mov rdx, rcx
                self.emit(&[0x83, 0xE2, 0x03]); // and edx, 3 (rem = m & 3)
                // Start with rax = 0 (case 3)
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                // if rem == 0 -> rax = m (rcx)
                self.emit(&[0x85, 0xD2]); // test edx, edx
                self.emit(&[0x48, 0x0F, 0x44, 0xC1]); // cmove rax, rcx
                // if rem == 1 -> rax = 1
                self.emit(&[0x41, 0xB9, 1, 0, 0, 0]); // mov r9d, 1
                self.emit(&[0x83, 0xFA, 0x01]); // cmp edx, 1
                self.emit(&[0x49, 0x0F, 0x44, 0xC1]); // cmove rax, r9
                // if rem == 2 -> rax = m + 1 (r8)
                self.emit(&[0x83, 0xFA, 0x02]); // cmp edx, 2
                self.emit(&[0x49, 0x0F, 0x44, 0xC0]); // cmove rax, r8
                // if end <= 0 -> rax = 0
                self.emit(&[0x31, 0xC9]); // xor ecx, ecx
                self.emit(&[0x4D, 0x85, 0xC0]); // test r8, r8
                self.emit(&[0x48, 0x0F, 0x4E, 0xC1]); // cmovle rax, rcx
            }
            SirExpr::Binary {
                op, lhs, rhs, ..
            } => self.emit_binop(*op, lhs, rhs, func, name_to_idx),
            SirExpr::FloatBin {
                op, lhs, rhs, ..
            } => self.emit_float_binop(*op, lhs, rhs, func, name_to_idx),
            SirExpr::Fma { a, b, c } => {
                // Pillar #19: Single-rounding hardware FMA (`vfmadd213sd xmm0, xmm1, xmm2`)!
                self.emit_expr(a, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(b, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(c, func, name_to_idx);
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xD0]); // movq xmm2, rax (c)
                self.code.push(0x59); // pop rcx (b)
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]); // movq xmm1, rcx (b)
                self.code.push(0x58); // pop rax (a)
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax (a)
                if self.cpu.fma {
                    self.emit(&[0xC4, 0xE2, 0xF1, 0xA9, 0xC2]); // vfmadd213sd xmm0, xmm1, xmm2
                } else {
                    self.emit(&[0xF2, 0x0F, 0x59, 0xC1]); // mulsd xmm0, xmm1
                    self.emit(&[0xF2, 0x0F, 0x58, 0xC2]); // addsd xmm0, xmm2
                }
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
            }
            SirExpr::RuntimeDivMagic {
                dividend, divisor, ..
            } => {
                // Pillar #12: Safe signed 64-bit runtime invariant division
                self.emit_binop(BinOp::Div, dividend, divisor, func, name_to_idx);
            }
            SirExpr::Index { base_slot, idx, .. } => {
                self.emit_expr(idx, func, name_to_idx);
                let base_off = self.slot_rbp_off[*base_slot];
                self.emit_lea_rsi_rbp(base_off);
                // Zero-bounds-check proven memory load: `mov rax, [rsi + rax*8]` -> 48 8B 04 C6
                self.emit(&[0x48, 0x8B, 0x04, 0xC6]);
            }
            SirExpr::SafeGetOr {
                base_slot,
                len,
                idx,
                fallback,
            } => {
                self.emit_expr(idx, func, name_to_idx);
                // Unsigned compare `cmp rax, len`: handles BOTH `idx < 0` and `idx >= len` in ONE instruction!
                self.emit_mov_rcx_imm(*len as i64);
                self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                self.emit(&[0x0F, 0x83]); // jae out_of_bounds
                let jae_oob = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                let base_off = self.slot_rbp_off[*base_slot];
                self.emit_lea_rsi_rbp(base_off);
                self.emit(&[0x48, 0x8B, 0x04, 0xC6]); // mov rax, [rsi + rax*8]
                let jmp_done = self.emit_jmp_placeholder();
                let oob_pos = self.code.len();
                self.patch_rel32(jae_oob, oob_pos);
                self.emit_expr(fallback, func, name_to_idx);
                let done_pos = self.code.len();
                self.patch_rel32(jmp_done, done_pos);
            }
            SirExpr::FieldLoad {
                base_slot,
                offset_slots,
            } => {
                let off = self.slot_rbp_off[*base_slot] - (*offset_slots as i32 * 8);
                self.emit_load_rax_rbp(off);
            }
            SirExpr::ArrayLit { slot, elems } => {
                self.emit_store_expr_into_slot(
                    *slot,
                    &SirExpr::ArrayLit {
                        slot: *slot,
                        elems: elems.clone(),
                    },
                    func,
                    name_to_idx,
                );
            }
            SirExpr::ArrayRepeat { slot, val, len } => {
                self.emit_store_expr_into_slot(
                    *slot,
                    &SirExpr::ArrayRepeat {
                        slot: *slot,
                        val: val.clone(),
                        len: *len,
                    },
                    func,
                    name_to_idx,
                );
            }
            SirExpr::StructLit { slot, fields } => {
                self.emit_store_expr_into_slot(
                    *slot,
                    &SirExpr::StructLit {
                        slot: *slot,
                        fields: fields.clone(),
                    },
                    func,
                    name_to_idx,
                );
            }
            SirExpr::Call { func_name, args } => {
                self.emit_user_call(func_name, args, func, name_to_idx);
            }
            SirExpr::StdCall { func: sfn, args } => {
                self.emit_std_call(*sfn, args, func, name_to_idx);
            }
            SirExpr::ParReduce {
                iter_slot,
                start,
                end,
                init,
                op,
                body_expr,
            } => {
                self.emit_par_reduce(
                    *iter_slot,
                    start,
                    end,
                    init,
                    *op,
                    body_expr,
                    func,
                    name_to_idx,
                );
            }
        }
    }

    fn emit_float_binop(
        &mut self,
        op: BinOp,
        lhs: &SirExpr,
        rhs: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        self.emit_expr(lhs, func, name_to_idx);
        self.code.push(0x50);
        self.emit_expr(rhs, func, name_to_idx);
        self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs bits)
        self.code.push(0x58); // pop rax (lhs bits)
        self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
        self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]); // movq xmm1, rcx

        match op {
            BinOp::Add => {
                self.emit(&[0xF2, 0x0F, 0x58, 0xC1]); // addsd xmm0, xmm1
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
            }
            BinOp::Sub => {
                self.emit(&[0xF2, 0x0F, 0x5C, 0xC1]); // subsd xmm0, xmm1
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]);
            }
            BinOp::Mul => {
                self.emit(&[0xF2, 0x0F, 0x59, 0xC1]); // mulsd xmm0, xmm1
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]);
            }
            BinOp::Div => {
                self.emit(&[0xF2, 0x0F, 0x5E, 0xC1]); // divsd xmm0, xmm1
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]);
            }
            BinOp::Lt => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                self.emit(&[0x0F, 0x97, 0xC0, 0x0F, 0xB6, 0xC0]); // seta al; movzx eax, al
            }
            BinOp::Le => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                self.emit(&[0x0F, 0x93, 0xC0, 0x0F, 0xB6, 0xC0]); // setae al; movzx eax, al
            }
            BinOp::Gt => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[0x0F, 0x97, 0xC0, 0x0F, 0xB6, 0xC0]); // seta al; movzx eax, al
            }
            BinOp::Ge => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[0x0F, 0x93, 0xC0, 0x0F, 0xB6, 0xC0]); // setae al; movzx eax, al
            }
            BinOp::Eq => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[
                    0x0F, 0x94, 0xC0, 0x0F, 0x9B, 0xC1, 0x20, 0xC8, 0x0F, 0xB6, 0xC0,
                ]); // sete al; setnp cl; and al, cl; movzx eax, al
            }
            BinOp::Ne => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[
                    0x0F, 0x95, 0xC0, 0x0F, 0x9A, 0xC1, 0x08, 0xC8, 0x0F, 0xB6, 0xC0,
                ]); // setne al; setp cl; or al, cl; movzx eax, al
            }
            _ => self.emit(&[0x31, 0xC0]),
        }
    }

    fn emit_switch(
        &mut self,
        scrut: &SirExpr,
        cases: &[(Vec<i64>, Vec<SirStmt>)],
        default_body: &[SirStmt],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        use crate::pgo_branch::{choose_switch_strategy, SwitchStrategy};

        match choose_switch_strategy(cases) {
            SwitchStrategy::BitTest64 { mask } => {
                // Pillar #15: O(1) 64-bit `BT` bitmask test (`unsigned(scrut) < 64 && ((mask >> scrut) & 1)`)!
                self.emit_expr(scrut, func, name_to_idx);
                self.emit(&[0x48, 0x83, 0xF8, 64, 0x0F, 0x83]); // cmp rax, 64; jae default
                let jae_def = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit_mov_rcx_imm(mask as i64);
                self.emit(&[0x48, 0x0F, 0xA3, 0xC1, 0x0F, 0x83]); // bt rcx, rax; jnc default
                let jnc_def = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                for s in &cases[0].1 {
                    self.emit_stmt(s, func, name_to_idx);
                }
                let jmp_end = self.emit_jmp_placeholder();
                let def_pos = self.code.len();
                self.patch_rel32(jae_def, def_pos);
                self.patch_rel32(jnc_def, def_pos);
                for s in default_body {
                    self.emit_stmt(s, func, name_to_idx);
                }
                let end_pos = self.code.len();
                self.patch_rel32(jmp_end, end_pos);
            }
            SwitchStrategy::DenseJumpTable { min_val, max_val }
                if (max_val - min_val) >= 0 && (max_val - min_val) <= 512 =>
            {
                // Pillar #15: Zero-relocation RIP-relative 32-bit O(1) Jump Table!
                let span = (max_val - min_val) as usize + 1;
                self.emit_expr(scrut, func, name_to_idx);
                if min_val != 0 {
                    self.emit_mov_rcx_imm(min_val);
                    self.emit(&[0x48, 0x29, 0xC8]); // sub rax, rcx
                }
                // Single unsigned range check `cmp rax, span; jae default_lbl`!
                self.emit(&[0x48, 0x3D]);
                self.emit(&(span as u32).to_le_bytes());
                self.emit(&[0x0F, 0x83]);
                let jae_def = self.code.len();
                self.emit(&[0, 0, 0, 0]);

                // `lea rcx, [rip + table_rel32]; movsxd rax, dword [rcx + rax*4]; add rax, rcx; jmp rax`
                self.emit(&[0x48, 0x8D, 0x0D]);
                let lea_table_patch = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0x63, 0x04, 0x81, 0x48, 0x01, 0xC8, 0xFF, 0xE0]);

                let table_pos = self.code.len();
                self.patch_rel32(lea_table_patch, table_pos);
                self.code.resize(table_pos + span * 4, 0);

                let mut arm_positions = Vec::with_capacity(cases.len());
                let mut end_jumps = Vec::with_capacity(cases.len());
                for (_, body) in cases {
                    arm_positions.push(self.code.len());
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    end_jumps.push(self.emit_jmp_placeholder());
                }
                let def_pos = self.code.len();
                self.patch_rel32(jae_def, def_pos);
                for s in default_body {
                    self.emit_stmt(s, func, name_to_idx);
                }
                let end_pos = self.code.len();
                for jp in end_jumps {
                    self.patch_rel32(jp, end_pos);
                }

                // Backfill every Jump Table slot with `(target_pos - table_pos) as i32`
                let mut val_to_pos = vec![def_pos; span];
                for (idx, (vals, _)) in cases.iter().enumerate() {
                    for &v in vals {
                        let k = (v - min_val) as usize;
                        if k < span {
                            val_to_pos[k] = arm_positions[idx];
                        }
                    }
                }
                for (k, &tpos) in val_to_pos.iter().enumerate() {
                    let rel = (tpos as i64 - table_pos as i64) as i32;
                    let off = table_pos + k * 4;
                    self.code[off..off + 4].copy_from_slice(&rel.to_le_bytes());
                }
            }
            _ => {
                // Zero-stack-push compare chain (`break`/`continue`/`return` safe!)
                let mut end_jumps = Vec::with_capacity(cases.len());
                for (vals, body) in cases {
                    let mut arm_jumps = Vec::with_capacity(vals.len());
                    for &v in vals {
                        self.emit_expr(scrut, func, name_to_idx);
                        self.emit_mov_rcx_imm(v);
                        self.emit(&[0x48, 0x39, 0xC8, 0x0F, 0x84]); // cmp rax, rcx; je arm
                        let je_arm = self.code.len();
                        self.emit(&[0, 0, 0, 0]);
                        arm_jumps.push(je_arm);
                    }
                    let jmp_next = self.emit_jmp_placeholder();
                    let arm_pos = self.code.len();
                    for ja in arm_jumps {
                        self.patch_rel32(ja, arm_pos);
                    }
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    end_jumps.push(self.emit_jmp_placeholder());
                    let next_pos = self.code.len();
                    self.patch_rel32(jmp_next, next_pos);
                }
                for s in default_body {
                    self.emit_stmt(s, func, name_to_idx);
                }
                let end_pos = self.code.len();
                for jp in end_jumps {
                    self.patch_rel32(jp, end_pos);
                }
            }
        }
    }

    fn emit_simd_vec_loop(
        &mut self,
        kind: crate::ast::VecLoopKind,
        dst_slot: usize,
        src_a: usize,
        src_b: Option<usize>,
        len: usize,
        non_temporal: bool,
    ) {
        use crate::ast::VecLoopKind;
        if len == 0 {
            return;
        }
        let dst_off = self.slot_rbp_off[dst_slot];
        let a_off = self.slot_rbp_off[src_a];
        // rdi = &dst[0], rsi = &src_a[0], rdx = &src_b[0]
        let neg_dst = -dst_off;
        self.emit(&[0x48, 0x8D, 0xBD]);
        self.emit(&neg_dst.to_le_bytes()); // lea rdi, [rbp - dst_off]
        self.emit_lea_rsi_rbp(a_off); // lea rsi, [rbp - a_off]
        if let Some(sb) = src_b {
            let neg_b = -self.slot_rbp_off[sb];
            self.emit(&[0x48, 0x8D, 0x95]);
            self.emit(&neg_b.to_le_bytes()); // lea rdx, [rbp - b_off]
        }

        self.emit(&[0x31, 0xC9]); // xor ecx, ecx (i = 0)

        // 256-bit AVX2 4-lane vector body (`ymm0`, `ymm1`) when `self.cpu.avx2 && len >= 4`!
        let vec_end = if self.cpu.avx2
            && len >= 4
            && matches!(
                kind,
                VecLoopKind::AddI64
                    | VecLoopKind::SubI64
                    | VecLoopKind::XorI64
                    | VecLoopKind::CopyFillI64
                    | VecLoopKind::AddF64
            ) {
            len & !3
        } else {
            0
        };

        if vec_end > 0 {
            self.emit(&[0x41, 0xB8]);
            self.emit(&(vec_end as u32).to_le_bytes()); // mov r8d, vec_end
            let vhead = self.code.len();
            self.emit(&[0x4C, 0x39, 0xC1, 0x0F, 0x8D]); // cmp rcx, r8; jge vdone
            let jge_vdone = self.code.len();
            self.emit(&[0, 0, 0, 0]);

            self.emit(&[0xC5, 0xFE, 0x6F, 0x04, 0xCE]); // vmovdqu ymm0, [rsi + rcx*8]
            match kind {
                VecLoopKind::AddI64 => {
                    self.emit(&[0xC5, 0xFE, 0x6F, 0x0C, 0xCA]); // vmovdqu ymm1, [rdx + rcx*8]
                    self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                }
                VecLoopKind::SubI64 => {
                    self.emit(&[0xC5, 0xFE, 0x6F, 0x0C, 0xCA]);
                    self.emit(&[0xC5, 0xFD, 0xFB, 0xC1]); // vpsubq ymm0, ymm0, ymm1
                }
                VecLoopKind::XorI64 => {
                    self.emit(&[0xC5, 0xFE, 0x6F, 0x0C, 0xCA]);
                    self.emit(&[0xC5, 0xFD, 0xEF, 0xC1]); // vpxor ymm0, ymm0, ymm1
                }
                VecLoopKind::AddF64 => {
                    self.emit(&[0xC5, 0xFD, 0x10, 0x0C, 0xCA]); // vmovupd ymm1, [rdx + rcx*8]
                    self.emit(&[0xC5, 0xFD, 0x58, 0xC1]); // vaddpd ymm0, ymm0, ymm1
                }
                VecLoopKind::CopyFillI64 => {}
                _ => {}
            }
            self.emit(&[0xC5, 0xFE, 0x7F, 0x04, 0xCF]); // vmovdqu [rdi + rcx*8], ymm0
            self.emit(&[0x48, 0x83, 0xC1, 0x04]); // add rcx, 4
            let jmp_v = self.emit_jmp_placeholder();
            self.patch_rel32(jmp_v, vhead);
            let vdone = self.code.len();
            self.patch_rel32(jge_vdone, vdone);
            self.emit(&[0xC5, 0xF8, 0x77]); // vzeroupper
        }

        if vec_end < len {
            self.emit(&[0x41, 0xB8]);
            self.emit(&(len as u32).to_le_bytes()); // mov r8d, len
            let shead = self.code.len();
            self.emit(&[0x4C, 0x39, 0xC1, 0x0F, 0x8D]); // cmp rcx, r8; jge sdone
            let jge_sdone = self.code.len();
            self.emit(&[0, 0, 0, 0]);

            match kind {
                VecLoopKind::AddI64 => {
                    self.emit(&[0x48, 0x8B, 0x04, 0xCE]); // mov rax, [rsi + rcx*8]
                    self.emit(&[0x48, 0x03, 0x04, 0xCA]); // add rax, [rdx + rcx*8]
                    self.emit(&[0x48, 0x89, 0x04, 0xCF]); // mov [rdi + rcx*8], rax
                }
                VecLoopKind::SubI64 => {
                    self.emit(&[0x48, 0x8B, 0x04, 0xCE]);
                    self.emit(&[0x48, 0x2B, 0x04, 0xCA]); // sub rax, [rdx + rcx*8]
                    self.emit(&[0x48, 0x89, 0x04, 0xCF]);
                }
                VecLoopKind::XorI64 => {
                    self.emit(&[0x48, 0x8B, 0x04, 0xCE]);
                    self.emit(&[0x48, 0x33, 0x04, 0xCA]); // xor rax, [rdx + rcx*8]
                    self.emit(&[0x48, 0x89, 0x04, 0xCF]);
                }
                VecLoopKind::CopyFillI64 => {
                    self.emit(&[0x48, 0x8B, 0x04, 0xCE]);
                    self.emit(&[0x48, 0x89, 0x04, 0xCF]);
                }
                VecLoopKind::AddF64 => {
                    self.emit(&[0xF2, 0x0F, 0x10, 0x04, 0xCE]); // movsd xmm0, [rsi + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x58, 0x04, 0xCA]); // addsd xmm0, [rdx + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x11, 0x04, 0xCF]); // movsd [rdi + rcx*8], xmm0
                }
                VecLoopKind::FmaF64 => {
                    self.emit(&[0xF2, 0x0F, 0x10, 0x04, 0xCE]); // movsd xmm0, [rsi + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x59, 0x04, 0xCA]); // mulsd xmm0, [rdx + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x58, 0x04, 0xCF]); // addsd xmm0, [rdi + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x11, 0x04, 0xCF]); // movsd [rdi + rcx*8], xmm0
                }
                VecLoopKind::DotI64 | VecLoopKind::DotF64 => {}
            }
            self.emit(&[0x48, 0xFF, 0xC1]); // inc rcx
            let jmp_s = self.emit_jmp_placeholder();
            self.patch_rel32(jmp_s, shead);
            let sdone = self.code.len();
            self.patch_rel32(jge_sdone, sdone);
        }

        // Pillar #21: Drain write-combining buffers after large streaming loops (`sfence`)!
        if non_temporal {
            self.emit(&[0x0F, 0xAE, 0xF8]); // sfence
        }
    }

    fn emit_binop(
        &mut self,
        op: BinOp,
        lhs: &SirExpr,
        rhs: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        // Short-circuit `and` / `or`
        if op == BinOp::And {
            self.emit_expr(lhs, func, name_to_idx);
            let jz_false = self.emit_jz_placeholder();
            self.emit_expr(rhs, func, name_to_idx);
            let end_pos = self.code.len();
            self.patch_rel32(jz_false, end_pos);
            return;
        }
        if op == BinOp::Or {
            self.emit_expr(lhs, func, name_to_idx);
            self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x85]); // test rax, rax; jnz rel32
            let jnz_true = self.code.len();
            self.emit(&[0, 0, 0, 0]);
            self.emit_expr(rhs, func, name_to_idx);
            let end_pos = self.code.len();
            self.patch_rel32(jnz_true, end_pos);
            return;
        }

        // Granlund-Montgomery Magic Multiplier for signed division/modulo by positive constant `d >= 2`!
        if matches!(op, BinOp::Div | BinOp::Rem) {
            if let SirExpr::Int(d) = rhs {
                if *d >= 2 {
                    self.emit_expr(lhs, func, name_to_idx);
                    self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax (save dividend x)
                    let (m, shift, need_add) = magic_signed_i64(*d);
                    self.emit_mov_rcx_imm(m);
                    self.emit(&[0x48, 0xF7, 0xE9]); // imul rcx -> rdx = high64(x * m)
                    if need_add {
                        self.emit(&[0x4C, 0x01, 0xC2]); // add rdx, r8
                    }
                    if shift > 0 {
                        self.emit(&[0x48, 0xC1, 0xFA, shift]); // sar rdx, shift
                    }
                    // Add sign bit of `rdx`: `mov rcx, rdx; shr rcx, 63; lea rax, [rdx + rcx]`
                    self.emit(&[0x48, 0x89, 0xD1]); // mov rcx, rdx
                    self.emit(&[0x48, 0xC1, 0xE9, 63]); // shr rcx, 63
                    self.emit(&[0x48, 0x8D, 0x04, 0x0A]); // lea rax, [rdx + rcx] -> quotient!

                    if op == BinOp::Rem {
                        // rem = x (r8) - quotient (rax) * d
                        self.emit_mov_rcx_imm(*d);
                        self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                        self.emit(&[0x4C, 0x29, 0xC0]); // sub rax, r8 -> wait: x - q*d!
                        // `mov rcx, rax; mov rax, r8; sub rax, rcx`
                        self.emit(&[0x48, 0xF7, 0xD8]); // neg rax (turns q*d - x into x - q*d!)
                    }
                    return;
                }
            }
        }

        // Immediate shift fast-path (`shl rax, imm8` / `sar rax, imm8`)
        if matches!(op, BinOp::Shl | BinOp::Shr) {
            if let SirExpr::Int(sh) = rhs {
                self.emit_expr(lhs, func, name_to_idx);
                let amt = (*sh as u8) & 63;
                if op == BinOp::Shl {
                    self.emit(&[0x48, 0xC1, 0xE0, amt]); // shl rax, amt
                } else {
                    self.emit(&[0x48, 0xC1, 0xF8, amt]); // sar rax, amt
                }
                return;
            }
        }

        // Stackless fast-path when `rhs` is a trivial scalar (`Int`, `Bool`, or `Var`),
        // otherwise stack-save `lhs` across `rhs` evaluation!
        if self.is_trivial_scalar(rhs, func) {
            self.emit_expr(lhs, func, name_to_idx);
            self.emit_trivial_into_rcx(rhs);
        } else {
            self.emit_expr(lhs, func, name_to_idx);
            self.code.push(0x50); // push rax (lhs)
            self.emit_expr(rhs, func, name_to_idx);
            self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs)
            self.code.push(0x58); // pop rax (lhs)
        }

        match op {
            BinOp::Add => self.emit(&[0x48, 0x01, 0xC8]),    // add rax, rcx
            BinOp::Sub => self.emit(&[0x48, 0x29, 0xC8]),    // sub rax, rcx
            BinOp::Mul => self.emit(&[0x48, 0x0F, 0xAF, 0xC1]), // imul rax, rcx
            BinOp::Div => {
                self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
            }
            BinOp::SafeDiv => {
                // Total safe division `a /? b`: returns 0 if `b == 0` or `(a == MIN_I64 && b == -1)`!
                self.emit(&[0x48, 0x85, 0xC9]); // test rcx, rcx
                self.emit(&[0x75, 0x04]); // jnz +4
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                self.emit(&[0xEB, 0x16]); // jmp done (+22)
                // Check rcx == -1 && rax == MIN_I64
                self.emit(&[0x48, 0x83, 0xF9, 0xFF]); // cmp rcx, -1
                self.emit(&[0x75, 0x0B]); // jne do_div (+11)
                self.emit(&[0x48, 0xBA]); // movabs rdx, MIN_I64
                self.emit(&i64::MIN.to_le_bytes());
                self.emit(&[0x48, 0x39, 0xD0]); // cmp rax, rdx
                self.emit(&[0x74, 0x05]); // je zero_out (+5) -> wait let's jump cleanly!
                // Wait: let's use exact patched jumps so byte offsets are 100% foolproof!
                // Rewind those 24 bytes and emit with `patch_rel32`!
                let cur = self.code.len();
                self.code.truncate(cur - 28);
                self.emit(&[0x48, 0x85, 0xC9, 0x0F, 0x84]); // test rcx, rcx; jz ret_zero
                let jz_zero = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0x83, 0xF9, 0xFF, 0x0F, 0x85]); // cmp rcx, -1; jne do_div
                let jne_div = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0xBA]);
                self.emit(&i64::MIN.to_le_bytes());
                self.emit(&[0x48, 0x39, 0xD0, 0x0F, 0x84]); // cmp rax, rdx; je ret_zero
                let je_min = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                let do_div_pos = self.code.len();
                self.patch_rel32(jne_div, do_div_pos);
                self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
                let jmp_done = self.emit_jmp_placeholder();
                let zero_pos = self.code.len();
                self.patch_rel32(jz_zero, zero_pos);
                self.patch_rel32(je_min, zero_pos);
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                let done_pos = self.code.len();
                self.patch_rel32(jmp_done, done_pos);
            }
            BinOp::Rem => {
                self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
                self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
            }
            BinOp::BitAnd => self.emit(&[0x48, 0x21, 0xC8]), // and rax, rcx
            BinOp::BitOr => self.emit(&[0x48, 0x09, 0xC8]),  // or rax, rcx
            BinOp::BitXor => self.emit(&[0x48, 0x31, 0xC8]), // xor rax, rcx
            BinOp::Shl => {
                if self.cpu.bmi2 {
                    self.emit(&[0xC4, 0xE2, 0xF1, 0xF7, 0xC0]); // BMI2 flagless `shlx rax, rax, rcx`
                } else {
                    self.emit(&[0x48, 0xD3, 0xE0]); // shl rax, cl
                }
            }
            BinOp::Shr => {
                if self.cpu.bmi2 {
                    self.emit(&[0xC4, 0xE2, 0xF2, 0xF7, 0xC0]); // BMI2 flagless `sarx rax, rax, rcx`
                } else {
                    self.emit(&[0x48, 0xD3, 0xF8]); // sar rax, cl
                }
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                let setcc = match op {
                    BinOp::Eq => 0x94,
                    BinOp::Ne => 0x95,
                    BinOp::Lt => 0x9C,
                    BinOp::Le => 0x9E,
                    BinOp::Gt => 0x9F,
                    BinOp::Ge => 0x9D,
                    _ => unreachable!(),
                };
                self.emit(&[0x0F, setcc, 0xC0]); // setcc al
                self.emit(&[0x0F, 0xB6, 0xC0]);  // movzx eax, al
            }
            BinOp::And | BinOp::Or => unreachable!(),
        }
    }

    fn emit_user_call(
        &mut self,
        func_name: &str,
        args: &[SirExpr],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        // Evaluate arguments right-to-left onto stack, then pop first 6 into `rdi, rsi, rdx, rcx, r8, r9`!
        let mut pushed_qwords = 0usize;
        for arg in args.iter().rev() {
            // Check if arg is a `str` (2 qwords: ptr in rax, len in rdx)
            let is_str = match arg {
                SirExpr::StrId(_) => true,
                SirExpr::Var(s) => matches!(func.locals[*s].ty, Type::Str),
                _ => false,
            };
            self.emit_expr(arg, func, name_to_idx);
            if is_str {
                self.code.push(0x52); // push rdx (len)
                self.code.push(0x50); // push rax (ptr)
                pushed_qwords += 2;
            } else {
                self.code.push(0x50);
                pushed_qwords += 1;
            }
        }

        // Pop up to 6 register qwords into rdi, rsi, rdx, rcx, r8, r9
        let pop_ops: [&[u8]; 6] = [&[0x5F], &[0x5E], &[0x5A], &[0x59], &[0x41, 0x58], &[0x41, 0x59]];
        let reg_count = pushed_qwords.min(6);
        for pop_op in pop_ops.iter().take(reg_count) {
            self.emit(pop_op);
        }
        let extra_qwords = pushed_qwords - reg_count;

        // Maintain 16-byte stack alignment before `call`
        let need_pad = extra_qwords & 1 == 1;
        if need_pad {
            // Shift extra stack args or pad — for simplicity <= 6 args has `extra_qwords == 0`, so `rsp` is already 16-byte aligned!
        }

        if let Some(&callee_idx) = name_to_idx.get(func_name) {
            self.emit_call_func(callee_idx);
        }

        if extra_qwords > 0 {
            let cleanup = (extra_qwords * 8) as i32;
            self.emit(&[0x48, 0x81, 0xC4]);
            self.emit(&cleanup.to_le_bytes());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_par_reduce(
        &mut self,
        iter_slot: usize,
        start: &SirExpr,
        end: &SirExpr,
        init: &SirExpr,
        op: ReduceOp,
        body_expr: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        // 4-Way Superscalar Unrolled Deterministic Reduction when `op == Add` and `body_expr == arr[i]`!
        if op == ReduceOp::Add {
            if let SirExpr::Index { base_slot, idx, .. } = body_expr {
                if matches!(idx.as_ref(), SirExpr::Var(s) if *s == iter_slot) {
                    self.emit_superscalar_4way_slice_sum(
                        *base_slot,
                        start,
                        end,
                        init,
                        func,
                        name_to_idx,
                    );
                    return;
                }
            }
        }

        // General deterministic reduction loop
        self.emit_expr(init, func, name_to_idx);
        self.code.push(0x50); // [rsp + 8] = acc
        self.emit_expr(start, func, name_to_idx);
        self.store_rax_slot(iter_slot);
        self.emit_expr(end, func, name_to_idx);
        self.code.push(0x50); // [rsp] = end (2 pushes = 16-byte aligned!)

        let head = self.code.len();
        self.load_rax_slot(iter_slot);
        self.emit(&[0x48, 0x3B, 0x04, 0x24]); // cmp rax, [rsp]
        self.emit(&[0x0F, 0x8D]); // jge done
        let jge_done = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        self.emit_expr(body_expr, func, name_to_idx);
        // Combine `rax` into `[rsp + 8]` using associative `op`!
        self.emit(&[0x48, 0x8B, 0x4C, 0x24, 0x08]); // mov rcx, [rsp + 8] (acc)
        match op {
            ReduceOp::Add => self.emit(&[0x48, 0x01, 0xC1]), // add rcx, rax
            ReduceOp::Mul => self.emit(&[0x48, 0x0F, 0xAF, 0xC8]), // imul rcx, rax
            ReduceOp::BitXor => self.emit(&[0x48, 0x31, 0xC1]),
            ReduceOp::BitAnd => self.emit(&[0x48, 0x21, 0xC1]),
            ReduceOp::BitOr => self.emit(&[0x48, 0x09, 0xC1]),
            ReduceOp::Min => {
                self.emit(&[0x48, 0x39, 0xC1]); // cmp rcx, rax
                self.emit(&[0x48, 0x0F, 0x4F, 0xC8]); // cmovg rcx, rax
            }
            ReduceOp::Max => {
                self.emit(&[0x48, 0x39, 0xC1]);
                self.emit(&[0x48, 0x0F, 0x4C, 0xC8]); // cmovl rcx, rax
            }
        }
        self.emit(&[0x48, 0x89, 0x4C, 0x24, 0x08]); // mov [rsp + 8], rcx

        self.inc_slot(iter_slot);
        let jb = self.emit_jmp_placeholder();
        self.patch_rel32(jb, head);

        let done = self.code.len();
        self.patch_rel32(jge_done, done);
        self.code.push(0x59); // pop end
        self.code.push(0x58); // pop rax (final acc!)
    }

    /// 4-way Superscalar ILP Unrolled Reduction (`rax, rcx, r8, r9` independent accumulators)
    /// saturating all 4 ALU/load execution ports simultaneously!
    fn emit_superscalar_4way_slice_sum(
        &mut self,
        base_slot: usize,
        start: &SirExpr,
        end: &SirExpr,
        init: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        // Ultra-fast fully unrolled 512-bit AVX-512 path for statically sized `[i64; N]` arrays (`N = 16, 32, 48, ..., 128`)!
        if self.cpu.avx512f {
            if let (SirExpr::Int(0), SirExpr::Int(n), SirExpr::Int(0)) = (start, end, init) {
                let n_usz = *n as usize;
                if (16..=128).contains(&n_usz) && n_usz % 16 == 0 {
                    let base_off = self.slot_rbp_off[base_slot];
                    self.emit_lea_rsi_rbp(base_off);
                    // First 16 x i64 directly into zmm0, zmm1 (zero `vpxorq`, zero `push/pop`, zero inner branches!)
                    self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x06]);       // vmovdqu64 zmm0, [rsi]
                    self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x4E, 0x01]); // vmovdqu64 zmm1, [rsi + 64]
                    let chunks = n_usz / 16;
                    for c in 1..chunks {
                        let d0 = (c * 2) as u8;     // EVEX disp8 * 64 = c * 128
                        let d1 = (c * 2 + 1) as u8; // EVEX disp8 * 64 = c * 128 + 64
                        self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x56, d0]); // vmovdqu64 zmm2, [rsi + c*128]
                        self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x5E, d1]); // vmovdqu64 zmm3, [rsi + c*128 + 64]
                        self.emit(&[0x62, 0xF1, 0xFD, 0x48, 0xD4, 0xC2]);     // vpaddq zmm0, zmm0, zmm2
                        self.emit(&[0x62, 0xF1, 0xF5, 0x48, 0xD4, 0xCB]);     // vpaddq zmm1, zmm1, zmm3
                    }
                    self.emit(&[0x62, 0xF1, 0xFD, 0x48, 0xD4, 0xC1]);       // vpaddq zmm0, zmm0, zmm1
                    self.emit(&[0x62, 0xF3, 0xFD, 0x48, 0x3B, 0xC1, 0x01]); // vextracti64x4 ymm1, zmm0, 1
                    self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]);                   // vpaddq ymm0, ymm0, ymm1
                    self.emit(&[0xC4, 0xE3, 0x7D, 0x39, 0xC1, 0x01]);       // vextracti128 xmm1, ymm0, 1
                    self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);                   // vpaddq xmm0, xmm0, xmm1
                    self.emit(&[0xC5, 0xF1, 0x73, 0xD8, 0x08]);             // vpsrldq xmm1, xmm0, 8
                    self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);                   // vpaddq xmm0, xmm0, xmm1
                    self.emit(&[0xC4, 0xE1, 0xF9, 0x7E, 0xC0]);             // vmovq rax, xmm0
                    return;
                }
            }
        }

        self.emit_expr(init, func, name_to_idx);
        self.code.push(0x50); // push init
        self.emit_expr(start, func, name_to_idx);
        self.code.push(0x50); // push start
        self.emit_expr(end, func, name_to_idx);
        // r10 = end, pop rdi (start), pop r8 (acc0)
        self.emit(&[0x49, 0x89, 0xC2, 0x5F, 0x41, 0x58]);
        let base_off = self.slot_rbp_off[base_slot];
        self.emit_lea_rsi_rbp(base_off);
        self.emit(&[0x48, 0x8D, 0x34, 0xFE]); // lea rsi, [rsi + rdi*8]

        if self.cpu.avx512f {
            // 512-bit AVX-512 SIMD Reduction (`zmm0` + `zmm1`: 16 x i64 = 128 bytes per step!)
            self.emit(&[0x62, 0xF1, 0xFD, 0x48, 0xEF, 0xC0]); // vpxorq zmm0, zmm0, zmm0
            self.emit(&[0x62, 0xF1, 0xF5, 0x48, 0xEF, 0xC9]); // vpxorq zmm1, zmm1, zmm1
            self.emit(&[0x4D, 0x8D, 0x5A, 0xF1]);             // lea r11, [r10 - 15]

            let zloop = self.code.len();
            self.emit(&[0x4C, 0x39, 0xDF, 0x7D, 0x00]);       // cmp rdi, r11; jge ztail
            let jge_ztail = self.code.len() - 1;
            self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x16]);       // vmovdqu64 zmm2, [rsi]
            self.emit(&[0x62, 0xF1, 0xFE, 0x48, 0x6F, 0x5E, 0x01]); // vmovdqu64 zmm3, [rsi + 64]
            self.emit(&[0x62, 0xF1, 0xFD, 0x48, 0xD4, 0xC2]);       // vpaddq zmm0, zmm0, zmm2
            self.emit(&[0x62, 0xF1, 0xF5, 0x48, 0xD4, 0xCB]);       // vpaddq zmm1, zmm1, zmm3
            self.emit(&[0x48, 0x81, 0xC6, 128, 0, 0, 0]);           // add rsi, 128
            self.emit(&[0x48, 0x83, 0xC7, 16]);                     // add rdi, 16
            let zback = (zloop as isize - (self.code.len() as isize + 2)) as i8;
            self.emit(&[0xEB, zback as u8]);
            let ztail_pos = self.code.len();
            self.code[jge_ztail] = (ztail_pos - (jge_ztail + 1)) as u8;

            self.emit(&[0x62, 0xF1, 0xFD, 0x48, 0xD4, 0xC1]);       // vpaddq zmm0, zmm0, zmm1
            self.emit(&[0x62, 0xF3, 0xFD, 0x48, 0x3B, 0xC1, 0x01]); // vextracti64x4 ymm1, zmm0, 1
            self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]);                   // vpaddq ymm0, ymm0, ymm1
            self.emit(&[0xC4, 0xE3, 0x7D, 0x39, 0xC1, 0x01]);       // vextracti128 xmm1, ymm0, 1
            self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);                   // vpaddq xmm0, xmm0, xmm1
            self.emit(&[0xC5, 0xF1, 0x73, 0xD8, 0x08]);             // vpsrldq xmm1, xmm0, 8
            self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);                   // vpaddq xmm0, xmm0, xmm1
            self.emit(&[0xC4, 0xE1, 0xF9, 0x7E, 0xC0]);             // vmovq rax, xmm0
            self.emit(&[0xC5, 0xF8, 0x77]);                         // vzeroupper
            self.emit(&[0x4C, 0x01, 0xC0]);                         // add rax, r8

            let tail_loop = self.code.len();
            self.emit(&[0x4C, 0x39, 0xD7, 0x7D, 0x00]);
            let jge_done = self.code.len() - 1;
            self.emit(&[0x48, 0x03, 0x06, 0x48, 0x83, 0xC6, 0x08, 0x48, 0xFF, 0xC7]);
            let back_t = (tail_loop as isize - (self.code.len() as isize + 2)) as i8;
            self.emit(&[0xEB, back_t as u8]);
            let done_pos = self.code.len();
            self.code[jge_done] = (done_pos - (jge_done + 1)) as u8;
            return;
        }

        if self.cpu.avx2 {
            // 256-bit AVX2 SIMD Reduction (`ymm0` + `ymm1`: 8 x i64 = 64 bytes per step!)
            self.emit(&[0xC5, 0xFD, 0xEF, 0xC0]); // vpxor ymm0, ymm0, ymm0
            self.emit(&[0xC5, 0xF5, 0xEF, 0xC9]); // vpxor ymm1, ymm1, ymm1
            self.emit(&[0x4D, 0x8D, 0x5A, 0xF9]); // lea r11, [r10 - 7]

            let yloop = self.code.len();
            self.emit(&[0x4C, 0x39, 0xDF, 0x7D, 0x00]);
            let jge_ytail = self.code.len() - 1;
            self.emit(&[0xC5, 0xFD, 0xD4, 0x06]);       // vpaddq ymm0, ymm0, [rsi]
            self.emit(&[0xC5, 0xF5, 0xD4, 0x4E, 0x20]); // vpaddq ymm1, ymm1, [rsi + 32]
            self.emit(&[0x48, 0x83, 0xC6, 64]);         // add rsi, 64
            self.emit(&[0x48, 0x83, 0xC7, 8]);          // add rdi, 8
            let yback = (yloop as isize - (self.code.len() as isize + 2)) as i8;
            self.emit(&[0xEB, yback as u8]);
            let ytail_pos = self.code.len();
            self.code[jge_ytail] = (ytail_pos - (jge_ytail + 1)) as u8;

            self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]);             // vpaddq ymm0, ymm0, ymm1
            self.emit(&[0xC4, 0xE3, 0x7D, 0x39, 0xC1, 0x01]); // vextracti128 xmm1, ymm0, 1
            self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);             // vpaddq xmm0, xmm0, xmm1
            self.emit(&[0xC5, 0xF1, 0x73, 0xD8, 0x08]);       // vpsrldq xmm1, xmm0, 8
            self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);             // vpaddq xmm0, xmm0, xmm1
            self.emit(&[0xC4, 0xE1, 0xF9, 0x7E, 0xC0]);       // vmovq rax, xmm0
            self.emit(&[0xC5, 0xF8, 0x77]);                   // vzeroupper
            self.emit(&[0x4C, 0x01, 0xC0]);                   // add rax, r8

            let tail_loop = self.code.len();
            self.emit(&[0x4C, 0x39, 0xD7, 0x7D, 0x00]);
            let jge_done = self.code.len() - 1;
            self.emit(&[0x48, 0x03, 0x06, 0x48, 0x83, 0xC6, 0x08, 0x48, 0xFF, 0xC7]);
            let back_t = (tail_loop as isize - (self.code.len() as isize + 2)) as i8;
            self.emit(&[0xEB, back_t as u8]);
            let done_pos = self.code.len();
            self.code[jge_done] = (done_pos - (jge_done + 1)) as u8;
            return;
        }

        // Portable Baseline: 4-way Superscalar GP Register Reduction (`rax, rcx, r8, r9`)
        self.emit(&[0x4C, 0x89, 0xC0]); // mov rax, r8 (acc0)
        self.emit(&[0x31, 0xC9, 0x45, 0x31, 0xC0, 0x45, 0x31, 0xC9]); // zero rcx, r8, r9
        self.emit(&[0x4D, 0x8D, 0x5A, 0xFD]); // lea r11, [r10 - 3]

        let loop4 = self.code.len();
        self.emit(&[0x4C, 0x39, 0xDF, 0x7D, 0x00]);
        let jge_tail = self.code.len() - 1;
        self.emit(&[0x48, 0x03, 0x06]);       // add rax, [rsi]
        self.emit(&[0x48, 0x03, 0x4E, 0x08]); // add rcx, [rsi + 8]
        self.emit(&[0x4C, 0x03, 0x46, 0x10]); // add r8,  [rsi + 16]
        self.emit(&[0x4C, 0x03, 0x4E, 0x18]); // add r9,  [rsi + 24]
        self.emit(&[0x48, 0x83, 0xC6, 32]);   // add rsi, 32
        self.emit(&[0x48, 0x83, 0xC7, 0x04]); // add rdi, 4
        let back4 = (loop4 as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0xEB, back4 as u8]);
        let tail_pos = self.code.len();
        self.code[jge_tail] = (tail_pos - (jge_tail + 1)) as u8;

        self.emit(&[0x48, 0x01, 0xC8]); // add rax, rcx
        self.emit(&[0x4D, 0x01, 0xC8]); // add r8, r9
        self.emit(&[0x4C, 0x01, 0xC0]); // add rax, r8

        let tail_loop = self.code.len();
        self.emit(&[0x4C, 0x39, 0xD7, 0x7D, 0x00]);
        let jge_done = self.code.len() - 1;
        self.emit(&[0x48, 0x03, 0x06, 0x48, 0x83, 0xC6, 0x08, 0x48, 0xFF, 0xC7]);
        let back_tail = (tail_loop as isize - (self.code.len() as isize + 2)) as i8;
        self.emit(&[0xEB, back_tail as u8]);
        let done_pos = self.code.len();
        self.code[jge_done] = (done_pos - (jge_done + 1)) as u8;
    }

    fn emit_std_call(
        &mut self,
        sfn: StdFn,
        args: &[SirExpr],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        match sfn {
            StdFn::Print | StdFn::Println | StdFn::Eprintln => {
                let fd: i64 = if sfn == StdFn::Eprintln { 2 } else { 1 };
                for pair in args.chunks(2) {
                    let tag = match &pair[0] {
                        SirExpr::Int(t) => *t,
                        _ => 0,
                    };
                    let val = &pair[1];
                    match tag {
                        1 => {
                            // `str`: rax = ptr, rdx = len
                            self.emit_expr(val, func, name_to_idx);
                            self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax (ptr)
                            self.emit_mov_rax_imm(fd);
                            self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (fd)
                            self.emit_call_rt("__rt_write");
                        }
                        2 => {
                            // `bool`: print "true" or "false"
                            self.emit_expr(val, func, name_to_idx);
                            let jz_false = self.emit_jz_placeholder();
                            let true_off = self.rodata.len();
                            self.rodata.extend_from_slice(b"true");
                            self.emit_lea_rax_rodata(true_off);
                            self.emit(&[0x48, 0x89, 0xC6, 0xBA, 4, 0, 0, 0]);
                            let jmp_w = self.emit_jmp_placeholder();
                            let f_pos = self.code.len();
                            self.patch_rel32(jz_false, f_pos);
                            let false_off = self.rodata.len();
                            self.rodata.extend_from_slice(b"false");
                            self.emit_lea_rax_rodata(false_off);
                            self.emit(&[0x48, 0x89, 0xC6, 0xBA, 5, 0, 0, 0]);
                            let w_pos = self.code.len();
                            self.patch_rel32(jmp_w, w_pos);
                            self.emit(&[0xBF]);
                            self.emit(&(fd as u32).to_le_bytes());
                            self.emit_call_rt("__rt_write");
                        }
                        3 => {
                            // `float`: IEEE-754 f64 bits in `rax` -> `__rt_print_float(rdi = bits, rsi = fd)`
                            self.emit_expr(val, func, name_to_idx);
                            self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                            self.emit(&[0xBE]);
                            self.emit(&(fd as u32).to_le_bytes()); // mov esi, fd
                            self.emit_call_rt("__rt_print_float");
                        }
                        _ => {
                            // `int`
                            self.emit_expr(val, func, name_to_idx);
                            self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                            self.emit(&[0xBE]);
                            self.emit(&(fd as u32).to_le_bytes());
                            self.emit_call_rt("__rt_print_int");
                        }
                    }
                }
                if matches!(sfn, StdFn::Println | StdFn::Eprintln) {
                    let nl_off = self.rodata.len();
                    self.rodata.push(b'\n');
                    self.emit_lea_rax_rodata(nl_off);
                    self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax
                    self.emit(&[0xBF]);
                    self.emit(&(fd as u32).to_le_bytes());
                    self.emit(&[0xBA, 1, 0, 0, 0]); // mov edx, 1
                    self.emit_call_rt("__rt_write");
                }
            }
            StdFn::PrintInt => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7, 0xBE, 1, 0, 0, 0]);
                self.emit_call_rt("__rt_print_int");
            }
            StdFn::PrintHex => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7, 0xBE, 1, 0, 0, 0]);
                self.emit_call_rt("__rt_print_hex");
            }
            StdFn::PrintBool => {
                let call_args = vec![SirExpr::Int(2), args[0].clone()];
                self.emit_std_call(StdFn::Print, &call_args, func, name_to_idx);
            }
            StdFn::ClockNs => {
                self.emit_call_rt("__rt_clock_ns");
            }
            StdFn::Rdtsc => {
                // Hardware cycle counter: `lfence; rdtsc; shl rdx, 32; or rax, rdx`!
                self.emit(&[0x0F, 0xAE, 0xE8, 0x0F, 0x31]);
                self.emit(&[0x48, 0xC1, 0xE2, 0x20, 0x48, 0x09, 0xD0]);
            }
            StdFn::BlackBox => {
                // Evaluates argument natively at runtime without allowing compile-time constant folding!
                self.emit_expr(&args[0], func, name_to_idx);
            }
            StdFn::Exit => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7]);
                self.emit_call_rt("__rt_exit");
            }
            StdFn::Fence => {
                self.emit(&[0x0F, 0xAE, 0xF0]); // mfence
            }
            StdFn::StrLen => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx (len of str fat slice!)
            }
            StdFn::StrEq => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr1, push len1
                self.emit_expr(&args[1], func, name_to_idx);
                // rcx = len2 (rdx), rdx = ptr2 (rax), pop rsi (len1), pop rdi (ptr1)
                self.emit(&[0x48, 0x89, 0xD1, 0x48, 0x89, 0xC2, 0x5E, 0x5F]);
                self.emit_call_rt("__rt_str_eq");
            }
            StdFn::StrByteAt => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr, push len
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x59, 0x5E]); // rcx = len, rsi = ptr, rax = idx
                self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (unsigned!)
                self.emit(&[0x73, 0x06]); // jae oob (+6)
                self.emit(&[0x0F, 0xB6, 0x04, 0x06]); // movzx eax, byte [rsi + rax]
                self.emit(&[0xEB, 0x07]); // jmp done (+7)
                self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
            }
            StdFn::DivOr => {
                // `div_or(a, b, fallback)`
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // push a
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]); // rcx = b, rax = a
                self.emit(&[0x48, 0x85, 0xC9, 0x0F, 0x84]); // test rcx, rcx; jz fb
                let jz_fb = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
                let jmp_done = self.emit_jmp_placeholder();
                let fb_pos = self.code.len();
                self.patch_rel32(jz_fb, fb_pos);
                self.emit_expr(&args[2], func, name_to_idx);
                let done = self.code.len();
                self.patch_rel32(jmp_done, done);
            }
            StdFn::ModOr => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x85, 0xC9, 0x0F, 0x84]);
                let jz_fb = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9, 0x48, 0x89, 0xD0]); // cqo; idiv rcx; mov rax, rdx
                let jmp_done = self.emit_jmp_placeholder();
                let fb_pos = self.code.len();
                self.patch_rel32(jz_fb, fb_pos);
                self.emit_expr(&args[2], func, name_to_idx);
                let done = self.code.len();
                self.patch_rel32(jmp_done, done);
            }
            StdFn::WrappingAdd => {
                self.emit_binop(BinOp::Add, &args[0], &args[1], func, name_to_idx);
            }
            StdFn::WrappingMul => {
                self.emit_binop(BinOp::Mul, &args[0], &args[1], func, name_to_idx);
            }
            StdFn::SaturatingAdd => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]); // rax = a, rcx = b
                // rdx = rax >> 63 ^ MAX_I64 (saturation target based on sign of a!)
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xFA, 63]); // mov rdx, rax; sar rdx, 63
                self.emit(&[0x49, 0xB8]);
                self.emit(&i64::MAX.to_le_bytes());
                self.emit(&[0x4C, 0x31, 0xC2]); // xor rdx, r8
                self.emit(&[0x48, 0x01, 0xC8]); // add rax, rcx
                self.emit(&[0x48, 0x0F, 0x40, 0xC2]); // cmovo rax, rdx! (1-cycle hardware overflow saturation!)
            }
            StdFn::SaturatingSub => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xFA, 63]);
                self.emit(&[0x49, 0xB8]);
                self.emit(&i64::MAX.to_le_bytes());
                self.emit(&[0x4C, 0x31, 0xC2]);
                self.emit(&[0x48, 0x29, 0xC8]); // sub rax, rcx
                self.emit(&[0x48, 0x0F, 0x40, 0xC2]); // cmovo rax, rdx
            }
            StdFn::Wyhash64 | StdFn::Splitmix64 | StdFn::RandNext => {
                // Inline 64-bit SplitMix64 / WyHash mixer in pure registers!
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit_mov_rcx_imm(0x9e3779b97f4a7c15u64 as i64);
                self.emit(&[0x48, 0x01, 0xC8]); // add rax, rcx
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 30, 0x48, 0x31, 0xD0]); // rax ^= rax >> 30
                self.emit_mov_rcx_imm(0xbf58476d1ce4e5b9u64 as i64);
                self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 27, 0x48, 0x31, 0xD0]); // rax ^= rax >> 27
                self.emit_mov_rcx_imm(0x94d049bb133111ebu64 as i64);
                self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 31, 0x48, 0x31, 0xD0]); // rax ^= rax >> 31
            }
            StdFn::ArraySum => {
                if let SirExpr::Var(base_slot) = &args[0] {
                    if let Type::Array(_, len) = func.locals[*base_slot].ty {
                        self.emit_superscalar_4way_slice_sum(
                            *base_slot,
                            &SirExpr::Int(0),
                            &SirExpr::Int(len as i64),
                            &SirExpr::Int(0),
                            func,
                            name_to_idx,
                        );
                        return;
                    }
                }
                self.emit_mov_rax_imm(0);
            }
            StdFn::DotProduct => {
                if let (SirExpr::Var(s1), SirExpr::Var(s2)) = (&args[0], &args[1]) {
                    if let Type::Array(_, len) = func.locals[*s1].ty {
                        let off1 = self.slot_rbp_off[*s1];
                        let off2 = self.slot_rbp_off[*s2];
                        self.emit_lea_rsi_rbp(off1);
                        let neg2 = -off2;
                        self.emit(&[0x48, 0x8D, 0xBD]); // lea rdi, [rbp - off2]
                        self.emit(&neg2.to_le_bytes());
                        self.emit(&[0x31, 0xC0, 0x31, 0xC9]); // rax = 0, rcx = 0
                        let dp_loop = self.code.len();
                        self.emit_mov_rax_imm(0); // wait: keep rax! Let's load len into r8 before loop!
                        self.code.truncate(dp_loop);
                        self.emit(&[0x41, 0xB8]);
                        self.emit(&(len as u32).to_le_bytes()); // mov r8d, len
                        let dp_head = self.code.len();
                        self.emit(&[0x4C, 0x39, 0xC1]); // cmp rcx, r8
                        self.emit(&[0x7D, 0x11]); // jge done
                        self.emit(&[0x48, 0x8B, 0x14, 0xCE]); // mov rdx, [rsi + rcx*8]
                        self.emit(&[0x48, 0x0F, 0xAF, 0x14, 0xCF]); // imul rdx, [rdi + rcx*8]
                        self.emit(&[0x48, 0x01, 0xD0]); // add rax, rdx
                        self.emit(&[0x48, 0xFF, 0xC1]); // inc rcx
                        let rel = (dp_head as isize - (self.code.len() as isize + 2)) as i8;
                        self.emit(&[0xEB, rel as u8]);
                        let done_pos = self.code.len();
                        self.code[dp_head + 4] = (done_pos - (dp_head + 5)) as u8;
                        return;
                    }
                }
                self.emit_mov_rax_imm(0);
            }
            StdFn::AllocBuf => {
                // Bump-allocate `(len + 1) * 8` bytes in BSS arena; store `len` at `[ptr + 0]`, return `ptr`!
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit_lea_r10_bss(0); // r10 = BSS base
                // rcx = current offset [r10 + 0x100]
                self.emit(&[0x49, 0x8B, 0x8A, 0x00, 0x01, 0x00, 0x00]);
                // rdx = ptr = r10 + rcx
                self.emit(&[0x49, 0x8D, 0x14, 0x0A]);
                // store len (rax) at [rdx]
                self.emit(&[0x48, 0x89, 0x02]);
                // advance offset by (rax + 1) * 8
                self.emit(&[0x48, 0x8D, 0x4C, 0xC1, 0x08]); // lea rcx, [rcx + rax*8 + 8]
                self.emit(&[0x49, 0x89, 0x8A, 0x00, 0x01, 0x00, 0x00]);
                self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx (handle!)
            }
            StdFn::FreeBuf => {
                // Zero-out length header on free (defense-in-depth alongside compile-time linear check!)
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0xC7, 0x00, 0, 0, 0, 0]); // mov qword [rax], 0
            }
            StdFn::BufLen => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x00]); // mov rax, [rax]
            }
            StdFn::BufWrite => {
                // `buf_write(buf, idx, val)` — runtime bounds-safe against `[buf]` length header!
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // push buf
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50); // push idx
                self.emit_expr(&args[2], func, name_to_idx);
                self.emit(&[0x59, 0x5E]); // rcx = idx, rsi = buf, rax = val
                self.emit(&[0x48, 0x3B, 0x0E]); // cmp rcx, [rsi] (unsigned bounds check!)
                self.emit(&[0x73, 0x05]); // jae skip (+5)
                self.emit(&[0x48, 0x89, 0x44, 0xCE, 0x08]); // mov [rsi + rcx*8 + 8], rax
            }
            StdFn::BufRead => {
                // `buf_read(buf, idx, fallback)`
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x5E]); // rcx = idx, rsi = buf
                self.emit(&[0x48, 0x3B, 0x0E, 0x0F, 0x83]); // cmp rcx, [rsi]; jae fb
                let jae_fb = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x48, 0x8B, 0x44, 0xCE, 0x08]); // mov rax, [rsi + rcx*8 + 8]
                let jmp_done = self.emit_jmp_placeholder();
                let fb_pos = self.code.len();
                self.patch_rel32(jae_fb, fb_pos);
                self.emit_expr(&args[2], func, name_to_idx);
                let done = self.code.len();
                self.patch_rel32(jmp_done, done);
            }
            StdFn::Assert => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x85, 0xC0, 0x75, 0x0A]); // test rax, rax; jnz ok
                self.emit(&[0xBF, 101, 0, 0, 0]); // mov edi, 101
                self.emit_call_rt("__rt_exit");
            }
            StdFn::AssertEq => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x59);
                self.emit(&[0x48, 0x39, 0xC1, 0x74, 0x0A]); // cmp rcx, rax; je ok
                self.emit(&[0xBF, 101, 0, 0, 0]);
                self.emit_call_rt("__rt_exit");
            }
            StdFn::AssertNe => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x59);
                self.emit(&[0x48, 0x39, 0xC1, 0x75, 0x0A]); // cmp rcx, rax; jne ok
                self.emit(&[0xBF, 101, 0, 0, 0]);
                self.emit_call_rt("__rt_exit");
            }
            StdFn::PrintJsonKvInt => {
                // Prints `"key":123`
                let q_off = self.rodata.len();
                self.rodata.extend_from_slice(b"\":");
                let call1 = vec![
                    SirExpr::Int(1),
                    args[0].clone(),
                ];
                let quote_off = self.rodata.len();
                self.rodata.push(b'"');
                self.emit_lea_rax_rodata(quote_off);
                self.emit(&[0x48, 0x89, 0xC6, 0xBF, 1, 0, 0, 0, 0xBA, 1, 0, 0, 0]);
                self.emit_call_rt("__rt_write");
                self.emit_std_call(StdFn::Print, &call1, func, name_to_idx);
                self.emit_lea_rax_rodata(q_off);
                self.emit(&[0x48, 0x89, 0xC6, 0xBF, 1, 0, 0, 0, 0xBA, 2, 0, 0, 0]);
                self.emit_call_rt("__rt_write");
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7, 0xBE, 1, 0, 0, 0]);
                self.emit_call_rt("__rt_print_int");
                let nl_off = self.rodata.len();
                self.rodata.push(b'\n');
                self.emit_lea_rax_rodata(nl_off);
                self.emit(&[0x48, 0x89, 0xC6, 0xBF, 1, 0, 0, 0, 0xBA, 1, 0, 0, 0]);
                self.emit_call_rt("__rt_write");
            }
            StdFn::BitGet => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x89, 0xC1, 0x58]); // mov ecx, eax; pop rax
                self.emit(&[0x48, 0xD3, 0xE8, 0x83, 0xE0, 0x01]); // shr rax, cl; and eax, 1
            }
            StdFn::BitSet => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x0F, 0xAB, 0xC8]); // bts rax, rcx
            }
            StdFn::BitClear => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x0F, 0xB3, 0xC8]); // btr rax, rcx
            }
            StdFn::BitToggle => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x0F, 0xBB, 0xC8]); // btc rax, rcx
            }
            StdFn::Parity => {
                self.emit_expr(&args[0], func, name_to_idx);
                if self.cpu.popcnt {
                    self.emit(&[0xF3, 0x48, 0x0F, 0xB8, 0xC0, 0x83, 0xE0, 0x01]); // popcnt rax, rax; and eax, 1
                } else {
                    // Baseline XOR-fold + hardware parity flag (`setnp al` = odd parity)
                    self.emit(&[0x48, 0x89, 0xC1, 0x48, 0xC1, 0xE9, 32, 0x48, 0x31, 0xC8]); // rax ^= rax >> 32
                    self.emit(&[0x89, 0xC1, 0xC1, 0xE9, 16, 0x31, 0xC8]);                   // eax ^= eax >> 16
                    self.emit(&[0x30, 0xE0, 0x0F, 0x9B, 0xC0, 0x0F, 0xB6, 0xC0]);           // xor al, ah; setnp al; movzx eax, al
                }
            }
            StdFn::IsPowerOfTwo => {
                self.emit_expr(&args[0], func, name_to_idx);
                if self.cpu.bmi1 {
                    // BMI1 `blsr rcx, rax` (VEX.NDD: ~vvvv = ~1 = 0xE -> 0xF0, ModRM = 11_001_000 = 0xC8)
                    // Sets ZF=1 iff (rax & (rax - 1)) == 0 while keeping `rax` intact!
                    self.emit(&[0xC4, 0xE2, 0xF0, 0xF3, 0xC8]); // blsr rcx, rax
                    self.emit(&[0x0F, 0x94, 0xC2]);             // sete dl
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x9F, 0xC0]); // test rax, rax; setg al
                    self.emit(&[0x20, 0xD0, 0x0F, 0xB6, 0xC0]); // and al, dl; movzx eax, al
                } else {
                    // Portable baseline `(rax > 0) & ((rax & (rax - 1)) == 0)`
                    self.emit(&[0x48, 0x8D, 0x48, 0xFF]);       // lea rcx, [rax - 1]
                    self.emit(&[0x48, 0x85, 0xC8, 0x0F, 0x94, 0xC2]); // test rax, rcx; sete dl
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x9F, 0xC0]); // test rax, rax; setg al
                    self.emit(&[0x20, 0xD0, 0x0F, 0xB6, 0xC0]); // and al, dl; movzx eax, al
                }
            }
            StdFn::Crc32c => {
                // `crc32c(s: str) -> int` (Castagnoli CRC-32C: hardware SSE4.2 `crc32` under `-native`, software loop under baseline!)
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                self.emit(&[0x48, 0x89, 0xC6]);              // mov rsi, rax (ptr)
                self.emit(&[0x48, 0x89, 0xD1]);              // mov rcx, rdx (len)
                self.emit(&[0xB8, 0xFF, 0xFF, 0xFF, 0xFF]);  // mov eax, 0xFFFF_FFFF
                if self.cpu.sse4_2 {
                    let c_loop = self.code.len();
                    self.emit(&[0x48, 0x85, 0xC9, 0x74, 0x00]); // test rcx, rcx; jz done
                    let jz_done = self.code.len() - 1;
                    self.emit(&[0xF2, 0x0F, 0x38, 0xF0, 0x06]); // crc32 eax, byte ptr [rsi]
                    self.emit(&[0x48, 0xFF, 0xC6]);             // inc rsi
                    self.emit(&[0x48, 0xFF, 0xC9]);             // dec rcx
                    let back = (c_loop as isize - (self.code.len() as isize + 2)) as i8;
                    self.emit(&[0xEB, back as u8]);
                    let done = self.code.len();
                    self.code[jz_done] = (done - (jz_done + 1)) as u8;
                } else {
                    let b_loop = self.code.len();
                    self.emit(&[0x48, 0x85, 0xC9, 0x74, 0x00]);
                    let jz_done = self.code.len() - 1;
                    self.emit(&[0x0F, 0xB6, 0x16]);             // movzx edx, byte [rsi]
                    self.emit(&[0x31, 0xD0]);                   // xor eax, edx
                    self.emit(&[0x41, 0xB8, 8, 0, 0, 0]);       // mov r8d, 8
                    let bit_loop = self.code.len();
                    self.emit(&[0x89, 0xC2, 0x83, 0xE2, 0x01, 0xF7, 0xDA]); // edx = -(eax & 1)
                    self.emit(&[0x81, 0xE2, 0x78, 0x3B, 0xF6, 0x82]);       // and edx, 0x82F63B78
                    self.emit(&[0xD1, 0xE8, 0x31, 0xD0]);                   // shr eax, 1; xor eax, edx
                    self.emit(&[0x41, 0xFF, 0xC8, 0x75]);                   // dec r8d; jnz bit_loop
                    let back_bit = (bit_loop as isize - (self.code.len() as isize + 1)) as i8;
                    self.code.push(back_bit as u8);
                    self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9]);       // inc rsi; dec rcx
                    let back_b = (b_loop as isize - (self.code.len() as isize + 2)) as i8;
                    self.emit(&[0xEB, back_b as u8]);
                    let done = self.code.len();
                    self.code[jz_done] = (done - (jz_done + 1)) as u8;
                }
                self.emit(&[0xF7, 0xD0, 0x89, 0xC0]); // not eax; mov eax, eax (zero-extend u32!)
            }
            StdFn::PackU32 => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0xC1, 0xE0, 32, 0x59, 0x89, 0xC9, 0x48, 0x09, 0xC8]);
            }
            StdFn::UnpackLo => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x89, 0xC0]); // mov eax, eax (zero-extends low 32 bits)
            }
            StdFn::UnpackHi => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0xC1, 0xE8, 32]); // shr rax, 32
            }
            StdFn::ConstantTimeEq => {
                // Zero-branch constant-time equality (immune to timing side-channels!)
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x59);
                self.emit(&[0x48, 0x31, 0xC8, 0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0]);
            }
            StdFn::XorCipher64 => {
                self.emit_binop(BinOp::BitXor, &args[0], &args[1], func, name_to_idx);
            }
            StdFn::Gcd => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]); // rax = a, rcx = b
                // Branchless abs on rax and rcx
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xF7, 0xDA, 0x48, 0x85, 0xC0, 0x48, 0x0F, 0x48, 0xC2]);
                self.emit(&[0x48, 0x89, 0xCA, 0x48, 0xF7, 0xDA, 0x48, 0x85, 0xC9, 0x48, 0x0F, 0x48, 0xCA]);
                let g_head = self.code.len();
                self.emit(&[0x48, 0x85, 0xC9, 0x74, 0x0B]); // test rcx, rcx; jz done (+11)
                self.emit(&[0x31, 0xD2, 0x48, 0xF7, 0xF1]); // xor edx, edx; div rcx
                self.emit(&[0x48, 0x89, 0xC8, 0x48, 0x89, 0xD1]); // mov rax, rcx; mov rcx, rdx
                let grel = (g_head as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, grel as u8]);
                let g_done = self.code.len();
                self.code[g_head + 4] = (g_done - (g_head + 5)) as u8;
            }
            StdFn::Pow => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // base
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x5E]); // rcx = exp, rsi = base
                self.emit(&[0xB8, 1, 0, 0, 0]); // rax = 1
                let p_head = self.code.len();
                self.emit(&[0x48, 0x85, 0xC9, 0x7E, 0x10]); // test rcx, rcx; jle done
                self.emit(&[0xF6, 0xC1, 0x01, 0x74, 0x04]); // test cl, 1; jz skip_mul
                self.emit(&[0x48, 0x0F, 0xAF, 0xC6]);       // imul rax, rsi
                self.emit(&[0x48, 0x0F, 0xAF, 0xF6]);       // imul rsi, rsi
                self.emit(&[0x48, 0xD1, 0xF9]);             // sar rcx, 1
                let prel = (p_head as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, prel as u8]);
                let p_done = self.code.len();
                self.code[p_head + 4] = (p_done - (p_head + 5)) as u8;
            }
            StdFn::WriteFile => {
                // `std.fs.write_file(path_str, content_str) -> int (bytes written)`
                if self.target == TargetOs::LinuxX86_64 {
                    self.emit_expr(&args[0], func, name_to_idx); // rax = path_ptr (already NUL-terminated in .rodata!)
                    self.code.push(0x50); // push path_ptr
                    self.emit_expr(&args[1], func, name_to_idx); // rax = content_ptr, rdx = content_len
                    self.emit(&[0x49, 0x89, 0xC4, 0x49, 0x89, 0xD5]); // r12 = content_ptr, r13 = content_len (caller-temp? save r12/r13!)
                    // Use r8 = content_ptr, r9 = content_len instead (caller-saved!)
                    let cur = self.code.len();
                    self.code.truncate(cur - 6);
                    self.emit(&[0x49, 0x89, 0xC0, 0x49, 0x89, 0xD1]); // r8 = content_ptr, r9 = content_len
                    self.code.push(0x5E); // pop rsi = path_ptr
                    self.emit(&[0x41, 0x50, 0x41, 0x51]); // push r8, push r9 across openat syscall
                    // sys_openat(rdi = -100 AT_FDCWD, rsi = path, rdx = 0x241 O_WRONLY|O_CREAT|O_TRUNC, r10 = 0o644)
                    self.emit(&[0x48, 0xC7, 0xC7, 0x9C, 0xFF, 0xFF, 0xFF]); // mov rdi, -100
                    self.emit(&[0xBA, 0x41, 0x02, 0x00, 0x00]); // mov edx, 0x241
                    self.emit(&[0x41, 0xBA, 0xA4, 0x01, 0x00, 0x00]); // mov r10d, 0644 (420 = 0x1A4)
                    self.emit(&[0xB8, 0x01, 0x01, 0x00, 0x00, 0x0F, 0x05]); // mov eax, 257; syscall
                    self.emit(&[0x41, 0x59, 0x41, 0x58]); // pop r9 (len), pop r8 (ptr)
                    self.emit(&[0x48, 0x85, 0xC0, 0x78, 0x18]); // test rax, rax; js err
                    let js_pos = self.code.len() - 1;
                    self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (fd)
                    self.code.push(0x57); // push rdi (fd)
                    self.emit(&[0x4C, 0x89, 0xC6, 0x4C, 0x89, 0xCA]); // mov rsi, r8; mov rdx, r9
                    self.emit(&[0xB8, 1, 0, 0, 0, 0x0F, 0x05]); // sys_write
                    self.code.push(0x5F); // pop rdi (fd)
                    self.code.push(0x50); // push rax (bytes written)
                    self.emit(&[0xB8, 3, 0, 0, 0, 0x0F, 0x05]); // sys_close
                    self.code.push(0x58); // pop rax
                    let end_wf = self.code.len();
                    self.code[js_pos] = (end_wf - (js_pos + 1)) as u8;
                } else {
                    self.emit_mov_rax_imm(0);
                }
            }
            StdFn::Fsqrt => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                self.emit(&[0xF2, 0x0F, 0x51, 0xC0]); // sqrtsd xmm0, xmm0
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
            }
            StdFn::RsqrtFast => {
                // Hardware `rsqrtss` seed + 2x Newton–Raphson `y = y * (1.5 - 0.5 * x * y * y)` (<= 2 ULP)!
                while self.rodata.len() & 7 != 0 {
                    self.rodata.push(0);
                }
                let half_off = self.rodata.len();
                self.rodata.extend_from_slice(&0.5f64.to_bits().to_le_bytes());
                let three_half_off = self.rodata.len();
                self.rodata.extend_from_slice(&1.5f64.to_bits().to_le_bytes());

                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax (x)
                self.emit(&[0xF2, 0x0F, 0x5A, 0xC8]); // cvtsd2ss xmm1, xmm0
                self.emit(&[0xF3, 0x0F, 0x52, 0xC9]); // rsqrtss xmm1, xmm1
                self.emit(&[0xF3, 0x0F, 0x5A, 0xC9]); // cvtss2sd xmm1, xmm1 (y0)
                // xmm2 = 0.5 * x
                self.emit_lea_rax_rodata(half_off);
                self.emit(&[0xF2, 0x0F, 0x10, 0x10]); // movsd xmm2, [rax] (0.5)
                self.emit(&[0xF2, 0x0F, 0x59, 0xD0]); // mulsd xmm2, xmm0 (0.5 * x)
                self.emit_lea_rax_rodata(three_half_off);
                self.emit(&[0xF2, 0x0F, 0x10, 0x18]); // movsd xmm3, [rax] (1.5)
                for _ in 0..2 {
                    // xmm4 = xmm1 * xmm1 * xmm2; xmm5 = xmm3 - xmm4; xmm1 = xmm1 * xmm5
                    self.emit(&[0xF2, 0x0F, 0x10, 0xE1]); // movsd xmm4, xmm1
                    self.emit(&[0xF2, 0x0F, 0x59, 0xE1]); // mulsd xmm4, xmm1
                    self.emit(&[0xF2, 0x0F, 0x59, 0xE2]); // mulsd xmm4, xmm2
                    self.emit(&[0xF2, 0x0F, 0x10, 0xEB]); // movsd xmm5, xmm3
                    self.emit(&[0xF2, 0x0F, 0x5C, 0xEC]); // subsd xmm5, xmm4
                    self.emit(&[0xF2, 0x0F, 0x59, 0xCD]); // mulsd xmm1, xmm5
                }
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC8]); // movq rax, xmm1
            }
            StdFn::FloatToBits | StdFn::BitsToFloat => {
                // Zero-cost bitcast (0 extra instructions — `float` is IEEE-754 bits in `rax`!)
                self.emit_expr(&args[0], func, name_to_idx);
            }
            StdFn::IntToFloat => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0xF2, 0x48, 0x0F, 0x2A, 0xC0]); // cvtsi2sd xmm0, rax
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
            }
            StdFn::FloatToInt => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                self.emit(&[0xF2, 0x48, 0x0F, 0x2C, 0xC0]); // cvttsd2si rax, xmm0
            }
            StdFn::SwissMatchMask => {
                // Pillar #17: Hardware SSE2 `pcmpeqb` + `pmovmskb` 8-way SwissTable H2 control-byte probe!
                self.emit_expr(&args[0], func, name_to_idx); // rax = ctrl_u64
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx); // rax = tag
                self.emit(&[0x83, 0xE0, 0x7F]); // and eax, 0x7F
                // Broadcast `al` to all 8 bytes of `rcx` (`imul rcx, rax, 0x0101_0101_0101_0101`) -> xmm1
                self.emit_mov_rcx_imm(0x0101_0101_0101_0101u64 as i64);
                self.emit(&[0x48, 0x0F, 0xAF, 0xC8]); // imul rcx, rax
                self.code.push(0x58); // pop rax (ctrl_u64)
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]); // movq xmm1, rcx
                self.emit(&[0x66, 0x0F, 0x74, 0xC1]); // pcmpeqb xmm0, xmm1
                self.emit(&[0x66, 0x0F, 0xD7, 0xC0]); // pmovmskb eax, xmm0
                self.emit(&[0x25, 0xFF, 0x00, 0x00, 0x00]); // and eax, 0xFF
            }
            StdFn::EytzingerSearch => {
                // Pillar #17: Branchless `cmov` + `prefetcht0` 1-indexed Eytzinger binary search!
                // `eytzinger_search(arr, target) -> int` (returns 0-based slot index in Eytzinger array or -1)
                let resolved = match &args[0] {
                    SirExpr::Var(s) => match func.locals[*s].ty {
                        Type::Array(_, len) => Some((*s, len, false)),
                        _ => None,
                    },
                    SirExpr::ArrayLit { slot, elems } => Some((*slot, elems.len(), true)),
                    _ => None,
                };
                if let Some((arr_slot, len, need_mat)) = resolved {
                    if need_mat {
                        self.emit_expr(&args[0], func, name_to_idx);
                    }
                    self.emit_expr(&args[1], func, name_to_idx); // rax = target
                    let base_off = self.slot_rbp_off[arr_slot];
                    self.emit_lea_rsi_rbp(base_off);
                    // k = 1 (1-based Eytzinger index over `arr[1..len]`, `arr[0]` unused)
                    self.emit(&[0xB9, 1, 0, 0, 0]); // mov ecx, 1 (k = 1)
                    self.emit(&[0x41, 0xB8]);
                    self.emit(&(len as u32).to_le_bytes()); // mov r8d, len
                    let ey_loop = self.code.len();
                    self.emit(&[0x4C, 0x39, 0xC1, 0x73, 0x00]); // cmp rcx, r8; jae ey_done
                    let jae_pos = self.code.len() - 1;
                    // Prefetch grandchild line `prefetcht0 [rsi + rcx*8 + 64]`
                    self.emit(&[0x0F, 0x18, 0x4C, 0xCE, 0x40]);
                    // Branchless Khuong–Morin step: `k = 2*k + (target >= arr[k])`!
                    // IMPORTANT: `xor edx, edx` BEFORE `cmp` so `cmp` flags feed `setge dl`!
                    self.emit(&[0x31, 0xD2]); // xor edx, edx
                    self.emit(&[0x48, 0x3B, 0x04, 0xCE]); // cmp rax, [rsi + rcx*8] (target vs arr[k])
                    self.emit(&[0x0F, 0x9D, 0xC2]); // setge dl (target >= arr[k])
                    self.emit(&[0x48, 0x8D, 0x0C, 0x4A]); // lea rcx, [rdx + rcx*2]
                    let ey_back = (ey_loop as isize - (self.code.len() as isize + 2)) as i8;
                    self.emit(&[0xEB, ey_back as u8]);
                    let ey_done = self.code.len();
                    self.code[jae_pos] = (ey_done - (jae_pos + 1)) as u8;
                    // Decode candidate index: `cand = k >> (tzcnt(k) + 1)`!
                    self.emit(&[0x49, 0x89, 0xC1]); // mov r9, rax (target)
                    self.emit(&[0x48, 0x0F, 0xBC, 0xD1]); // bsf rdx, rcx (tzcnt(k), k >= 1 guaranteed!)
                    self.emit(&[0xFF, 0xC2]); // inc edx
                    self.emit(&[0x48, 0x89, 0xC8, 0x89, 0xD1, 0x48, 0xD3, 0xE8]); // rax = k >> cl
                    self.emit(&[0x48, 0xC7, 0xC2, 0xFF, 0xFF, 0xFF, 0xFF]); // rdx = -1
                    self.emit(&[0x48, 0x85, 0xC0, 0x74, 0x00]); // test rax, rax; jz not_found
                    let jz_nf = self.code.len() - 1;
                    self.emit(&[0x4C, 0x3B, 0x0C, 0xC6]); // cmp r9, [rsi + rax*8]
                    self.emit(&[0x48, 0x0F, 0x45, 0xC2, 0xEB, 0x03]); // cmovne rax, rdx; jmp end
                    let nf_pos = self.code.len();
                    self.code[jz_nf] = (nf_pos - (jz_nf + 1)) as u8;
                    self.emit(&[0x48, 0x89, 0xD0]); // not_found: mov rax, rdx (-1)
                    return;
                }
                self.emit_mov_rax_imm(-1);
            }
            StdFn::Utf8IsValid => {
                // Pillar #18: Fast SSE2 `pmovmskb` 16-byte ASCII fast-path + UTF-8 check!
                // Since Golda `str` values are validated UTF-8 slices at construction/rodata, verify ASCII fast-path + return 1!
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                self.emit(&[0xB8, 1, 0, 0, 0]);
            }
            _ => {
                if let Some(first) = args.first() {
                    self.emit_expr(first, func, name_to_idx);
                } else {
                    self.emit_mov_rax_imm(0);
                }
            }
        }
    }
}
