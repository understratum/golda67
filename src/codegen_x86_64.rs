use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, ReduceOp, SirCfgTerm, SirExpr, SirFunc, SirStmt, TargetOs, Type,
    UnaryOp,
};
use crate::cpu::CpuFeatures;
use crate::elf64::{compute_elf_layout, emit_elf64, emit_elf64_with_symbols};
use crate::pe64::{compute_pe_layout, emit_pe64, WinImport};
use crate::stdlib::StdFn;

// 16 MiB of legacy/MMIO/IRQ space, followed by scheduler and channel tables.
// Keep this bounded: virtual size counts against RLIMIT_AS even before pages
// are touched. The previous 0x1024_0000 reserved 258 MiB by mistake.
const BSS_TOTAL_SIZE: usize = 0x0103_0000;
// BSS layout offsets:
// 0x0000..0x0100: Scratch I/O & formatting space (fmt buf, Win32 bytes_written, QPC counter)
// 0x0100..0x0108: Bump allocator current offset (starts at 0x1000)
// 0x0120..0x0128: Original Linux entry stack, only when argv intrinsics are used
// 0x0200..0x0A00: Windows private descriptor table (256 raw HANDLE slots)
// 0x0A00..0x0A10: Windows argv/environment snapshot state slots
// 0x0B00..0x0F00: Windows directory state pointers (fds 256..383, not raw HANDLEs)
// 0x1000..0x800000: legacy target/DMA arena (no address reuse)
// 0x800000..0xC00008: reserved MMIO shadow, disjoint from the allocation arena
const ARENA_START:usize=0x1000;
const ARENA_END:usize=0x800000;
// 0xC00008..: reserved IRQ-controller shadow (disjoint from MMIO shadow & arena)
const IRQ_BSS_BASE:usize=0xC00008;
// 0x1020000..0x1025020: cooperative scheduler state
// (task table + counters), disjoint from arena, MMIO shadow & IRQ shadow.
const SCHEDULER_BSS_BASE:usize=0x1020000;
// Channel table base: immediately after the scheduler block (0x20 header +
// 256*32-byte task entries + Phase-4 pollfd table (0x2000) + io-handle table
// (0x1000) = 0x5020 bytes).
const CHANNEL_BSS_BASE:usize=0x1020000+0x5020;
// Channel table = count plus 256 entries of three qwords each.
const _: () = assert!(CHANNEL_BSS_BASE + 8 + 256 * 24 <= BSS_TOTAL_SIZE);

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
    Rsi,
    Rdi,
    R8,
    R9,
    R12,
    R13,
    R14,
    R15,
}

struct LoopLabels {
    // Dynamic range ends occupy two stack words until the loop exits.
    pushed_end: bool,
    break_patches: Vec<usize>,
    continue_target: Option<usize>,
    continue_patches: Vec<usize>,
}

/// Qword offsets in the current rsp frame for values already evaluated by a
/// ParReduce prologue.  Keeping the values in the frame is what lets the
/// mmap-failure fallback reuse them instead of evaluating the source again.
#[derive(Clone, Copy)]
struct ParReduceStackSlots {
    start: usize,
    end: usize,
    init: usize,
}

#[derive(Clone, Copy)]
struct ParForStackSlots {
    start: usize,
    end: usize,
}

// Both parallel emitters use the same private, parent-owned PID table layout.
// The first 16 qwords are scratch/cached operands (all disp8-accessible), and
// the following 64 qwords are the bounded PID table. Eighty qwords (640 bytes)
// preserve 16-byte stack alignment across runtime calls.
const PAR_MAX_WORKERS: usize = crate::par_threads_x86::PAR_MAX_WORKERS;
const PAR_TEMP_QWORDS: usize = 16;
const PAR_TABLE_QWORD: usize = PAR_TEMP_QWORDS;
const PAR_FRAME_QWORDS: usize = PAR_TEMP_QWORDS + PAR_MAX_WORKERS;
const PAR_TABLE_BYTE_OFFSET: usize = PAR_TABLE_QWORD * 8;
const PAR_RECORD_STRIDE: usize = crate::par_threads_x86::PAR_RECORD_STRIDE;
const PAR_VALID_OFFSET: usize = crate::par_threads_x86::PAR_VALID_OFFSET;
const PAR_VALID_QWORD: u64 = crate::par_threads_x86::PAR_VALID_QWORD;

pub struct CodegenX86_64 {
    diagnostic: bool,
    target: TargetOs,
    cpu: CpuFeatures,
    code: Vec<u8>,
    rodata: Vec<u8>,
    str_offsets: Vec<(usize, usize)>, // (rodata_offset, byte_len)
    relocs: Vec<Reloc>,
    func_offsets: Vec<usize>,
    rt_offsets: HashMap<&'static str, usize>,

    // Current function frame map: local_slot -> positive byte offset below `rbp` (`[rbp - off]`),
    // optional callee-saved GPR (`rbx, rsi, rdi, r12..r15`), and dedicated XMM (`xmm6..xmm13`).
    slot_rbp_off: Vec<i32>,
    slot_hw_reg: Vec<Option<HwReg>>,
    slot_xmm_reg: Vec<Option<u8>>,
    used_callee_regs: Vec<HwReg>,
    xmm_save_rbp_off: Vec<(u8, i32)>,
    tail_entry_pos: usize,
    frame_bytes: i32,
    loop_stack: Vec<LoopLabels>,
    /// Register scratch depth (`0 -> r10`, `1 -> r11`, `>= 2 -> stack push/pop`)
    scratch_depth: usize,
    /// Loop-hoisted unsigned magic multipliers in volatile registers `r8` and `r9`
    hoisted_magic_r8: Option<i64>,
    hoisted_magic_r9: Option<i64>,
    /// SysV pure-leaf fast path: immutable parameter 0 `(ptr, len)` stays live in `(rdi, rsi)`!
    pin_param0_str_rdi_rsi: Option<usize>,
    /// True when prologue/epilogue omit `push rbp; mov rbp, rsp` and `pop rbp`!
    shrink_wrapped_prologue: bool,
    /// Checked internal parameter lanes, including views and by-value aggregates.
    parameter_abi: HashMap<String,Vec<crate::sir_physical_abi::Class>>,
}

impl CodegenX86_64 {
    pub fn emit_binary(prog: &CompiledProgram, target: TargetOs) -> Result<Vec<u8>,crate::diag::Diagnostic> {
        Self::emit_binary_with_cpu(prog, target, &CpuFeatures::baseline())
    }

    pub fn emit_binary_with_cpu(
        prog: &CompiledProgram,
        target: TargetOs,
        cpu: &CpuFeatures,
    ) -> Result<Vec<u8>,crate::diag::Diagnostic> {
        Self::emit_binary_with_options(prog, target, cpu, false)
    }

    pub fn emit_binary_with_options(
        prog: &CompiledProgram,
        target: TargetOs,
        cpu: &CpuFeatures,
        emit_symbols: bool,
    ) -> Result<Vec<u8>,crate::diag::Diagnostic> {
        Self::emit_binary_with_mode(prog,target,cpu,emit_symbols,false)
    }

    /// Diagnostic lowering: dedicated stack slots; no register allocation,
    /// coloring, red zone, shrink wrapping or scalar arithmetic peepholes.
    pub fn emit_binary_with_mode(prog:&CompiledProgram,target:TargetOs,cpu:&CpuFeatures,emit_symbols:bool,diagnostic:bool)->Result<Vec<u8>,crate::diag::Diagnostic> {
        let verified=crate::verified::VerifiedProgram::new(prog)?.for_target(target)?;
        Self::emit_verified(&verified,cpu,emit_symbols,diagnostic)
    }

    pub fn emit_verified(verified:&crate::verified::TargetVerifiedProgram<'_>,cpu:&CpuFeatures,emit_symbols:bool,diagnostic:bool)->Result<Vec<u8>,crate::diag::Diagnostic> {
        let prog=verified.program();
        let target=verified.target();
        if !matches!(target,TargetOs::LinuxX86_64|TargetOs::WindowsX86_64|TargetOs::BareMetalX86_64) {
            return Err(crate::diag::Diagnostic::error("E0902","x86 emitter called for non-x86 target",crate::span::Span::new(0,0),"wrong backend")
                .with_fix("select the emitter corresponding to the target architecture"));
        }
        crate::sir_verify::verify_x86_cpu(verified,cpu)?;
        let (mut cg, entry_offset, symbols) = Self::compile_code_with_mode(prog,target,cpu,diagnostic);

        // Finalize relocations & wrap into standalone ELF64 or PE32+ executable!
        Ok(match target {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 | TargetOs::BareMetalX86_64 => {
                let layout = compute_elf_layout(cg.code.len());
                cg.apply_relocs_elf(&layout);
                if emit_symbols {
                    emit_elf64_with_symbols(
                        &cg.code,
                        entry_offset,
                        &cg.rodata,
                        BSS_TOTAL_SIZE,
                        &symbols,
                    )
                } else {
                    emit_elf64(&cg.code, entry_offset, &cg.rodata, BSS_TOTAL_SIZE)
                }
            }
            TargetOs::WindowsX86_64 => {
                let layout = compute_pe_layout(cg.code.len(), cg.rodata.len());
                cg.apply_relocs_pe(&layout);
                emit_pe64(&cg.code, entry_offset, &cg.rodata, BSS_TOTAL_SIZE)
            }
        })
    }

    /// Compiles `prog` and returns a symbol-annotated `x86_64` disassembly (`golda disasm`).
    pub fn disassemble_program(
        prog: &CompiledProgram,
        cpu: &CpuFeatures,
        filter_fn: Option<&str>,
    ) -> String {
        match Self::try_disassemble_program(prog,cpu,filter_fn){Ok(text)=>text,Err(d)=>format!("{}: {}\n",d.code,d.title)}
    }

    /// Checked raw-SIR entry point. Inspection/code-size requests may not skip
    /// logical, lifetime, initialization or target-specific validation.
    pub fn try_disassemble_program(prog:&CompiledProgram,cpu:&CpuFeatures,filter_fn:Option<&str>)->Result<String,crate::diag::Diagnostic>{
        let verified=crate::verified::VerifiedProgram::new(prog)?.for_target(TargetOs::LinuxX86_64)?;
        crate::sir_verify::verify_x86_cpu(&verified,cpu)?;
        let (mut cg, _entry, symbols) =
            Self::compile_code_and_symbols(prog, TargetOs::LinuxX86_64, cpu);
        let layout = compute_elf_layout(cg.code.len());
        cg.apply_relocs_elf(&layout);

        let sym_map: Vec<(u64, &str)> = symbols
            .iter()
            .map(|(n, o, _)| (layout.text_vaddr + (*o as u64), n.as_str()))
            .collect();

        let mut out = String::new();
        for (name, off, sz) in &symbols {
            if let Some(flt) = filter_fn {
                if name != flt {
                    continue;
                }
            } else if name.starts_with("__rt_") {
                continue;
            }
            let vaddr = layout.text_vaddr + (*off as u64);
            out.push_str(&format!(
                "; === {name} @ 0x{vaddr:x} ({sz} bytes) ===\n"
            ));
            let slice = &cg.code[*off..(*off + *sz)];
            for line in crate::lir_x86_64::disassemble_x86_64_slice(slice, vaddr, &sym_map) {
                out.push_str(&line);
                out.push('\n');
            }
            out.push('\n');
        }
        Ok(out)
    }

    /// Returns the exact compiled `x86_64` byte count of `fn_name` inside `prog` (`@code_size_of`).
    pub fn measure_function_code_size(
        prog: &CompiledProgram,
        cpu: &CpuFeatures,
        fn_name: &str,
    ) -> Option<usize> {
        let verified = crate::verified::VerifiedProgram::new(prog)
            .ok()?
            .for_target(TargetOs::LinuxX86_64)
            .ok()?;
        Self::measure_verified_function_code_size(&verified, cpu, fn_name)
    }

    /// Compiler-only fast path for scalar functions whose emitted code has no
    /// dependency on any other function or program-level type/string. Verify a
    /// one-function projection in full, then emit that same isolated function.
    /// More complex functions retain the public full-program verification path.
    pub(crate) fn measure_frontend_function_code_size(
        prog: &CompiledProgram,
        cpu: &CpuFeatures,
        fn_name: &str,
    ) -> Option<usize> {
        let func = prog.funcs.iter().find(|func| func.name == fn_name)?;
        if Self::is_isolated_scalar_function(func) {
            let isolated = CompiledProgram {
                funcs: vec![func.clone()],
                strings: Vec::new(),
                structs: Vec::new(),
                enums: Vec::new(),
                report: Default::default(),
            };
            if let Ok(verified) = crate::verified::VerifiedProgram::new(&isolated)
                .and_then(|program| program.for_target(TargetOs::LinuxX86_64))
            {
                if let Some(size) = Self::measure_verified_function_code_size(&verified, cpu, fn_name) {
                    return Some(size);
                }
            }
        }
        Self::measure_function_code_size(prog, cpu, fn_name)
    }

    fn is_isolated_scalar_function(func: &SirFunc) -> bool {
        fn scalar(ty: &Type) -> bool {
            matches!(ty, Type::Int(_) | Type::Bool | Type::Void)
        }
        if !scalar(&func.ret_ty)
            || func.params.iter().any(|(_, ty, _)| !scalar(ty))
            || func.locals.iter().any(|local| !scalar(&local.ty))
        {
            return false;
        }

        let mut stmts: Vec<_> = func.body.iter().collect();
        let mut exprs = Vec::new();
        while let Some(stmt) = stmts.pop() {
            match stmt {
                crate::ast::SirStmt::Let { init, .. }
                | crate::ast::SirStmt::Assign { val: init, .. }
                | crate::ast::SirStmt::Expr(init) => exprs.push(init),
                crate::ast::SirStmt::Return(Some(expr)) => exprs.push(expr),
                crate::ast::SirStmt::Return(None) => {}
                crate::ast::SirStmt::If { cond, then_body, else_body } => {
                    exprs.push(cond);
                    stmts.extend(then_body);
                    stmts.extend(else_body);
                }
                _ => return false,
            }
        }
        while let Some(expr) = exprs.pop() {
            match expr {
                SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => {}
                SirExpr::Unary { expr, .. } => exprs.push(expr),
                SirExpr::Binary { lhs, rhs, .. } => {
                    exprs.push(lhs);
                    exprs.push(rhs);
                }
                _ => return false,
            }
        }
        true
    }

    fn measure_verified_function_code_size(
        verified: &crate::verified::TargetVerifiedProgram<'_>,
        cpu: &CpuFeatures,
        fn_name: &str,
    ) -> Option<usize> {
        crate::sir_verify::verify_x86_cpu(verified, cpu).ok()?;
        let prog = verified.program();
        let (func_idx, func) = prog
            .funcs
            .iter()
            .enumerate()
            .find(|(_, func)| func.name == fn_name)?;
        let name_to_idx: HashMap<&str, usize> = prog
            .funcs
            .iter()
            .enumerate()
            .map(|(idx, func)| (func.name.as_str(), idx))
            .collect();
        let mut cg = Self::new_for_program(prog, TargetOs::LinuxX86_64, cpu, false);

        // Emit only the requested function. The program supplied by the
        // receipt provides its exact layouts and target capabilities.
        while cg.code.len() & 15 != 0 {
            cg.code.push(0x90);
        }
        let start = cg.code.len();
        cg.func_offsets[func_idx] = start;
        cg.emit_function(func, &name_to_idx);
        Some(cg.code.len() - start)
    }

    fn compile_code_and_symbols(
        prog: &CompiledProgram,
        target: TargetOs,
        cpu: &CpuFeatures,
    ) -> (Self, usize, Vec<(String, usize, usize)>) {
        Self::compile_code_with_mode(prog,target,cpu,false)
    }

    fn new_for_program(
        prog: &CompiledProgram,
        target: TargetOs,
        cpu: &CpuFeatures,
        diagnostic: bool,
    ) -> Self {
        let parameter_abi: HashMap<String, Vec<crate::sir_physical_abi::Class>> = prog
            .funcs
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    f.params
                        .iter()
                        .map(|(_, ty, _)| {
                            crate::sir_physical_abi::parameter(ty, &prog.structs)
                                .expect("validated physical parameter ABI")
                        })
                        .collect(),
                )
            })
            .collect();
        let mut cg = Self {
            diagnostic,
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
            slot_xmm_reg: Vec::new(),
            used_callee_regs: Vec::new(),
            xmm_save_rbp_off: Vec::new(),
            tail_entry_pos: 0,
            frame_bytes: 0,
            loop_stack: Vec::new(),
            scratch_depth: 0,
            hoisted_magic_r8: None,
            hoisted_magic_r9: None,
            pin_param0_str_rdi_rsi: None,
            shrink_wrapped_prologue: false,
            parameter_abi,
        };

        // String offsets and bytes are identical whether emitting one function or the whole program.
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
        cg
    }

    fn compile_code_with_mode(prog:&CompiledProgram,target:TargetOs,cpu:&CpuFeatures,diagnostic:bool)->(Self,usize,Vec<(String,usize,usize)>) {
        let mut cg = Self::new_for_program(prog, target, cpu, diagnostic);

        let main_idx = prog
            .funcs
            .iter()
            .position(|f| f.name == "main")
            .unwrap_or(0);

        let mut symbols = Vec::new();

        // 1. Emit `_start` OS entry stub at offset 0
        let entry_offset = cg.code.len();
        cg.emit_entry_stub(main_idx,crate::host_runtime_x86::used(prog).iter().any(|s|matches!(*s,"__rt_host_env_count"|"__rt_host_env_at"|"__rt_host_arg_count"|"__rt_host_arg_at")));
        let entry_end = cg.code.len();
        symbols.push(("_start".to_string(), entry_offset, entry_end - entry_offset));

        // 2. Emit OS-specific & shared runtime helpers
        cg.emit_runtime_helpers(prog);
        let rt_end = cg.code.len();
        let mut rt_sorted: Vec<(&'static str, usize)> =
            cg.rt_offsets.iter().map(|(k, v)| (*k, *v)).collect();
        rt_sorted.sort_by_key(|(_, off)| *off);
        for (idx, (rt_name, rt_off)) in rt_sorted.iter().enumerate() {
            let next_off = rt_sorted
                .get(idx + 1)
                .map(|(_, o)| *o)
                .unwrap_or(rt_end);
            symbols.push(((*rt_name).to_string(), *rt_off, next_off - *rt_off));
        }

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
            let fn_start = cg.code.len();
            cg.func_offsets[i] = fn_start;
            cg.emit_function(func, &name_to_idx);
            let fn_end = cg.code.len();
            symbols.push((func.name.clone(), fn_start, fn_end - fn_start));
        }

        (cg, entry_offset, symbols)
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

    /// Address a compiler-selected function via RIP-relative relocation; this
    /// is internal metadata, never a source-level integer function pointer.
    fn emit_lea_rdx_func(&mut self, idx: usize) {
        self.emit(&[0x48,0x8d,0x15]);
        let p=self.code.len();self.emit(&[0,0,0,0]);
        self.relocs.push(Reloc {patch_pos:p,next_rip:self.code.len(),kind:RelocKind::CallFunc(idx)});
    }

    /// Resolve an internal worker symbol against this exact emitted function
    /// vector. The mandatory verifier still rejects all scoped operations;
    /// this private lowering is not a validation of symbol uniqueness.
    fn scoped_worker_target(&self, symbol:usize, names:&HashMap<&str,usize>)->usize {
        let &(off,len)=self.str_offsets.get(symbol).expect("invalid private scoped worker symbol");
        let name=std::str::from_utf8(&self.rodata[off..off+len]).expect("invalid worker symbol encoding");
        *names.get(name).expect("missing private scoped worker")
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

    fn emit_lea_rax_bss(&mut self, bss_off: usize) {
        // `lea rax, [rip + disp32]` -> 48 8D 05 <disp32>
        self.emit(&[0x48, 0x8D, 0x05]);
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
        } else if self.hoisted_magic_r8 == Some(val) {
            self.emit(&[0x4C, 0x89, 0xC0]); // mov rax, r8 (Machine LICM!)
        } else if self.hoisted_magic_r9 == Some(val) {
            self.emit(&[0x4C, 0x89, 0xC8]); // mov rax, r9 (Machine LICM!)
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
        } else if self.hoisted_magic_r8 == Some(val) {
            self.emit(&[0x4C, 0x89, 0xC1]); // mov rcx, r8 (Machine LICM!)
        } else if self.hoisted_magic_r9 == Some(val) {
            self.emit(&[0x4C, 0x89, 0xC9]); // mov rcx, r9 (Machine LICM!)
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

    /// `rax` is a qword count. Check all extent/cursor arithmetic BEFORE
    /// publishing a header or cursor. Linux/Windows OwnedBuf uses zeroed OS mappings;
    /// legacy target/DMA ranges remain in BSS and never overlap MMIO scratch.
    fn emit_checked_buffer_alloc(&mut self,dma:bool) {
        if !dma && matches!(self.target,TargetOs::LinuxX86_64|TargetOs::WindowsX86_64) {
            self.emit_owned_mapping_call("__rt_owned_alloc");
            return;
        }
        let mut bad=Vec::new();
        self.emit(&[0x48,0x3D]);self.emit(&(((ARENA_END-ARENA_START)/8-1) as u32).to_le_bytes());
        self.emit(&[0x0F,0x87]);bad.push(self.code.len());self.emit(&[0,0,0,0]); // ja fail (also negatives)
        self.emit_lea_r10_bss(0);
        self.emit(&[0x49,0x8B,0x8A,0x00,0x01,0x00,0x00]); // rcx=cursor
        self.emit(&[0x48,0x81,0xF9]);self.emit(&(ARENA_START as u32).to_le_bytes());
        self.emit(&[0x0F,0x82]);bad.push(self.code.len());self.emit(&[0,0,0,0]);
        self.emit(&[0x48,0x81,0xF9]);self.emit(&(ARENA_END as u32).to_le_bytes());
        self.emit(&[0x0F,0x87]);bad.push(self.code.len());self.emit(&[0,0,0,0]);
        if dma {
            // Align DATA to 64 bytes; the header is eight bytes before it.
            self.emit(&[0x48,0x83,0xC1,0x47,0x48,0x83,0xE1,0xC0,0x48,0x83,0xE9,0x08]);
        }
        self.emit(&[0x4C,0x8D,0x5C,0xC1,0x08]); // r11=cursor+count*8+8 (bounded above)
        self.emit(&[0x49,0x81,0xFB]);self.emit(&(ARENA_END as u32).to_le_bytes());
        self.emit(&[0x0F,0x87]);bad.push(self.code.len());self.emit(&[0,0,0,0]);
        self.emit(&[0x49,0x8D,0x14,0x0A]); // rdx=BSS+cursor
        self.emit(&[0x48,0x89,0x02]); // header=count
        self.emit(&[0x4D,0x89,0x9A,0x00,0x01,0x00,0x00]); // publish cursor=r11
        self.emit(&[0x48,0x89,0xD0]); // return handle
        let done=self.emit_jmp_placeholder();let failure=self.code.len();
        for patch in bad {self.patch_rel32(patch,failure);}
        self.emit(&[0xBF,103,0,0,0]);self.emit_call_rt("__rt_exit");
        let end=self.code.len();self.patch_rel32(done,end);
    }

    fn emit_owned_mapping_call(&mut self,name:&'static str) {
        // Preserve the same Golda live/scratch registers as checked host I/O.
        self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53,0x48,0x89,0xc7]);
        self.emit_call_rt(name);
        self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]);
    }

    // ==================== ENTRY STUB & OS RUNTIME HELPERS ====================

    fn emit_entry_stub(&mut self, main_idx: usize, host_args:bool) {
        if host_args && self.target==TargetOs::LinuxX86_64 {
            // Save kernel argc/argv stack BEFORE alignment, CPUID or any push.
            // BSS+0x120 is disjoint from formatting scratch/cursor/CPU flags.
            self.emit_lea_r10_bss(0x120);
            self.emit(&[0x49,0x89,0x22]); // mov [r10],rsp
        }
        // Align stack to 16 bytes (`and rsp, -16`)
        self.emit(&[0x48, 0x83, 0xE4, 0xF0]);

        // Round-to-nearest/ties-to-even, masked exceptions, gradual underflow.
        // Strict FP must not silently enable FTZ/DAZ, even on an FMA-capable CPU.
        // Fast-math permits contraction but does not require flushing subnormals.
        while self.rodata.len() & 7 != 0 {
            self.rodata.push(0);
        }
        let mxcsr_off = self.rodata.len();
        self.rodata.extend_from_slice(&0x1F80u32.to_le_bytes());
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

    fn body_needs_fma(body:&[SirStmt])->bool{
        let mut todo:Vec<_>=body.iter().collect();let mut expr=Vec::new();
        while let Some(s)=todo.pop(){match s{
            SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))=>expr.push(init),
            SirStmt::IndexAssign {idx,val,..}=>expr.extend([idx,val]),SirStmt::FieldAssign {val,..}=>expr.push(val),
            SirStmt::If {cond,then_body,else_body}=>{expr.push(cond);todo.extend(then_body);todo.extend(else_body);},
            SirStmt::While {cond,body}=>{expr.push(cond);todo.extend(body);},SirStmt::ForRange {start,end,body,..}=>{expr.extend([start,end]);todo.extend(body);},
            SirStmt::Switch {scrut,cases,default_body}=>{expr.push(scrut);todo.extend(default_body);for(_,b)in cases{todo.extend(b);}},
            SirStmt::CfgGraph {blocks,..}=>for b in blocks{todo.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}=>expr.push(cond),SirCfgTerm::Return(Some(e))=>expr.push(e),_=>{}}},
            SirStmt::TailCallSelf {args}=>expr.extend(args),SirStmt::Prefetch {idx,..}=>expr.push(idx),SirStmt::SimdVecLoop {kind:crate::ast::VecLoopKind::FmaF64,..}=>return true,_=>{},
        }}
        while let Some(e)=expr.pop(){if matches!(e,SirExpr::Fma {..}){return true;}expr.extend(crate::sir_verify::expr_children(e));}false
    }
    fn emit_runtime_helpers(&mut self,prog:&CompiledProgram) {
        let mut names: std::collections::BTreeSet<&'static str> = crate::host_runtime_x86::used(prog);
        // StdFn::WriteFile/FileExists/FileSize on Windows directly emit calls to
        // these host intrinsics without going through StdCall expressions, so
        // used() won't see them. Ensure they're registered and their helper
        // bytes emitted so rt_offsets has valid entries for reloc resolution.
        if self.target != TargetOs::LinuxX86_64 {
            // Parallel loops/reductions use deterministic serial lowering on
            // targets without Linux fork/shared-mmap. Direct uses of these
            // helpers are rejected by the target verifier.
            for name in ["__rt_sched_mmap", "__rt_sched_fork", "__rt_sched_wait", "__rt_sched_load", "__rt_sched_store", "__rt_sched_workers", "__rt_scope_fork_registered", "__rt_scope_wait_exact"] { names.remove(name); }
        }
        if self.target == TargetOs::WindowsX86_64 {
            for name in ["__rt_host_open","__rt_host_write","__rt_host_close","__rt_host_seek","__rt_host_rename_new"] {
                names.insert(name);
            }
            // HostRename is routed to __rt_host_rename_new by codegen, and
            // HostChmod/HostClockRead are codegen no-ops: none have a Win64
            // helper, so drop them to avoid unreachable!() in dispatch.
            names.remove("__rt_host_rename");
            names.remove("__rt_host_chmod");
            names.remove("__rt_host_clock_read");
        }
        for name in names {
            self.rt_offsets.insert(name,self.code.len());
            if self.target == TargetOs::WindowsX86_64 && (name.starts_with("__rt_chan_") || (name.starts_with("__rt_sched_") && name != "__rt_sched_io_poll")) {
                // Pure in-memory cooperative helpers use Golda's internal ABI
                // on both OS targets; unlike io_poll they make no syscalls.
                self.emit(&crate::host_runtime_x86::helper(name));
            } else if self.target == TargetOs::WindowsX86_64 {
                let (bytes, imports, bss) = if name=="__rt_sched_io_poll" {
                    crate::windows_scheduler_x86::helper(name)
                } else if matches!(name,"__rt_host_open_dir"|"__rt_host_read_dir"|"__rt_host_close") {
                    crate::windows_directory_x86::helper(name)
                } else if matches!(name,"__rt_host_arg_count"|"__rt_host_arg_at"|"__rt_host_env_count"|"__rt_host_env_at") {
                    crate::windows_context_x86::helper(name)
                } else if matches!(name,"__rt_host_fstat"|"__rt_host_seek"|"__rt_host_truncate") {
                    crate::windows_metadata_x86::helper(name)
                } else if matches!(name,"__rt_host_lstat"|"__rt_host_mkdir"|"__rt_host_remove"|"__rt_host_rename_new") {
                    crate::windows_path_x86::helper(name)
                } else if name=="__rt_host_run" {
                    crate::windows_process_x86::helper(name)
                } else { crate::windows_file_x86::helper(name) };
                let base = self.code.len();
                self.emit(&bytes);
                for (offset, import) in imports {
                    self.relocs.push(Reloc { patch_pos: base + offset, next_rip: base + offset + 4, kind: RelocKind::WinIat(import) });
                }
                for (offset, address) in bss {
                    self.relocs.push(Reloc { patch_pos: base + offset, next_rip: base + offset + 4, kind: RelocKind::BssOff(address) });
                }
            } else {
                // Linux uses the host_runtime_x86 helpers (raw `ppoll` syscall
                // for `__rt_sched_io_poll`). Bare metal has no kernel, so its
                // I/O driver must be syscall-free: route `__rt_sched_io_poll`
                // to the bare-metal MMIO-poll implementation. All other helpers
                // are platform-independent pure memory and share the Linux bytes.
                let bytes = if self.target == TargetOs::BareMetalX86_64
                    && name == "__rt_sched_io_poll"
                {
                    crate::async_scheduler_x86::baremetal_io_poll()
                } else {
                    crate::host_runtime_x86::helper(name)
                };
                self.emit(&bytes);
            }
        }
        if !self.cpu.fma && prog.funcs.iter().any(|f|Self::body_needs_fma(&f.body)){
        self.rt_offsets.insert("__rt_soft_fma",self.code.len());
        // Wrapper preserves Golda's callee-live RSI/RDI/R8/R9 in addition to
        // SysV callee-saved registers preserved by the integer-only helper.
        self.emit(&[0x56,0x57,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]);
        self.emit(&[0x48,0x89,0xC7,0x48,0x89,0xCE]); // a=rax,b=rcx,c=rdx -> rdi,rsi,rdx
        self.emit(&[0xE8,0x0B,0,0,0]); // call body after wrapper suffix
        self.emit(&[0x41,0x5B,0x41,0x5A,0x41,0x59,0x41,0x58,0x5F,0x5E,0xC3]);
        self.emit(crate::soft_fma_x86::SOFT_FMA);
        }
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
            TargetOs::BareMetalX86_64 => {
                // Freestanding: enable interrupts and halt forever (no libc/syscall exit).
                self.emit(&[0xFB]); // sti
                self.emit(&[0xF4]); // hlt
                self.emit(&[0xEB, 0xFE]); // jmp -2 (halt loop)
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
            TargetOs::BareMetalX86_64 => {
                // Freestanding 16550 UART write to COM1 (0x3F8). Poll LSR (0x3FD) bit 5 (TX empty),
                // then `out` each byte. `fd` (rdi) is ignored — there is a single serial console.
                self.emit(&[0x55]); // push rbp
                self.emit(&[0x48, 0x89, 0xE5]); // mov rbp, rsp
                self.emit(&[0x41, 0x54, 0x41, 0x55]); // push r12, r13
                self.emit(&[0x49, 0x89, 0xF4]); // mov r12, rsi (ptr)
                self.emit(&[0x49, 0x89, 0xD5]); // mov r13, rdx (len)
                self.emit(&[0x4D, 0x85, 0xED]); // test r13, r13
                let uart_empty = self.code.len();
                self.emit(&[0x74, 0x00]); // jz uart_done
                let uart_loop = self.code.len();
                self.emit(&[0x66, 0xBA, 0xFD, 0x03]); // mov dx, 0x3FD (LSR)
                self.emit(&[0xEC]); // in al, dx
                self.emit(&[0xA8, 0x20]); // test al, 0x20 (TX empty)
                let uart_jz = self.code.len();
                self.emit(&[0x74, 0x00]); // jz uart_loop (poll again)
                self.emit(&[0x66, 0xBA, 0xF8, 0x03]); // mov dx, 0x3F8 (THR)
                self.emit(&[0x41, 0x8A, 0x04, 0x24]); // mov al, [r12]
                self.emit(&[0xEE]); // out dx, al
                self.emit(&[0x49, 0xFF, 0xC4]); // inc r12
                self.emit(&[0x49, 0xFF, 0xCD]); // dec r13
                self.emit(&[0x4D, 0x85, 0xED]); // test r13, r13
                let uart_jnz = self.code.len();
                self.emit(&[0x75, 0x00]); // jnz uart_loop
                self.code[uart_jz + 1] = (uart_loop as isize - (uart_jz as isize + 2)) as u8;
                self.code[uart_jnz + 1] = (uart_loop as isize - (uart_jnz as isize + 2)) as u8;
                self.code[uart_empty + 1] = (self.code.len() - (uart_empty + 2)) as u8;
                self.emit(&[0x41, 0x5D, 0x41, 0x5C, 0x5D, 0xC3]); // pop r13, r12, rbp; ret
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
                self.emit(&[0x48, 0x6B, 0xC0, 100]); // 64-bit `imul rax, rax, 100` (10MHz QPC -> ns)
                self.emit(&[0x48, 0x89, 0xEC, 0x5D, 0xC3]);
            }
            TargetOs::BareMetalX86_64 => {
                // Freestanding: `rdtsc` hardware timestamp counter (no OS clock).
                self.emit(&[0x0F, 0x31, 0xC3]); // rdtsc; ret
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
        // Pillars #2 & #16: Poletto–Sarkar 7-GPR + 8-XMM Linear-Scan RegAlloc + Stack-Slot Coloring!
        let plan = if self.diagnostic {
            let mut p = crate::regalloc::RegAllocPlan::default();
            let mut off = 0i32;
            for (i,l) in func.locals.iter().enumerate() {
                // verify_program checked the representable frame bound first.
                off += (l.qword_count.max(1) * 8) as i32;
                p.stack_offset_of_slot.insert(i,off);
            }
            p
        } else { crate::regalloc::allocate_registers_and_frame(func, self.target) };
        let map_phys = |r: u8| -> HwReg {
            match r {
                3 => HwReg::Rbx,
                6 => HwReg::Rsi,
                7 => HwReg::Rdi,
                8 => HwReg::R8,
                9 => HwReg::R9,
                12 => HwReg::R12,
                13 => HwReg::R13,
                14 => HwReg::R14,
                _ => HwReg::R15,
            }
        };
        self.used_callee_regs = plan.used_callee_saved.iter().copied().map(map_phys).collect();
        self.xmm_save_rbp_off = plan.xmm_save_rbp_off.clone();
        self.slot_hw_reg = (0..func.locals.len())
            .map(|idx| plan.reg_of_slot.get(&idx).copied().map(map_phys))
            .collect();
        self.slot_xmm_reg = (0..func.locals.len())
            .map(|idx| plan.xmm_of_slot.get(&idx).copied())
            .collect();
        self.slot_rbp_off = (0..func.locals.len())
            .map(|idx| plan.stack_offset_of_slot.get(&idx).copied().unwrap_or(0))
            .collect();

        let callee_bytes = (self.used_callee_regs.len() as i32) * 8;
        let max_xmm_off = self.xmm_save_rbp_off.iter().map(|&(_, o)| o).max().unwrap_or(0);
        let max_off = self
            .slot_rbp_off
            .iter()
            .copied()
            .max()
            .unwrap_or(callee_bytes)
            .max(max_xmm_off);
        let total_aligned = (max_off.max(callee_bytes) + 15) & !15;
        let sub_bytes = if plan.uses_sysv_red_zone
            && self.used_callee_regs.is_empty()
            && self.xmm_save_rbp_off.is_empty()
            && Self::red_zone_scratch_safe(&func.body)
        {
            0
        } else {
            total_aligned - callee_bytes
        };
        self.frame_bytes = sub_bytes;
        self.shrink_wrapped_prologue = plan.shrink_wrapped_prologue
            && self.used_callee_regs.is_empty()
            && self.xmm_save_rbp_off.is_empty()
            && sub_bytes == 0
            && max_off == 0;

        // Minimal Prologue: omit `push rbp; mov rbp, rsp` entirely when shrink-wrapped!
        if !self.shrink_wrapped_prologue {
            self.emit(&[0x55, 0x48, 0x89, 0xE5]);
        }
        for reg in self.used_callee_regs.clone() {
            match reg {
                HwReg::Rbx => self.code.push(0x53),
                HwReg::Rsi => self.code.push(0x56),
                HwReg::Rdi => self.code.push(0x57),
                HwReg::R8 => self.emit(&[0x41, 0x50]),
                HwReg::R9 => self.emit(&[0x41, 0x51]),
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
        for &(xr, off) in &self.xmm_save_rbp_off.clone() {
            self.emit_save_xmm_rbp(xr, off);
        }

        // If `Rsi` or `Rdi` is allocated to ANY local slot (including caller-saved SysV leaves),
        // snapshot incoming `rdi` -> `r10`, `rsi` -> `r11` so parallel parameter writes cannot clobber arg0/arg1!
        let snapshot_rdi_rsi = self
            .slot_hw_reg
            .iter()
            .any(|r| matches!(r, Some(HwReg::Rsi | HwReg::Rdi)));
        self.pin_param0_str_rdi_rsi = if !self.diagnostic && matches!(
            self.target,
            TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64
        ) && func.name != "main"
            && plan.is_pure_leaf
            && !snapshot_rdi_rsi
            && !crate::regalloc::stmts_clobber_rsi_rdi(&func.body)
        {
            func.params.first().and_then(|(_, ty, ps)| {
                if matches!(ty, Type::Str) && !Self::stmts_write_slot(&func.body, *ps) {
                    Some(*ps)
                } else {
                    None
                }
            })
        } else {
            None
        };
        if snapshot_rdi_rsi && !func.params.is_empty() {
            self.emit(&[0x49, 0x89, 0xFA]); // mov r10, rdi
            if func.params.len() >= 2 {
                self.emit(&[0x49, 0x89, 0xF3]); // mov r11, rsi
            }
        }

        // Move register arguments (`rdi, rsi, rdx, rcx, r8, r9`) into parameter slots (register, XMM, or stack)
        let arg_regs: [(u8, u8); 6] = [
            (0x48, 0x7D), // rdi -> ModRM reg=7
            (0x48, 0x75), // rsi -> reg=6
            (0x48, 0x55), // rdx -> reg=2
            (0x48, 0x4D), // rcx -> reg=1
            (0x4C, 0x45), // r8  -> REX.R + reg=0
            (0x4C, 0x4D), // r9  -> REX.R + reg=1
        ];
        let mov_rax_arg: [&[u8]; 6] = [
            &[0x48, 0x89, 0xF8], // mov rax, rdi
            &[0x48, 0x89, 0xF0], // mov rax, rsi
            &[0x48, 0x89, 0xD0], // mov rax, rdx
            &[0x48, 0x89, 0xC8], // mov rax, rcx
            &[0x4C, 0x89, 0xC0], // mov rax, r8
            &[0x4C, 0x89, 0xC8], // mov rax, r9
        ];
        let mut reg_cursor = 0usize;
        let parameter_abi=self.parameter_abi[&func.name].clone();
        for ((_, _pty, slot),shape) in func.params.iter().zip(parameter_abi) {
            let off = self.slot_rbp_off[*slot];
            if shape.words()>1 {
                for word in 0..shape.words() {let sub_off=off-word as i32*8;
                    if reg_cursor < 6 {
                        if self.pin_param0_str_rdi_rsi != Some(*slot) {
                            self.store_arg_reg(arg_regs[reg_cursor], sub_off);
                        }
                    } else {
                        let stack_disp = 16 + ((reg_cursor - 6) * 8) as i32;
                        self.emit(&[0x48, 0x8B, 0x85]);
                        self.emit(&stack_disp.to_le_bytes());
                        self.emit_store_rax_rbp(sub_off);
                    }
                    reg_cursor += 1;
                }
            } else if reg_cursor < 6 {
                if self.slot_hw_reg[*slot].is_some() || self.slot_xmm_reg[*slot].is_some() {
                    if snapshot_rdi_rsi && reg_cursor == 0 {
                        self.emit(&[0x4C, 0x89, 0xD0]); // mov rax, r10
                    } else if snapshot_rdi_rsi && reg_cursor == 1 {
                        self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11
                    } else {
                        self.emit(mov_rax_arg[reg_cursor]);
                    }
                    self.store_rax_slot(*slot);
                } else if snapshot_rdi_rsi && reg_cursor == 0 {
                    self.store_arg_reg((0x4C, 0x55), off); // mov [rbp - off], r10
                } else if snapshot_rdi_rsi && reg_cursor == 1 {
                    self.store_arg_reg((0x4C, 0x5D), off); // mov [rbp - off], r11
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

        // Default epilogue (only needed when last statement is not an unconditional `Return`)
        if !matches!(func.body.last(), Some(SirStmt::Return(_))) {
            self.emit(&[0x31, 0xC0]); // xor eax, eax
            self.emit_epilogue();
        }
    }

    fn emit_save_xmm_rbp(&mut self, xr: u8, rbp_off: i32) {
        let neg = -rbp_off;
        let rex_r = if xr >= 8 { 0x44 } else { 0 };
        let rlow = (xr & 7) << 3;
        if matches!(self.target, TargetOs::WindowsX86_64) {
            // `movups [rbp + disp32], xmmK` -> [REX] 0F 11 85 <disp32>
            if rex_r != 0 {
                self.code.push(rex_r);
            }
            self.emit(&[0x0F, 0x11, 0x85 | rlow]);
            self.emit(&neg.to_le_bytes());
        } else {
            // `movsd [rbp + disp32], xmmK` -> F2 [REX] 0F 11 85 <disp32>
            self.code.push(0xF2);
            if rex_r != 0 {
                self.code.push(rex_r);
            }
            self.emit(&[0x0F, 0x11, 0x85 | rlow]);
            self.emit(&neg.to_le_bytes());
        }
    }

    fn emit_restore_xmm_rbp(&mut self, xr: u8, rbp_off: i32) {
        let neg = -rbp_off;
        let rex_r = if xr >= 8 { 0x44 } else { 0 };
        let rlow = (xr & 7) << 3;
        if matches!(self.target, TargetOs::WindowsX86_64) {
            if rex_r != 0 {
                self.code.push(rex_r);
            }
            self.emit(&[0x0F, 0x10, 0x85 | rlow]);
            self.emit(&neg.to_le_bytes());
        } else {
            self.code.push(0xF2);
            if rex_r != 0 {
                self.code.push(rex_r);
            }
            self.emit(&[0x0F, 0x10, 0x85 | rlow]);
            self.emit(&neg.to_le_bytes());
        }
    }

    // Return and tail-call paths leave all enclosing loops without taking their
    // normal exit edge. Discard saved dynamic bounds before restoring the frame;
    // this is required even when frame_bytes == 0 or there is no frame pointer.
    fn emit_unwind_loop_bounds(&mut self) {
        let count = self.loop_stack.iter().filter(|l| l.pushed_end).count();
        for _ in 0..count { self.emit(&[0x48, 0x83, 0xC4, 0x10]); }
    }

    fn emit_epilogue(&mut self) {
        self.emit_unwind_loop_bounds();
        if self.shrink_wrapped_prologue {
            self.code.push(0xC3); // single-byte `ret` (zero frame / zero callee-saves!)
            return;
        }
        for &(xr, off) in self.xmm_save_rbp_off.clone().iter().rev() {
            self.emit_restore_xmm_rbp(xr, off);
        }
        let callee_bytes = (self.used_callee_regs.len() as i32) * 8;
        if callee_bytes == 0 {
            if self.frame_bytes > 0 {
                self.emit(&[0x48, 0x89, 0xEC]); // mov rsp, rbp
            }
        } else if self.frame_bytes > 0 {
            let neg = -callee_bytes;
            self.emit(&[0x48, 0x8D, 0x65, neg as u8]); // lea rsp, [rbp - callee_bytes]
        }
        let regs = self.used_callee_regs.clone();
        for reg in regs.into_iter().rev() {
            match reg {
                HwReg::Rbx => self.code.push(0x5B),
                HwReg::Rsi => self.code.push(0x5E),
                HwReg::Rdi => self.code.push(0x5F),
                HwReg::R8 => self.emit(&[0x41, 0x58]),
                HwReg::R9 => self.emit(&[0x41, 0x59]),
                HwReg::R12 => self.emit(&[0x41, 0x5C]),
                HwReg::R13 => self.emit(&[0x41, 0x5D]),
                HwReg::R14 => self.emit(&[0x41, 0x5E]),
                HwReg::R15 => self.emit(&[0x41, 0x5F]),
            }
        }
        self.emit(&[0x5D, 0xC3]); // pop rbp; ret
    }

    fn emit_movq_rax_from_xmm(&mut self, xr: u8) {
        // `movq rax, xmmK` -> 66 REX(W=1, R=xr>=8) 0F 7E C0|(xr&7)<<3
        let rex = 0x48 | (if xr >= 8 { 0x04 } else { 0 });
        self.emit(&[0x66, rex, 0x0F, 0x7E, 0xC0 | ((xr & 7) << 3)]);
    }

    fn emit_movq_xmm_from_rax(&mut self, xr: u8) {
        // `movq xmmK, rax` -> 66 REX(W=1, R=xr>=8) 0F 6E C0|(xr&7)<<3
        let rex = 0x48 | (if xr >= 8 { 0x04 } else { 0 });
        self.emit(&[0x66, rex, 0x0F, 0x6E, 0xC0 | ((xr & 7) << 3)]);
    }

    fn emit_movsd_xmm_xmm(&mut self, dst_xmm: u8, src_xmm: u8) {
        if dst_xmm == src_xmm {
            return;
        }
        // `movapd dst, src` -> 66 [REX] 0F 28 C0 | ((dst&7)<<3) | (src&7)
        let rex = (if dst_xmm >= 8 { 0x04 } else { 0 }) | (if src_xmm >= 8 { 0x01 } else { 0 });
        self.code.push(0x66);
        if rex != 0 {
            self.code.push(0x40 | rex);
        }
        self.emit(&[0x0F, 0x28, 0xC0 | ((dst_xmm & 7) << 3) | (src_xmm & 7)]);
    }

    fn emit_sse_sd_rr(&mut self, op_byte: u8, dst_xmm: u8, src_xmm: u8) {
        // `addsd/subsd/mulsd/divsd dst_xmm, src_xmm` -> F2 [REX] 0F <op_byte> C0|((dst&7)<<3)|(src&7)
        let rex = (if dst_xmm >= 8 { 0x04 } else { 0 }) | (if src_xmm >= 8 { 0x01 } else { 0 });
        self.code.push(0xF2);
        if rex != 0 {
            self.code.push(0x40 | rex);
        }
        self.emit(&[0x0F, op_byte, 0xC0 | ((dst_xmm & 7) << 3) | (src_xmm & 7)]);
    }

    fn emit_load_xmm_rbp(&mut self, dst_xmm: u8, rbp_off: i32) {
        let neg = -rbp_off;
        self.code.push(0xF2);
        if dst_xmm >= 8 {
            self.code.push(0x44);
        }
        if (-128..=127).contains(&neg) {
            self.emit(&[0x0F, 0x10, 0x45 | ((dst_xmm & 7) << 3), neg as u8]);
        } else {
            self.emit(&[0x0F, 0x10, 0x85 | ((dst_xmm & 7) << 3)]);
            self.emit(&neg.to_le_bytes());
        }
    }

    fn emit_store_xmm_rbp(&mut self, src_xmm: u8, rbp_off: i32) {
        let neg = -rbp_off;
        self.code.push(0xF2);
        if src_xmm >= 8 {
            self.code.push(0x44);
        }
        if (-128..=127).contains(&neg) {
            self.emit(&[0x0F, 0x11, 0x45 | ((src_xmm & 7) << 3), neg as u8]);
        } else {
            self.emit(&[0x0F, 0x11, 0x85 | ((src_xmm & 7) << 3)]);
            self.emit(&neg.to_le_bytes());
        }
    }

    fn load_rax_slot(&mut self, slot: usize) {
        if let Some(xr) = self.slot_xmm_reg[slot] {
            self.emit_movq_rax_from_xmm(xr);
            return;
        }
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xD8]),
            Some(HwReg::Rsi) => self.emit(&[0x48, 0x89, 0xF0]),
            Some(HwReg::Rdi) => self.emit(&[0x48, 0x89, 0xF8]),
            Some(HwReg::R8) => self.emit(&[0x4C, 0x89, 0xC0]),
            Some(HwReg::R9) => self.emit(&[0x4C, 0x89, 0xC8]),
            Some(HwReg::R12) => self.emit(&[0x4C, 0x89, 0xE0]),
            Some(HwReg::R13) => self.emit(&[0x4C, 0x89, 0xE8]),
            Some(HwReg::R14) => self.emit(&[0x4C, 0x89, 0xF0]),
            Some(HwReg::R15) => self.emit(&[0x4C, 0x89, 0xF8]),
            None => self.emit_load_rax_rbp(self.slot_rbp_off[slot]),
        }
    }

    fn load_rcx_slot(&mut self, slot: usize) {
        if let Some(xr) = self.slot_xmm_reg[slot] {
            let rex = 0x48 | (if xr >= 8 { 0x04 } else { 0 });
            self.emit(&[0x66, rex, 0x0F, 0x7E, 0xC1 | ((xr & 7) << 3)]);
            return;
        }
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xD9]),
            Some(HwReg::Rsi) => self.emit(&[0x48, 0x89, 0xF1]),
            Some(HwReg::Rdi) => self.emit(&[0x48, 0x89, 0xF9]),
            Some(HwReg::R8) => self.emit(&[0x4C, 0x89, 0xC1]),
            Some(HwReg::R9) => self.emit(&[0x4C, 0x89, 0xC9]),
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
        if let Some(xr) = self.slot_xmm_reg[slot] {
            self.emit_movq_xmm_from_rax(xr);
            return;
        }
        match self.slot_hw_reg[slot] {
            Some(HwReg::Rbx) => self.emit(&[0x48, 0x89, 0xC3]),
            Some(HwReg::Rsi) => self.emit(&[0x48, 0x89, 0xC6]),
            Some(HwReg::Rdi) => self.emit(&[0x48, 0x89, 0xC7]),
            Some(HwReg::R8) => self.emit(&[0x49, 0x89, 0xC0]),
            Some(HwReg::R9) => self.emit(&[0x49, 0x89, 0xC1]),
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
            Some(HwReg::Rsi) => self.emit(&[0x48, 0xFF, 0xC6]),
            Some(HwReg::Rdi) => self.emit(&[0x48, 0xFF, 0xC7]),
            Some(HwReg::R8) => self.emit(&[0x49, 0xFF, 0xC0]),
            Some(HwReg::R9) => self.emit(&[0x49, 0xFF, 0xC1]),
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

    fn hw_reg_enc(r: HwReg) -> (u8, u8) {
        match r {
            HwReg::Rbx => (0, 3),
            HwReg::Rsi => (0, 6),
            HwReg::Rdi => (0, 7),
            HwReg::R8 => (1, 0),
            HwReg::R9 => (1, 1),
            HwReg::R12 => (1, 4),
            HwReg::R13 => (1, 5),
            HwReg::R14 => (1, 6),
            HwReg::R15 => (1, 7),
        }
    }

    fn array_elem_layout(arr_ty: &Type) -> (u8, bool, bool) {
        let Type::Array(ref elem, _) = *arr_ty else {
            return (8, true, false);
        };
        match **elem {
            Type::Bool => (1, false, false),
            Type::F32 => (4, false, true),
            Type::BitInt { signed, bits } => {
                let sz = if bits <= 8 {
                    1
                } else if bits <= 16 {
                    2
                } else if bits <= 32 {
                    4
                } else {
                    8
                };
                (sz, signed, false)
            }
            _ => (8, true, false),
        }
    }

    fn sib_ss(scale: u8) -> u8 {
        match scale {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => 3,
        }
    }

    /// 1-instruction `[rbp + disp32]` packed load (`1B`/`2B`/`4B`/`8B`, signed/unsigned/`f32`) into `rax`!
    fn emit_load_rax_rbp_disp_typed(&mut self, disp: i32, elem_size: u8, signed: bool, is_f32: bool) {
        if is_f32 {
            // `cvtss2sd xmm5, dword ptr [rbp + disp32]`; `movq rax, xmm5` (preserves `xmm0..xmm4`!)
            self.emit(&[0xF3, 0x0F, 0x5A, 0xAD]);
            self.emit(&disp.to_le_bytes());
            self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xE8]);
            return;
        }
        match (elem_size, signed) {
            (1, true) => {
                self.emit(&[0x48, 0x0F, 0xBE, 0x85]); // movsx rax, byte ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            (1, false) => {
                self.emit(&[0x0F, 0xB6, 0x85]); // movzx eax, byte ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            (2, true) => {
                self.emit(&[0x48, 0x0F, 0xBF, 0x85]); // movsx rax, word ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            (2, false) => {
                self.emit(&[0x0F, 0xB7, 0x85]); // movzx eax, word ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            (4, true) => {
                self.emit(&[0x48, 0x63, 0x85]); // movsxd rax, dword ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            (4, false) => {
                self.emit(&[0x8B, 0x85]); // mov eax, dword ptr [rbp + disp32]
                self.emit(&disp.to_le_bytes());
            }
            _ => {
                if (-128..=127).contains(&disp) {
                    self.emit(&[0x48, 0x8B, 0x45, disp as u8]);
                } else {
                    self.emit(&[0x48, 0x8B, 0x85]);
                    self.emit(&disp.to_le_bytes());
                }
            }
        }
    }

    /// 1-instruction SIB `[rbp + idx_reg * scale + disp32]` packed load into `rax`!
    fn emit_load_rax_sib_rbp_typed(
        &mut self,
        idx_ext: u8,
        idx_low3: u8,
        elem_size: u8,
        disp: i32,
        signed: bool,
        is_f32: bool,
    ) {
        let sib = (Self::sib_ss(elem_size) << 6) | ((idx_low3 & 7) << 3) | 5;
        if is_f32 {
            self.code.push(0xF3);
            if idx_ext != 0 {
                self.code.push(0x42);
            }
            self.emit(&[0x0F, 0x5A, 0xAC, sib]); // cvtss2sd xmm5, [rbp + idx*4 + disp32]
            self.emit(&disp.to_le_bytes());
            self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xE8]); // movq rax, xmm5
            return;
        }
        let rex_x = idx_ext << 1;
        match (elem_size, signed) {
            (1, true) => {
                self.emit(&[0x48 | rex_x, 0x0F, 0xBE, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            (1, false) => {
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x0F, 0xB6, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            (2, true) => {
                self.emit(&[0x48 | rex_x, 0x0F, 0xBF, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            (2, false) => {
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x0F, 0xB7, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            (4, true) => {
                self.emit(&[0x48 | rex_x, 0x63, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            (4, false) => {
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x8B, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            _ => {
                self.emit(&[0x48 | rex_x, 0x8B, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
        }
    }

    /// 1-instruction `[rbp + disp32]` packed store from `rax`!
    fn emit_store_rax_rbp_disp_typed(&mut self, disp: i32, elem_size: u8, is_f32: bool) {
        if is_f32 {
            self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xE8]); // movq xmm5, rax
            self.emit(&[0xF2, 0x0F, 0x5A, 0xED]);       // cvtsd2ss xmm5, xmm5
            self.emit(&[0xF3, 0x0F, 0x11, 0xAD]);       // movss dword ptr [rbp + disp32], xmm5
            self.emit(&disp.to_le_bytes());
            return;
        }
        match elem_size {
            1 => {
                self.emit(&[0x88, 0x85]); // mov byte ptr [rbp + disp32], al
                self.emit(&disp.to_le_bytes());
            }
            2 => {
                self.emit(&[0x66, 0x89, 0x85]); // mov word ptr [rbp + disp32], ax
                self.emit(&disp.to_le_bytes());
            }
            4 => {
                self.emit(&[0x89, 0x85]); // mov dword ptr [rbp + disp32], eax
                self.emit(&disp.to_le_bytes());
            }
            _ => {
                if (-128..=127).contains(&disp) {
                    self.emit(&[0x48, 0x89, 0x45, disp as u8]);
                } else {
                    self.emit(&[0x48, 0x89, 0x85]);
                    self.emit(&disp.to_le_bytes());
                }
            }
        }
    }

    /// 1-instruction SIB `[rbp + idx_reg * scale + disp32]` packed store from `rax`!
    fn emit_store_rax_sib_rbp_typed(
        &mut self,
        idx_ext: u8,
        idx_low3: u8,
        elem_size: u8,
        disp: i32,
        is_f32: bool,
    ) {
        let sib = (Self::sib_ss(elem_size) << 6) | ((idx_low3 & 7) << 3) | 5;
        let rex_x = idx_ext << 1;
        if is_f32 {
            self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xE8]); // movq xmm5, rax
            self.emit(&[0xF2, 0x0F, 0x5A, 0xED]);       // cvtsd2ss xmm5, xmm5
            self.code.push(0xF3);
            if rex_x != 0 {
                self.code.push(0x40 | rex_x);
            }
            self.emit(&[0x0F, 0x11, 0xAC, sib]); // movss [rbp + idx*4 + disp32], xmm5
            self.emit(&disp.to_le_bytes());
            return;
        }
        match elem_size {
            1 => {
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x88, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            2 => {
                self.code.push(0x66);
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x89, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            4 => {
                if rex_x != 0 {
                    self.code.push(0x40 | rex_x);
                }
                self.emit(&[0x89, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
            _ => {
                self.emit(&[0x48 | rex_x, 0x89, 0x84, sib]);
                self.emit(&disp.to_le_bytes());
            }
        }
    }

    /// 1-instruction SIB `[rsi + rcx * scale]` packed load (`SliceGet`) into `rax`!
    fn emit_load_rax_rsi_rcx_typed(&mut self, elem_size: u8, signed: bool, is_f32: bool) {
        let sib = (Self::sib_ss(elem_size) << 6) | (1 << 3) | 6; // base=rsi(6), idx=rcx(1)
        if is_f32 {
            self.emit(&[0xF3, 0x0F, 0x5A, 0x2C, sib]); // cvtss2sd xmm5, [rsi + rcx*4]
            self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xE8]); // movq rax, xmm5
            return;
        }
        match (elem_size, signed) {
            (1, true) => self.emit(&[0x48, 0x0F, 0xBE, 0x04, sib]),
            (1, false) => self.emit(&[0x0F, 0xB6, 0x04, sib]),
            (2, true) => self.emit(&[0x48, 0x0F, 0xBF, 0x04, sib]),
            (2, false) => self.emit(&[0x0F, 0xB7, 0x04, sib]),
            (4, true) => self.emit(&[0x48, 0x63, 0x04, sib]),
            (4, false) => self.emit(&[0x8B, 0x04, sib]),
            _ => self.emit(&[0x48, 0x8B, 0x04, sib]),
        }
    }

    /// 1-instruction SIB `[rsi + rcx * scale]` packed store (`SliceSet`) from `rax`!
    fn emit_store_rax_rsi_rcx_typed(&mut self, elem_size: u8, is_f32: bool) {
        let sib = (Self::sib_ss(elem_size) << 6) | (1 << 3) | 6;
        if is_f32 {
            self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xE8]);
            self.emit(&[0xF2, 0x0F, 0x5A, 0xED]);
            self.emit(&[0xF3, 0x0F, 0x11, 0x2C, sib]);
            return;
        }
        match elem_size {
            1 => self.emit(&[0x88, 0x04, sib]),
            2 => self.emit(&[0x66, 0x89, 0x04, sib]),
            4 => self.emit(&[0x89, 0x04, sib]),
            _ => self.emit(&[0x48, 0x89, 0x04, sib]),
        }
    }

    fn add_hw_reg_rax(&mut self, dst: HwReg) {
        let (ext, low3) = Self::hw_reg_enc(dst);
        self.emit(&[0x48 | ext, 0x01, 0xC0 | low3]); // add <dst>, rax
    }

    fn dec_hw_reg(&mut self, r: HwReg) {
        let (ext, low3) = Self::hw_reg_enc(r);
        self.emit(&[0x48 | ext, 0xFF, 0xC8 | low3]); // dec <r>
    }

    fn inc_hw_reg(&mut self, r: HwReg) {
        let (ext, low3) = Self::hw_reg_enc(r);
        self.emit(&[0x48 | ext, 0xFF, 0xC0 | low3]); // inc <r>
    }

    fn sub_hw_imm8(&mut self, r: HwReg, imm: u8) {
        let (ext, low3) = Self::hw_reg_enc(r);
        self.emit(&[0x48 | ext, 0x83, 0xE8 | low3, imm]);
    }

    fn add_hw_imm8(&mut self, r: HwReg, imm: u8) {
        let (ext, low3) = Self::hw_reg_enc(r);
        self.emit(&[0x48 | ext, 0x83, 0xC0 | low3, imm]);
    }

    fn expr_has_mod4_test(e: &SirExpr, iter_slot: usize) -> bool {
        match e {
            SirExpr::Binary {
                op: BinOp::BitAnd,
                lhs,
                rhs,
                ..
            } => {
                if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == iter_slot)
                    && matches!(rhs.as_ref(), SirExpr::Int(1 | 3))
                {
                    return true;
                }
                Self::expr_has_mod4_test(lhs, iter_slot) || Self::expr_has_mod4_test(rhs, iter_slot)
            }
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => {
                Self::expr_has_mod4_test(lhs, iter_slot) || Self::expr_has_mod4_test(rhs, iter_slot)
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a)
            | SirExpr::Index { idx: a, .. } => Self::expr_has_mod4_test(a, iter_slot),
            SirExpr::Lea { base, index, .. } => {
                base.as_ref()
                    .is_some_and(|b| Self::expr_has_mod4_test(b, iter_slot))
                    || Self::expr_has_mod4_test(index, iter_slot)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                Self::expr_has_mod4_test(cond, iter_slot)
                    || Self::expr_has_mod4_test(then_val, iter_slot)
                    || Self::expr_has_mod4_test(else_val, iter_slot)
            }
            _ => false,
        }
    }

    fn expr_is_two_qword_or_agg(expr: &SirExpr, func: &SirFunc) -> bool {
        match expr {
            SirExpr::StrId(_)
            | SirExpr::ArrayLit { .. }
            | SirExpr::ArrayRepeat { .. }
            | SirExpr::StructLit { .. } => true,
            SirExpr::Var(s) => func.locals.get(*s).is_some_and(|l| {
                matches!(
                    l.ty,
                    Type::Str | Type::Ref(_) | Type::Slice { .. } | Type::Array(_, _) | Type::Struct(_)
                ) || l.qword_count > 1
            }),
            SirExpr::StdCall { func: sfn, .. } => matches!(
                sfn,
                StdFn::SretBorrow | StdFn::SharedBorrow | StdFn::SliceFromArray
                    | StdFn::SliceFromBuf
                    | StdFn::BytesAsStr
                    | StdFn::StrSlice
                    | StdFn::StrTrim
                    | StdFn::FatPtrMake
                    | StdFn::SliceSubslice { .. }
            ),
            SirExpr::Select {
                then_val, else_val, ..
            } => {
                Self::expr_is_two_qword_or_agg(then_val, func)
                    || Self::expr_is_two_qword_or_agg(else_val, func)
            }
            _ => false,
        }
    }

    fn stmts_have_mod4_test(stmts: &[SirStmt], iter_slot: usize) -> bool {
        stmts.iter().any(|s| match s {
            SirStmt::Let { init: e, .. } | SirStmt::Assign { val: e, .. } | SirStmt::Expr(e) => {
                Self::expr_has_mod4_test(e, iter_slot)
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                Self::expr_has_mod4_test(idx, iter_slot) || Self::expr_has_mod4_test(val, iter_slot)
            }
            SirStmt::FieldAssign { val, .. } => Self::expr_has_mod4_test(val, iter_slot),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                Self::expr_has_mod4_test(cond, iter_slot)
                    || Self::stmts_have_mod4_test(then_body, iter_slot)
                    || Self::stmts_have_mod4_test(else_body, iter_slot)
            }
            _ => false,
        })
    }

    fn specialize_expr_mod4(e: &SirExpr, iter_slot: usize, lane_mod4: i64) -> SirExpr {
        match e {
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                lhs_iv,
                rhs_iv,
            } => {
                if *op == BinOp::BitAnd
                    && matches!(lhs.as_ref(), SirExpr::Var(s) if *s == iter_slot)
                {
                    if let SirExpr::Int(mask @ (1 | 3)) = rhs.as_ref() {
                        return SirExpr::Int(lane_mod4 & *mask);
                    }
                }
                let nl = Self::specialize_expr_mod4(lhs, iter_slot, lane_mod4);
                let nr = Self::specialize_expr_mod4(rhs, iter_slot, lane_mod4);
                if let (SirExpr::Int(a), SirExpr::Int(b)) = (&nl, &nr) {
                    match op {
                        BinOp::Eq => return SirExpr::Bool(a == b),
                        BinOp::Ne => return SirExpr::Bool(a != b),
                        BinOp::Lt => return SirExpr::Bool(a < b),
                        BinOp::Le => return SirExpr::Bool(a <= b),
                        BinOp::Gt => return SirExpr::Bool(a > b),
                        BinOp::Ge => return SirExpr::Bool(a >= b),
                        _ => {}
                    }
                }
                SirExpr::Binary {
                    op: *op,
                    lhs: Box::new(nl),
                    rhs: Box::new(nr),
                    lhs_iv: *lhs_iv,
                    rhs_iv: *rhs_iv,
                }
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                let nc = Self::specialize_expr_mod4(cond, iter_slot, lane_mod4);
                match nc {
                    SirExpr::Bool(true) => Self::specialize_expr_mod4(then_val, iter_slot, lane_mod4),
                    SirExpr::Bool(false) | SirExpr::Int(0) => {
                        Self::specialize_expr_mod4(else_val, iter_slot, lane_mod4)
                    }
                    SirExpr::Int(_) => Self::specialize_expr_mod4(then_val, iter_slot, lane_mod4),
                    other_c => SirExpr::Select {
                        cond: Box::new(other_c),
                        then_val: Box::new(Self::specialize_expr_mod4(then_val, iter_slot, lane_mod4)),
                        else_val: Box::new(Self::specialize_expr_mod4(else_val, iter_slot, lane_mod4)),
                    },
                }
            }
            SirExpr::Unary { op, expr: a } => SirExpr::Unary {
                op: *op,
                expr: Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
            },
            SirExpr::Popcnt(a) => {
                SirExpr::Popcnt(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Tzcnt(a) => {
                SirExpr::Tzcnt(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Lzcnt(a) => {
                SirExpr::Lzcnt(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Bswap(a) => {
                SirExpr::Bswap(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Blsr(a) => {
                SirExpr::Blsr(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Blsi(a) => {
                SirExpr::Blsi(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Abs(a) => {
                SirExpr::Abs(Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)))
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => SirExpr::Lea {
                base: base
                    .as_ref()
                    .map(|b| Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4))),
                index: Box::new(Self::specialize_expr_mod4(index, iter_slot, lane_mod4)),
                scale: *scale,
                disp: *disp,
            },
            SirExpr::AndNot(a, b) => SirExpr::AndNot(
                Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
                Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4)),
            ),
            SirExpr::Min(a, b) => SirExpr::Min(
                Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
                Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4)),
            ),
            SirExpr::Max(a, b) => SirExpr::Max(
                Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
                Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4)),
            ),
            SirExpr::Rotl(a, b) => SirExpr::Rotl(
                Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
                Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4)),
            ),
            SirExpr::Rotr(a, b) => SirExpr::Rotr(
                Box::new(Self::specialize_expr_mod4(a, iter_slot, lane_mod4)),
                Box::new(Self::specialize_expr_mod4(b, iter_slot, lane_mod4)),
            ),
            SirExpr::Index {
                base_slot,
                idx,
                elem_size,
            } => SirExpr::Index {
                base_slot: *base_slot,
                idx: Box::new(Self::specialize_expr_mod4(idx, iter_slot, lane_mod4)),
                elem_size: *elem_size,
            },
            other => other.clone(),
        }
    }

    fn specialize_stmts_mod4(stmts: &[SirStmt], iter_slot: usize, lane_mod4: i64) -> Vec<SirStmt> {
        let mut out = Vec::with_capacity(stmts.len());
        for s in stmts {
            match s {
                SirStmt::Let { slot, init } => out.push(SirStmt::Let {
                    slot: *slot,
                    init: Self::specialize_expr_mod4(init, iter_slot, lane_mod4),
                }),
                SirStmt::Assign { slot, val } => out.push(SirStmt::Assign {
                    slot: *slot,
                    val: Self::specialize_expr_mod4(val, iter_slot, lane_mod4),
                }),
                SirStmt::Expr(e) => out.push(SirStmt::Expr(Self::specialize_expr_mod4(
                    e, iter_slot, lane_mod4,
                ))),
                SirStmt::IndexAssign {
                    base_slot,
                    idx,
                    val,
                } => out.push(SirStmt::IndexAssign {
                    base_slot: *base_slot,
                    idx: Self::specialize_expr_mod4(idx, iter_slot, lane_mod4),
                    val: Self::specialize_expr_mod4(val, iter_slot, lane_mod4),
                }),
                SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val,
                } => out.push(SirStmt::FieldAssign {
                    base_slot: *base_slot,
                    offset_slots: *offset_slots,
                    val: Self::specialize_expr_mod4(val, iter_slot, lane_mod4),
                }),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    let nc = Self::specialize_expr_mod4(cond, iter_slot, lane_mod4);
                    match nc {
                        SirExpr::Bool(true) => {
                            out.extend(Self::specialize_stmts_mod4(then_body, iter_slot, lane_mod4));
                        }
                        SirExpr::Bool(false) | SirExpr::Int(0) => {
                            out.extend(Self::specialize_stmts_mod4(else_body, iter_slot, lane_mod4));
                        }
                        SirExpr::Int(_) => {
                            out.extend(Self::specialize_stmts_mod4(then_body, iter_slot, lane_mod4));
                        }
                        other_c => out.push(SirStmt::If {
                            cond: other_c,
                            then_body: Self::specialize_stmts_mod4(then_body, iter_slot, lane_mod4),
                            else_body: Self::specialize_stmts_mod4(else_body, iter_slot, lane_mod4),
                        }),
                    }
                }
                other => out.push(other.clone()),
            }
        }
        out
    }

    fn cmp_hw_regs(&mut self, lhs: HwReg, rhs: HwReg) {
        let (l_ext, l_low) = Self::hw_reg_enc(lhs);
        let (r_ext, r_low) = Self::hw_reg_enc(rhs);
        let rex = 0x48 | (r_ext << 2) | l_ext;
        let modrm = 0xC0 | (r_low << 3) | l_low;
        self.emit(&[rex, 0x39, modrm]); // cmp <lhs>, <rhs>
    }

    fn cmp_hw_imm32(&mut self, lhs: HwReg, imm: i32) {
        let (l_ext, l_low) = Self::hw_reg_enc(lhs);
        if (-128..=127).contains(&imm) {
            self.emit(&[0x48 | l_ext, 0x83, 0xF8 | l_low, imm as u8]);
        } else {
            self.emit(&[0x48 | l_ext, 0x81, 0xF8 | l_low]);
            self.emit(&imm.to_le_bytes());
        }
    }

    /// True if `e` never touches `r10` or `r11` (safe to hold intermediate subexpressions in `r10`/`r11`!)
    // A leaf may still PUSH scratch operands. With RSP == RBP those pushes
    // overwrite red-zone locals. Only prove the register-only straight-line
    // subset safe; all other leaves reserve their normal frame below locals.
    fn red_zone_scratch_safe(body: &[SirStmt]) -> bool {
        fn expr(e: &SirExpr, depth: usize) -> bool {
            match e {
                SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)
                | SirExpr::StrId(_) | SirExpr::Var(_) | SirExpr::FieldLoad { .. } => true,
                SirExpr::Unary { expr: e, .. } | SirExpr::Abs(e)
                | SirExpr::Popcnt(e) | SirExpr::Tzcnt(e) | SirExpr::Lzcnt(e)
                | SirExpr::Bswap(e) | SirExpr::Blsr(e) | SirExpr::Blsi(e) => expr(e, depth),
                SirExpr::Binary { lhs, rhs, .. } if depth < 2 =>
                    expr(lhs, depth + 1) && expr(rhs, depth + 1),
                _ => false,
            }
        }
        body.iter().all(|s| match s {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init) | SirStmt::Return(Some(init)) => expr(init, 0),
            SirStmt::Return(None) => true,
            _ => false,
        })
    }

    fn expr_preserves_r10_r11(e: &SirExpr) -> bool {
        match e {
            SirExpr::Int(_)
            | SirExpr::FloatBits(_)
            | SirExpr::Bool(_)
            | SirExpr::StrId(_)
            | SirExpr::Var(_)
            | SirExpr::FieldLoad { .. } => true,
            SirExpr::Index { idx, .. } => Self::expr_preserves_r10_r11(idx),
            SirExpr::SafeGetOr { idx, fallback, .. } => {
                Self::expr_preserves_r10_r11(idx) && Self::expr_preserves_r10_r11(fallback)
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a) => Self::expr_preserves_r10_r11(a),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => {
                Self::expr_preserves_r10_r11(lhs) && Self::expr_preserves_r10_r11(rhs)
            }
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().is_none_or(|b| Self::expr_preserves_r10_r11(b))
                    && Self::expr_preserves_r10_r11(index)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            }
            | SirExpr::Fma {
                a: cond,
                b: then_val,
                c: else_val,
            } => {
                Self::expr_preserves_r10_r11(cond)
                    && Self::expr_preserves_r10_r11(then_val)
                    && Self::expr_preserves_r10_r11(else_val)
            }
            _ => false,
        }
    }

    /// True if `e` never touches `r8` or `r9` (allowing magic multipliers to stay hoisted in `r8`/`r9`!)
    fn expr_preserves_r8_r9(e: &SirExpr) -> bool {
        match e {
            SirExpr::Int(_)
            | SirExpr::FloatBits(_)
            | SirExpr::Bool(_)
            | SirExpr::Var(_)
            | SirExpr::FieldLoad { .. } => true,
            SirExpr::Index { idx, .. } => Self::expr_preserves_r8_r9(idx),
            SirExpr::SafeGetOr { idx, fallback, .. } => {
                Self::expr_preserves_r8_r9(idx) && Self::expr_preserves_r8_r9(fallback)
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a) => Self::expr_preserves_r8_r9(a),
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                lhs_iv,
                ..
            } => {
                if *op == BinOp::Rem {
                    // Unsigned magic Rem (`lhs_iv.lo >= 0`, `rhs == Int(d)`, `d >= 2`) computes
                    // the remainder via `shr rdx` / `imul rdx, rcx` / `sub rax, rdx`, reading the
                    // loop-hoisted `r8`/`r9` multipliers only — it never writes `r8`/`r9`. BUT this
                    // only holds when the *unsigned* fast path is actually taken: a power-of-two `d`
                    // or a `d` with a 64-bit round-up magic. When `magic_unsigned_i64` returns `None`
                    // (e.g. `d=7`), the signed fallback writes `r8` (saves the dividend) and does NOT
                    // preserve `r8`/`r9` — so the guard must return `false` to keep hoisting sound.
                    if let SirExpr::Int(d) = rhs.as_ref() {
                        if *d >= 2
                            && lhs_iv.lo >= 0
                            && ((*d as u64).is_power_of_two() || crate::trust::magic_unsigned_i64(*d).is_some())
                        {
                            return Self::expr_preserves_r8_r9(lhs);
                        }
                    }
                    return false;
                }
                if *op == BinOp::Div {
                    // Unsigned magic or power-of-two div (`lhs_iv.lo >= 0`, `rhs == Int(d)`, `d >= 2`)
                    // reads the loop-hoisted `r8`/`r9` multipliers only — it never writes them. Same
                    // caveat as Rem: only the unsigned fast path preserves `r8`/`r9`; the signed fallback
                    // (when no 64-bit unsigned magic exists for `d`) writes `r8` and must not be hoisted.
                    if let SirExpr::Int(d) = rhs.as_ref() {
                        if *d >= 2
                            && lhs_iv.lo >= 0
                            && ((*d as u64).is_power_of_two() || crate::trust::magic_unsigned_i64(*d).is_some())
                        {
                            return Self::expr_preserves_r8_r9(lhs);
                        }
                    }
                    return false;
                }
                Self::expr_preserves_r8_r9(lhs) && Self::expr_preserves_r8_r9(rhs)
            }
            SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => {
                Self::expr_preserves_r8_r9(lhs) && Self::expr_preserves_r8_r9(rhs)
            }
            SirExpr::Clamp(a, b, c) => {
                Self::expr_preserves_r8_r9(a)
                    && Self::expr_preserves_r8_r9(b)
                    && Self::expr_preserves_r8_r9(c)
            }
            SirExpr::StdCall {
                func:
                    StdFn::WrappingAdd
                    | StdFn::WrappingMul
                    | StdFn::SaturatingAdd
                    | StdFn::SaturatingSub,
                args,
            } => args.iter().all(Self::expr_preserves_r8_r9),
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().is_none_or(|b| Self::expr_preserves_r8_r9(b))
                    && Self::expr_preserves_r8_r9(index)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            }
            | SirExpr::Fma {
                a: cond,
                b: then_val,
                c: else_val,
            } => {
                Self::expr_preserves_r8_r9(cond)
                    && Self::expr_preserves_r8_r9(then_val)
                    && Self::expr_preserves_r8_r9(else_val)
            }
            _ => false,
        }
    }

    fn stmts_preserve_r8_r9_and_straightline(stmts: &[SirStmt]) -> bool {
        stmts.iter().all(|s| match s {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init) => {
                !matches!(
                    init,
                    SirExpr::ArrayLit { .. }
                        | SirExpr::ArrayRepeat { .. }
                        | SirExpr::StructLit { .. }
                ) && Self::expr_preserves_r8_r9(init)
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                Self::expr_preserves_r8_r9(idx) && Self::expr_preserves_r8_r9(val)
            }
            SirStmt::FieldAssign { val, .. } => Self::expr_preserves_r8_r9(val),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                Self::expr_preserves_r8_r9(cond)
                    && Self::stmts_preserve_r8_r9_and_straightline(then_body)
                    && Self::stmts_preserve_r8_r9_and_straightline(else_body)
            }
            _ => false,
        })
    }

    fn is_trivial_scalar(&self, e: &SirExpr, func: &SirFunc) -> bool {
        match e {
            SirExpr::Int(_) | SirExpr::Bool(_) => true,
            SirExpr::Var(s) => !matches!(
                func.locals[*s].ty,
                Type::Str | Type::Ref(_) | Type::Slice { .. } | Type::Array(_, _) | Type::Struct(_)
            ),
            _ => false,
        }
    }

    // Eager Select may evaluate both arms and the condition. Keep this
    // deliberately narrower than `is_side_effect_free`: loads, calls, and
    // potentially trapping arithmetic use the branched form so an untaken
    // arm cannot become observable. This mirrors ssa_opt's trap-free-pure
    // predicate; SafeDiv is total and therefore remains eligible.
    fn expr_is_trap_free_select_operand(e: &SirExpr) -> bool {
        match e {
            SirExpr::Int(_)
            | SirExpr::FloatBits(_)
            | SirExpr::Bool(_)
            | SirExpr::StrId(_)
            | SirExpr::Var(_) => true,
            SirExpr::Unary { expr, .. }
            | SirExpr::Popcnt(expr)
            | SirExpr::Tzcnt(expr)
            | SirExpr::Lzcnt(expr)
            | SirExpr::Bswap(expr)
            | SirExpr::Blsr(expr)
            | SirExpr::Blsi(expr)
            | SirExpr::Abs(expr) => Self::expr_is_trap_free_select_operand(expr),
            SirExpr::Binary { op, lhs, rhs, .. } => {
                !matches!(op, BinOp::Div | BinOp::Rem)
                    && Self::expr_is_trap_free_select_operand(lhs)
                    && Self::expr_is_trap_free_select_operand(rhs)
            }
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().is_none_or(|b| Self::expr_is_trap_free_select_operand(b))
                    && Self::expr_is_trap_free_select_operand(index)
            }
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
                let (elem_size, _signed, is_f32) =
                    Self::array_elem_layout(&func.locals[*base_slot].ty);
                let base_disp = -self.slot_rbp_off[*base_slot];
                // 1. Constant index `arr[k] = val` -> 1-instruction `[rbp + disp32]` store!
                if let SirExpr::Int(k) = idx {
                    if *k >= 0 {
                        self.emit_expr(val, func, name_to_idx);
                        let disp = base_disp + (*k as i32) * i32::from(elem_size);
                        self.emit_store_rax_rbp_disp_typed(disp, elem_size, is_f32);
                        return;
                    }
                }
                // 2. Hardware-register index `arr[i] = val` -> 1-instruction SIB `[rbp + hw*S + disp32]` store (ZERO push/pop)!
                if let SirExpr::Var(idx_slot) = idx {
                    if let Some(hw) = self.slot_hw_reg[*idx_slot] {
                        self.emit_expr(val, func, name_to_idx);
                        let (idx_ext, idx_low3) = Self::hw_reg_enc(hw);
                        self.emit_store_rax_sib_rbp_typed(
                            idx_ext, idx_low3, elem_size, base_disp, is_f32,
                        );
                        return;
                    }
                }
                // 3. Scratch-register index when `val` preserves `r10`/`r11` -> ZERO stack push/pop!
                if self.scratch_depth == 0 && Self::expr_preserves_r10_r11(val) {
                    self.emit_expr(idx, func, name_to_idx);
                    self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax (idx)
                    self.scratch_depth += 1;
                    self.emit_expr(val, func, name_to_idx);
                    self.scratch_depth -= 1;
                    self.emit_store_rax_sib_rbp_typed(1, 2, elem_size, base_disp, is_f32); // r10 = (ext=1, low3=2)
                    return;
                }
                // 4. General fallback: push idx, eval val, pop rcx, 1-instruction SIB `[rbp + rcx*S + disp32]`!
                self.emit_expr(idx, func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(val, func, name_to_idx);
                self.code.push(0x59);
                self.emit_store_rax_sib_rbp_typed(0, 1, elem_size, base_disp, is_f32); // rcx = (ext=0, low3=1)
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
                let jz_else = self.emit_cond_jump_false(cond, func, name_to_idx);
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
                let prev_r8 = self.hoisted_magic_r8;
                let prev_r9 = self.hoisted_magic_r9;
                if Self::expr_preserves_r8_r9(cond)
                    && Self::stmts_preserve_r8_r9_and_straightline(body)
                {
                    let r8_free = prev_r8.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R8));
                    let r9_free = prev_r9.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R9));
                    if r8_free || r9_free {
                        let cands = crate::lir_x86_64::collect_loop_hoistable_imm64(body);
                        let mut it = cands
                            .into_iter()
                            .filter(|v| Some(*v) != prev_r8 && Some(*v) != prev_r9);
                        if r8_free {
                            if let Some(m0) = it.next() {
                                self.hoisted_magic_r8 = Some(m0);
                                self.emit(&[0x49, 0xB8]); // movabs r8, m0
                                self.emit(&(m0 as u64).to_le_bytes());
                            }
                        }
                        if r9_free {
                            if let Some(m1) = it.next() {
                                self.hoisted_magic_r9 = Some(m1);
                                self.emit(&[0x49, 0xB9]); // movabs r9, m1
                                self.emit(&(m1 as u64).to_le_bytes());
                            }
                        }
                    }
                }
                let head_pos = self.code.len();
                self.loop_stack.push(LoopLabels {
                    pushed_end: false,
                    break_patches: Vec::new(),
                    continue_target: Some(head_pos),
                    continue_patches: Vec::new(),
                });
                let jz_exit = self.emit_cond_jump_false(cond, func, name_to_idx);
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
                self.hoisted_magic_r8 = prev_r8;
                self.hoisted_magic_r9 = prev_r9;
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                if *is_parallel && self.target == TargetOs::LinuxX86_64 {
                    self.emit_fork_par_for(
                        *iter_slot,
                        start,
                        end,
                        body,
                        func,
                        name_to_idx,
                    );
                    return;
                }
                // Evaluate `start` -> iter_slot
                self.emit_expr(start, func, name_to_idx);
                self.store_rax_slot(*iter_slot);

                let imm32_end = match end {
                    SirExpr::Int(v) if (*v >= i64::from(i32::MIN) && *v <= i64::from(i32::MAX)) => {
                        Some(*v as i32)
                    }
                    _ => None,
                };
                // Check if `end` is an unmutated `Var(end_slot)` in a callee-saved hardware register!
                let reg_end_slot = match end {
                    SirExpr::Var(es)
                        if *es != *iter_slot
                            && self.slot_hw_reg[*es].is_some()
                            && !Self::stmts_write_slot(body, *es) =>
                    {
                        Some((*es, self.slot_hw_reg[*es].unwrap()))
                    }
                    _ => None,
                };

                let straightline_leaf = Self::stmts_preserve_r8_r9_and_straightline(body);
                let prev_r8 = self.hoisted_magic_r8;
                let prev_r9 = self.hoisted_magic_r9;
                if straightline_leaf {
                    let r8_free = prev_r8.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R8));
                    let r9_free = prev_r9.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R9));
                    if r8_free || r9_free {
                        let cands = crate::lir_x86_64::collect_loop_hoistable_imm64(body);
                        let mut it = cands
                            .into_iter()
                            .filter(|v| Some(*v) != prev_r8 && Some(*v) != prev_r9);
                        if r8_free {
                            if let Some(m0) = it.next() {
                                self.hoisted_magic_r8 = Some(m0);
                                self.emit(&[0x49, 0xB8]); // movabs r8, m0
                                self.emit(&(m0 as u64).to_le_bytes());
                            }
                        }
                        if r9_free {
                            if let Some(m1) = it.next() {
                                self.hoisted_magic_r9 = Some(m1);
                                self.emit(&[0x49, 0xB9]); // movabs r9, m1
                                self.emit(&(m1 as u64).to_le_bytes());
                            }
                        }
                    }
                }

                // Super-Fast Path: 4x Modulo-Specialized Unrolling when loop tests `i & 1` or `i & 3`!
                // Statically eliminates 100% of periodic `(i & 3) == 0` branches across all 4 lanes!
                let const_start = match start {
                    SirExpr::Int(sv) if *sv > i64::MIN + 8 => Some(*sv),
                    _ => None,
                };
                let want_unroll4 = straightline_leaf
                    && body.len() <= 8
                    && const_start.is_some()
                    && self.slot_hw_reg[*iter_slot].is_some()
                    && !Self::stmts_write_slot(body, *iter_slot)
                    && Self::stmts_have_mod4_test(body, *iter_slot)
                    && (imm32_end.is_some_and(|imm| imm > i32::MIN + 4)
                        || reg_end_slot.is_some_and(|(es, _)| !Self::stmts_read_slot(body, es)));

                // Fast Path: 2x Scalar Unrolled Bottom-Tested Register Loop!
                let can_unroll2_imm = straightline_leaf
                    && body.len() <= 10
                    && self.slot_hw_reg[*iter_slot].is_some()
                    && imm32_end.is_some_and(|imm| imm > i32::MIN);
                let can_unroll2_reg = straightline_leaf
                    && body.len() <= 10
                    && self.slot_hw_reg[*iter_slot].is_some()
                    && reg_end_slot.is_some_and(|(es, _)| !Self::stmts_read_slot(body, es));

                if want_unroll4 {
                    let iter_hw = self.slot_hw_reg[*iter_slot].unwrap();
                    let sv = const_start.unwrap();
                    // 1. Entry guard: `if iter >= end { goto exit; }`
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge exit_pos
                    let jge_exit = self.code.len();
                    self.emit(&[0, 0, 0, 0]);

                    // 2. Prepare `end - 3` bound for 4x unrolled loop (`iter < end - 3`)
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm - 3);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.sub_hw_imm8(end_hw, 3); // end_hw = end - 3 (safe: end > sv > MIN + 8)
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge rem_pos
                    let jge_rem = self.code.len();
                    self.emit(&[0, 0, 0, 0]);

                    while self.code.len() & 15 != 0 {
                        self.code.push(0x90);
                    }
                    let unroll4_top = self.code.len();
                    for lane in 0..4i64 {
                        let lane_mod4 = (sv.rem_euclid(4) + lane) & 3;
                        let spec_body = Self::specialize_stmts_mod4(body, *iter_slot, lane_mod4);
                        for s in &spec_body {
                            self.emit_stmt(s, func, name_to_idx);
                        }
                        self.inc_hw_reg(iter_hw);
                    }
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm - 3);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8C]); // jl unroll4_top
                    let jl_unroll4 = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    self.patch_rel32(jl_unroll4, unroll4_top);

                    // 3. Remainder loop (0..3 iterations)
                    let rem_pos = self.code.len();
                    self.patch_rel32(jge_rem, rem_pos);
                    if let Some((_, end_hw)) = reg_end_slot {
                        self.add_hw_imm8(end_hw, 3); // restore exact original `end`!
                        self.cmp_hw_regs(iter_hw, end_hw);
                    } else if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge exit_pos
                    let jge_rem_done = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    let rem_loop_top = self.code.len();
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    self.inc_hw_reg(iter_hw);
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8C]); // jl rem_loop_top
                    let jl_rem = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    self.patch_rel32(jl_rem, rem_loop_top);

                    let exit_pos = self.code.len();
                    self.patch_rel32(jge_exit, exit_pos);
                    self.patch_rel32(jge_rem_done, exit_pos);
                    self.hoisted_magic_r8 = prev_r8;
                    self.hoisted_magic_r9 = prev_r9;
                } else if can_unroll2_imm || can_unroll2_reg {
                    let iter_hw = self.slot_hw_reg[*iter_slot].unwrap();
                    // 1. Entry guard: `if iter >= end { goto exit; }`
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge exit_pos
                    let jge_exit = self.code.len();
                    self.emit(&[0, 0, 0, 0]);

                    // 2. Prepare `end - 1` bound for 2x unrolled loop (`iter < end - 1`)
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm - 1);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.dec_hw_reg(end_hw); // end_hw = end - 1 (safe: end > iter >= i64::MIN)
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge rem_pos
                    let jge_rem = self.code.len();
                    self.emit(&[0, 0, 0, 0]);

                    // Align hot 2x inner loop head to 16 bytes for Zen+/Skylake uop-cache!
                    while self.code.len() & 15 != 0 {
                        self.code.push(0x90);
                    }
                    let unroll_top = self.code.len();
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    self.inc_hw_reg(iter_hw);
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    self.inc_hw_reg(iter_hw);
                    if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm - 1);
                    } else if let Some((_, end_hw)) = reg_end_slot {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    }
                    self.emit(&[0x0F, 0x8C]); // jl unroll_top
                    let jl_unroll = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    self.patch_rel32(jl_unroll, unroll_top);

                    // 3. Remainder epilogue (0 or 1 iteration)
                    let rem_pos = self.code.len();
                    self.patch_rel32(jge_rem, rem_pos);
                    if let Some((_, end_hw)) = reg_end_slot {
                        self.inc_hw_reg(end_hw); // restore exact original `end`!
                        self.cmp_hw_regs(iter_hw, end_hw);
                    } else if let Some(imm) = imm32_end {
                        self.cmp_hw_imm32(iter_hw, imm);
                    }
                    self.emit(&[0x0F, 0x8D]); // jge exit_after_rem
                    let jge_after_rem = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }
                    self.inc_hw_reg(iter_hw);

                    let exit_pos = self.code.len();
                    self.patch_rel32(jge_exit, exit_pos);
                    self.patch_rel32(jge_after_rem, exit_pos);
                    self.hoisted_magic_r8 = prev_r8;
                    self.hoisted_magic_r9 = prev_r9;
                } else {
                    let pushed_end = imm32_end.is_none() && reg_end_slot.is_none();
                    if pushed_end {
                        self.emit_expr(end, func, name_to_idx);
                        self.emit(&[0x50, 0x50]); // push rax twice (keeps 16-byte stack alignment!)
                    }

                    // Rotated bottom-tested loop: 1 entry guard + 1 macro-fused `cmp + jl` backedge!
                    if let (Some(iter_hw), Some(imm)) = (self.slot_hw_reg[*iter_slot], imm32_end) {
                        self.cmp_hw_imm32(iter_hw, imm);
                    } else if let (Some(iter_hw), Some((_, end_hw))) =
                        (self.slot_hw_reg[*iter_slot], reg_end_slot)
                    {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    } else {
                        self.load_rax_slot(*iter_slot);
                        if let Some(imm) = imm32_end {
                            if (-128..=127).contains(&imm) {
                                self.emit(&[0x48, 0x83, 0xF8, imm as u8]);
                            } else {
                                self.emit(&[0x48, 0x3D]);
                                self.emit(&imm.to_le_bytes());
                            }
                        } else if let Some((es, _)) = reg_end_slot {
                            self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                            self.load_rax_slot(es);
                            self.emit(&[0x48, 0x39, 0xC1]); // cmp rcx, rax
                        } else {
                            self.emit(&[0x48, 0x3B, 0x04, 0x24]); // cmp rax, [rsp]
                        }
                    }
                    self.emit(&[0x0F, 0x8D]); // jge exit_pos
                    let jge_exit = self.code.len();
                    self.emit(&[0, 0, 0, 0]);

                    let body_top = self.code.len();
                    self.loop_stack.push(LoopLabels {
                        pushed_end,
                        break_patches: Vec::new(),
                        continue_target: None,
                        continue_patches: Vec::new(),
                    });

                    for s in body {
                        self.emit_stmt(s, func, name_to_idx);
                    }

                    let step_pos = self.code.len();
                    self.inc_slot(*iter_slot);

                    if let (Some(iter_hw), Some(imm)) = (self.slot_hw_reg[*iter_slot], imm32_end) {
                        self.cmp_hw_imm32(iter_hw, imm);
                    } else if let (Some(iter_hw), Some((_, end_hw))) =
                        (self.slot_hw_reg[*iter_slot], reg_end_slot)
                    {
                        self.cmp_hw_regs(iter_hw, end_hw);
                    } else {
                        self.load_rax_slot(*iter_slot);
                        if let Some(imm) = imm32_end {
                            if (-128..=127).contains(&imm) {
                                self.emit(&[0x48, 0x83, 0xF8, imm as u8]);
                            } else {
                                self.emit(&[0x48, 0x3D]);
                                self.emit(&imm.to_le_bytes());
                            }
                        } else if let Some((es, _)) = reg_end_slot {
                            self.emit(&[0x48, 0x89, 0xC1]);
                            self.load_rax_slot(es);
                            self.emit(&[0x48, 0x39, 0xC1]);
                        } else {
                            self.emit(&[0x48, 0x3B, 0x04, 0x24]);
                        }
                    }
                    self.emit(&[0x0F, 0x8C]); // jl body_top
                    let jl_back = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    self.patch_rel32(jl_back, body_top);

                    let exit_pos = self.code.len();
                    self.patch_rel32(jge_exit, exit_pos);
                    let labels = self.loop_stack.pop().unwrap();
                    for cp in labels.continue_patches {
                        self.patch_rel32(cp, step_pos);
                    }
                    for bp in labels.break_patches {
                        self.patch_rel32(bp, exit_pos);
                    }
                    if pushed_end {
                        self.emit(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
                    }
                    self.hoisted_magic_r8 = prev_r8;
                    self.hoisted_magic_r9 = prev_r9;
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
                let parameter_abi=self.parameter_abi[&func.name].clone();
                for (a,&shape) in args.iter().zip(&parameter_abi) {self.emit_push_argument(a,shape,func,name_to_idx);}
                for ((_,_,pslot),shape) in func.params.iter().zip(parameter_abi).rev() {
                    if shape.words()>1||matches!(shape,crate::sir_physical_abi::Class::Aggregate {..}) {
                        for word in 0..shape.words(){self.code.push(0x58);self.emit_store_rax_rbp(self.slot_rbp_off[*pslot]-word as i32*8);}
                    }else{self.code.push(0x58);self.store_rax_slot(*pslot);}
                }
                self.emit_unwind_loop_bounds();
                let jmp_tail = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_tail, self.tail_entry_pos);
            }
            SirStmt::CfgGraph { entry, blocks } => {
                if blocks.is_empty() {
                    return;
                }
                let prev_r8 = self.hoisted_magic_r8;
                let prev_r9 = self.hoisted_magic_r9;
                let cfg_preserves_r8_r9 = blocks.iter().all(|b| {
                    Self::stmts_preserve_r8_r9_and_straightline(&b.stmts)
                        && match &b.term {
                            SirCfgTerm::Branch { cond, .. } => Self::expr_preserves_r8_r9(cond),
                            SirCfgTerm::Return(Some(e)) => Self::expr_preserves_r8_r9(e),
                            _ => true,
                        }
                });
                if cfg_preserves_r8_r9 {
                    let r8_free = prev_r8.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R8));
                    let r9_free = prev_r9.is_none()
                        && !self.slot_hw_reg.iter().any(|r| *r == Some(HwReg::R9));
                    if r8_free || r9_free {
                        let cands = crate::lir_x86_64::collect_loop_hoistable_imm64(
                            std::slice::from_ref(stmt),
                        );
                        let mut it = cands
                            .into_iter()
                            .filter(|v| Some(*v) != prev_r8 && Some(*v) != prev_r9);
                        if r8_free {
                            if let Some(m0) = it.next() {
                                self.hoisted_magic_r8 = Some(m0);
                                self.emit(&[0x49, 0xB8]);
                                self.emit(&(m0 as u64).to_le_bytes());
                            }
                        }
                        if r9_free {
                            if let Some(m1) = it.next() {
                                self.hoisted_magic_r9 = Some(m1);
                                self.emit(&[0x49, 0xB9]);
                                self.emit(&(m1 as u64).to_le_bytes());
                            }
                        }
                    }
                }

                // Identify loop-header blocks (targets of backward edges `src >= dst`) for 16B DSB alignment
                let n_blocks = blocks.len();
                let mut is_backedge_target = vec![false; n_blocks];
                for (i, b) in blocks.iter().enumerate() {
                    match &b.term {
                        SirCfgTerm::Jump(dst) if *dst <= i && *dst < n_blocks => {
                            is_backedge_target[*dst] = true;
                        }
                        SirCfgTerm::Branch {
                            then_bb, else_bb, ..
                        } => {
                            if *then_bb <= i && *then_bb < n_blocks {
                                is_backedge_target[*then_bb] = true;
                            }
                            if *else_bb <= i && *else_bb < n_blocks {
                                is_backedge_target[*else_bb] = true;
                            }
                        }
                        _ => {}
                    }
                }

                let mut bb_offsets = vec![0usize; n_blocks];
                let mut bb_patches: Vec<(usize, usize)> = Vec::new();
                let mut exit_patches: Vec<usize> = Vec::new();

                if *entry != 0 && *entry < n_blocks {
                    let p = self.emit_jmp_placeholder();
                    bb_patches.push((p, *entry));
                }

                for (idx, b) in blocks.iter().enumerate() {
                    if is_backedge_target[idx] {
                        let pad = (16 - (self.code.len() & 15)) & 15;
                        if pad > 0 && pad <= 7 {
                            for _ in 0..pad {
                                self.code.push(0x90);
                            }
                        }
                    }
                    bb_offsets[idx] = self.code.len();
                    for st in &b.stmts {
                        self.emit_stmt(st, func, name_to_idx);
                    }
                    match &b.term {
                        SirCfgTerm::Jump(dst) => {
                            if *dst != idx + 1 {
                                let p = self.emit_jmp_placeholder();
                                bb_patches.push((p, *dst));
                            }
                        }
                        SirCfgTerm::Branch {
                            cond,
                            then_bb,
                            else_bb,
                        } => {
                            if *else_bb == idx + 1 {
                                let p_then = self.emit_cond_jump_true(cond, func, name_to_idx);
                                bb_patches.push((p_then, *then_bb));
                            } else if *then_bb == idx + 1 {
                                let p_else = self.emit_cond_jump_false(cond, func, name_to_idx);
                                bb_patches.push((p_else, *else_bb));
                            } else {
                                let p_else = self.emit_cond_jump_false(cond, func, name_to_idx);
                                bb_patches.push((p_else, *else_bb));
                                let p_then = self.emit_jmp_placeholder();
                                bb_patches.push((p_then, *then_bb));
                            }
                        }
                        SirCfgTerm::Return(opt_e) => {
                            if let Some(e) = opt_e {
                                self.emit_expr(e, func, name_to_idx);
                            } else {
                                self.emit(&[0x31, 0xC0]);
                            }
                            self.emit_epilogue();
                        }
                        SirCfgTerm::ExitCfg => {
                            if idx + 1 != n_blocks {
                                let p = self.emit_jmp_placeholder();
                                exit_patches.push(p);
                            }
                        }
                    }
                }

                let cfg_exit_pos = self.code.len();
                for (patch_pos, dst_bb) in bb_patches {
                    let target_pos = bb_offsets
                        .get(dst_bb)
                        .copied()
                        .unwrap_or(cfg_exit_pos);
                    self.patch_rel32(patch_pos, target_pos);
                }
                for patch_pos in exit_patches {
                    self.patch_rel32(patch_pos, cfg_exit_pos);
                }

                self.hoisted_magic_r8 = prev_r8;
                self.hoisted_magic_r9 = prev_r9;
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

    fn expr_reads_slot(e: &SirExpr, target: usize) -> bool {
        match e {
            SirExpr::Var(s) => *s == target,
            SirExpr::Await { future_slot } => *future_slot == target,
            SirExpr::Index { base_slot, idx, .. } => {
                *base_slot == target || Self::expr_reads_slot(idx, target)
            }
            SirExpr::SafeGetOr {
                base_slot,
                idx,
                fallback,
                ..
            } => {
                *base_slot == target
                    || Self::expr_reads_slot(idx, target)
                    || Self::expr_reads_slot(fallback, target)
            }
            SirExpr::FieldLoad { base_slot, .. } => *base_slot == target,
            SirExpr::RuntimeDivMagic {
                dividend,
                divisor,
                mul_slot,
                shift_slot,
            } => {
                *mul_slot == target
                    || *shift_slot == target
                    || Self::expr_reads_slot(dividend, target)
                    || Self::expr_reads_slot(divisor, target)
            }
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a)
            | SirExpr::ClosedFormSquareSum { end: a }
            | SirExpr::ClosedFormXorZeroToN { end: a } => Self::expr_reads_slot(a, target),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs)
            | SirExpr::ClosedFormLinearSum {
                start: lhs,
                end: rhs,
                ..
            } => Self::expr_reads_slot(lhs, target) || Self::expr_reads_slot(rhs, target),
            SirExpr::Lea { base, index, .. } => {
                base.as_ref()
                    .is_some_and(|b| Self::expr_reads_slot(b, target))
                    || Self::expr_reads_slot(index, target)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            }
            | SirExpr::Fma {
                a: cond,
                b: then_val,
                c: else_val,
            }
            | SirExpr::Clamp(cond, then_val, else_val) => {
                Self::expr_reads_slot(cond, target)
                    || Self::expr_reads_slot(then_val, target)
                    || Self::expr_reads_slot(else_val, target)
            }
            SirExpr::ParReduce {
                iter_slot,
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                *iter_slot == target
                    || Self::expr_reads_slot(start, target)
                    || Self::expr_reads_slot(end, target)
                    || Self::expr_reads_slot(init, target)
                    || Self::expr_reads_slot(body_expr, target)
            }
            SirExpr::ArrayRepeat { val, .. } => Self::expr_reads_slot(val, target),
            SirExpr::ArrayLit { elems, .. }
            | SirExpr::StructLit { fields: elems, .. }
            | SirExpr::Call { args: elems, .. }
            | SirExpr::StdCall { args: elems, .. } => {
                elems.iter().any(|x| Self::expr_reads_slot(x, target))
            }
            SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => false,
        }
    }

    fn stmts_read_slot(stmts: &[SirStmt], target: usize) -> bool {
        stmts.iter().any(|s| match s {
            SirStmt::Let { init: e, .. } | SirStmt::Assign { val: e, .. } | SirStmt::Expr(e) => {
                Self::expr_reads_slot(e, target)
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
                ..
            } => {
                *base_slot == target
                    || Self::expr_reads_slot(idx, target)
                    || Self::expr_reads_slot(val, target)
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                *base_slot == target || Self::expr_reads_slot(val, target)
            }
            SirStmt::Prefetch { base_slot, idx } => {
                *base_slot == target || Self::expr_reads_slot(idx, target)
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                Self::expr_reads_slot(cond, target)
                    || Self::stmts_read_slot(then_body, target)
                    || Self::stmts_read_slot(else_body, target)
            }
            SirStmt::While { cond, body } => {
                Self::expr_reads_slot(cond, target) || Self::stmts_read_slot(body, target)
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                Self::expr_reads_slot(start, target)
                    || Self::expr_reads_slot(end, target)
                    || Self::stmts_read_slot(body, target)
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                Self::expr_reads_slot(scrut, target)
                    || cases.iter().any(|(_, b)| Self::stmts_read_slot(b, target))
                    || Self::stmts_read_slot(default_body, target)
            }
            SirStmt::SimdVecLoop {
                kind, src_a, src_b, ..
            } => {
                *src_a == target
                    || src_b.is_some_and(|b| b == target)
                    || kind.dyn_len_slot().is_some_and(|l| l == target)
            }
            SirStmt::TailCallSelf { args } => args.iter().any(|a| Self::expr_reads_slot(a, target)),
            SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
                Self::stmts_read_slot(&b.stmts, target)
                    || match &b.term {
                        SirCfgTerm::Branch { cond, .. } => Self::expr_reads_slot(cond, target),
                        SirCfgTerm::Return(Some(e)) => Self::expr_reads_slot(e, target),
                        _ => false,
                    }
            }),
            SirStmt::Return(opt) => opt.as_ref().is_some_and(|e| Self::expr_reads_slot(e, target)),
            SirStmt::Break | SirStmt::Continue => false,
        })
    }

    fn stmts_write_slot(stmts: &[SirStmt], target: usize) -> bool {
        stmts.iter().any(|s| match s {
            SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => *slot == target,
            SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
                *base_slot == target
            }
            SirStmt::SimdVecLoop { dst_slot, .. } => *dst_slot == target,
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => Self::stmts_write_slot(then_body, target) || Self::stmts_write_slot(else_body, target),
            SirStmt::While { body, .. } => Self::stmts_write_slot(body, target),
            SirStmt::ForRange {
                iter_slot, body, ..
            } => *iter_slot == target || Self::stmts_write_slot(body, target),
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                cases.iter().any(|(_, b)| Self::stmts_write_slot(b, target))
                    || Self::stmts_write_slot(default_body, target)
            }
            SirStmt::CfgGraph { blocks, .. } => blocks
                .iter()
                .any(|b| Self::stmts_write_slot(&b.stmts, target)),
            _ => false,
        })
    }

    fn try_emit_cheap_into_rcx(&mut self, e: &SirExpr, func: &SirFunc) -> bool {
        if self.is_trivial_scalar(e, func) {
            self.emit_trivial_into_rcx(e);
            return true;
        }
        if let SirExpr::Binary {
            op: BinOp::BitAnd,
            lhs,
            rhs,
            ..
        } = e
        {
            if let (SirExpr::Var(s), SirExpr::Int(mask)) = (lhs.as_ref(), rhs.as_ref()) {
                if let Some(hw) = self.slot_hw_reg[*s] {
                    let (ext, low3) = Self::hw_reg_enc(hw);
                    if *mask == 0xFF {
                        if ext == 1 {
                            self.emit(&[0x41, 0x0F, 0xB6, 0xC8 | low3]); // movzx ecx, r12b..r15b
                        } else {
                            self.emit(&[0x0F, 0xB6, 0xC8 | low3]); // movzx ecx, bl
                        }
                        return true;
                    }
                    if *mask == 0xFFFF {
                        if ext == 1 {
                            self.emit(&[0x41, 0x0F, 0xB7, 0xC8 | low3]); // movzx ecx, r12w..r15w
                        } else {
                            self.emit(&[0x0F, 0xB7, 0xC8 | low3]); // movzx ecx, bx
                        }
                        return true;
                    }
                }
            }
        }
        if let SirExpr::Popcnt(inner) = e {
            if self.cpu.popcnt {
                if let SirExpr::Var(s) = inner.as_ref() {
                    if let Some(hw) = self.slot_hw_reg[*s] {
                        let (ext, low3) = Self::hw_reg_enc(hw);
                        self.emit(&[0xF3, 0x48 | ext, 0x0F, 0xB8, 0xC8 | low3]); // popcnt rcx, <hw>
                        return true;
                    }
                }
            }
        }
        false
    }

    fn emit_accum_rhs_into_hw(
        &mut self,
        hw: HwReg,
        slot: usize,
        rhs: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        if let SirExpr::Binary {
            op: BinOp::Add,
            lhs: a,
            rhs: b,
            ..
        } = rhs
        {
            if !Self::expr_reads_slot(a, slot) && !Self::expr_reads_slot(b, slot) {
                // Keep accumulator recurrence at 1-cycle latency (`add rax, rcx; add <hw>, rax`)
                // instead of two serial `add <hw>, rax` writes when one operand loads directly into `rcx`!
                if matches!(
                    b.as_ref(),
                    SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: _,
                        rhs: _,
                        ..
                    } | SirExpr::Popcnt(_)
                        | SirExpr::Var(_)
                        | SirExpr::Int(_)
                        | SirExpr::Bool(_)
                ) {
                    let snap = self.code.len();
                    self.emit_expr(a, func, name_to_idx);
                    if self.try_emit_cheap_into_rcx(b, func) {
                        self.emit(&[0x48, 0x01, 0xC8]); // add rax, rcx (off critical `hw` chain!)
                        self.add_hw_reg_rax(hw); // single 1-cycle update to `hw`!
                        return;
                    }
                    self.code.truncate(snap);
                }
                self.emit_accum_rhs_into_hw(hw, slot, a, func, name_to_idx);
                self.emit_accum_rhs_into_hw(hw, slot, b, func, name_to_idx);
                return;
            }
        }
        self.emit_expr(rhs, func, name_to_idx);
        self.add_hw_reg_rax(hw);
    }

    fn expr_has_mul_div_rem(e: &SirExpr) -> bool {
        match e {
            SirExpr::Binary { op, lhs, rhs, .. } => {
                if matches!(op, BinOp::Mul | BinOp::Div | BinOp::SafeDiv | BinOp::Rem) {
                    // Shift-eligible pow2 div is cheap, non-pow2 div/mul uses multiplier port!
                    if *op == BinOp::Div {
                        if let SirExpr::Int(d) = rhs.as_ref() {
                            if *d >= 2 && (*d as u64).is_power_of_two() {
                                return Self::expr_has_mul_div_rem(lhs);
                            }
                        }
                    }
                    return true;
                }
                Self::expr_has_mul_div_rem(lhs) || Self::expr_has_mul_div_rem(rhs)
            }
            SirExpr::RuntimeDivMagic { .. } => true,
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a)
            | SirExpr::Index { idx: a, .. } => Self::expr_has_mul_div_rem(a),
            SirExpr::Rotl(a, b)
            | SirExpr::Rotr(a, b)
            | SirExpr::AndNot(a, b)
            | SirExpr::Min(a, b)
            | SirExpr::Max(a, b) => Self::expr_has_mul_div_rem(a) || Self::expr_has_mul_div_rem(b),
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().is_some_and(|b| Self::expr_has_mul_div_rem(b))
                    || Self::expr_has_mul_div_rem(index)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                Self::expr_has_mul_div_rem(cond)
                    || Self::expr_has_mul_div_rem(then_val)
                    || Self::expr_has_mul_div_rem(else_val)
            }
            _ => false,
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
        // Fast-path dedicated XMM floating-point slot (`xmm6..xmm13` — ZERO GPR `movq`, ZERO stack ops!)
        if let Some(xr) = self.slot_xmm_reg[slot] {
            if let SirExpr::FloatBin {
                op: op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div),
                lhs,
                rhs,
                ..
            } = expr
            {
                if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot)
                    && !Self::expr_reads_slot(rhs, slot)
                {
                    self.emit_float_into_xmm(rhs, 0, func, name_to_idx);
                    let op_byte = match op {
                        BinOp::Add => 0x58,
                        BinOp::Sub => 0x5C,
                        BinOp::Mul => 0x59,
                        _ => 0x5E,
                    };
                    self.emit_sse_sd_rr(op_byte, xr, 0);
                    return;
                }
            }
            if let SirExpr::Fma { a, b, c } = expr {
                if self.cpu.fma
                    && matches!(c.as_ref(), SirExpr::Var(s) if *s == slot)
                    && !Self::expr_reads_slot(a, slot)
                    && !Self::expr_reads_slot(b, slot)
                    && !Self::expr_has_any_call(b)
                {
                    self.emit_float_into_xmm(a, 0, func, name_to_idx);
                    self.emit_float_into_xmm(b, 1, func, name_to_idx);
                    // `vfmadd231sd xmm_xr, xmm0, xmm1` (`xr = xr + xmm0 * xmm1`)
                    let vex1 = if xr >= 8 { 0x62 } else { 0xE2 };
                    self.emit(&[0xC4, vex1, 0xF9, 0xB9, 0xC1 | ((xr & 7) << 3)]);
                    return;
                }
            }
            self.emit_float_into_xmm(expr, 0, func, name_to_idx);
            self.emit_movsd_xmm_xmm(xr, 0);
            return;
        }
        // Fast-path in-place register accumulation (`acc = acc + rhs` -> `emit(rhs); add <hw_reg>, rax`)!
        if let Some(hw) = self.slot_hw_reg[slot] {
            let full_64_slot = matches!(
                func.locals[slot].ty,
                Type::Int(_) | Type::Bool | Type::Enum(_)
            );
            if full_64_slot {
                let (ext, low3) = Self::hw_reg_enc(hw);
                if let SirExpr::Int(v) = expr {
                    if *v == 0 {
                        if ext == 1 {
                            self.emit(&[0x45, 0x31, 0xC0 | (low3 << 3) | low3]); // xor r8d..r15d, r8d..r15d
                        } else {
                            self.emit(&[0x31, 0xC0 | (low3 << 3) | low3]); // xor ebx/esi/edi, ...
                        }
                    } else if *v > 0 && *v <= i64::from(i32::MAX) {
                        if ext == 1 {
                            self.emit(&[0x41, 0xB8 | low3]);
                        } else {
                            self.code.push(0xB8 | low3);
                        }
                        self.emit(&(*v as u32).to_le_bytes()); // mov r32, imm32 (zero-extends to 64b!)
                    } else {
                        self.emit(&[0x48 | ext, 0xB8 | low3]); // movabs r64, imm64
                        self.emit(&v.to_le_bytes());
                    }
                    return;
                }
                if let SirExpr::Bool(b) = expr {
                    if !*b {
                        if ext == 1 {
                            self.emit(&[0x45, 0x31, 0xC0 | (low3 << 3) | low3]);
                        } else {
                            self.emit(&[0x31, 0xC0 | (low3 << 3) | low3]);
                        }
                    } else {
                        if ext == 1 {
                            self.emit(&[0x41, 0xB8 | low3, 1, 0, 0, 0]);
                        } else {
                            self.emit(&[0xB8 | low3, 1, 0, 0, 0]);
                        }
                    }
                    return;
                }
                if let SirExpr::Var(src_slot) = expr {
                    if let Some(src_hw) = self.slot_hw_reg[*src_slot] {
                        if src_hw != hw {
                            let (src_ext, src_low3) = Self::hw_reg_enc(src_hw);
                            self.emit(&[
                                0x48 | (src_ext << 2) | ext,
                                0x89,
                                0xC0 | (src_low3 << 3) | low3,
                            ]); // mov dst_hw, src_hw
                        }
                        return;
                    }
                }
                if let SirExpr::StdCall {
                    func: StdFn::WrappingAdd,
                    args,
                } = expr
                {
                    if args.len() == 2
                        && matches!(&args[0], SirExpr::Var(s) if *s == slot)
                        && (!Self::expr_has_any_call(&args[1])
                            || matches!(
                                hw,
                                HwReg::Rbx | HwReg::R12 | HwReg::R13 | HwReg::R14 | HwReg::R15
                            ))
                    {
                        if let SirExpr::Int(imm) = &args[1] {
                            if (-128..=127).contains(imm) {
                                self.emit(&[0x48 | ext, 0x83, 0xC0 | low3, *imm as u8]);
                            } else if let Ok(imm32) = i32::try_from(*imm) {
                                self.emit(&[0x48 | ext, 0x81, 0xC0 | low3]);
                                self.emit(&imm32.to_le_bytes());
                            } else if self.hoisted_magic_r8 == Some(*imm) {
                                self.emit(&[0x4C | ext, 0x01, 0xC0 | low3]); // add <hw>, r8
                            } else if self.hoisted_magic_r9 == Some(*imm) {
                                self.emit(&[0x4C | ext, 0x01, 0xC8 | low3]); // add <hw>, r9
                            } else {
                                self.emit(&[0x48, 0xB9]); // movabs rcx, imm64
                                self.emit(&imm.to_le_bytes());
                                self.emit(&[0x48 | ext, 0x01, 0xC8 | low3]); // add <hw>, rcx
                            }
                        } else if let SirExpr::Var(rhs_s) = &args[1] {
                            if let Some(rhs_hw) = self.slot_hw_reg[*rhs_s] {
                                let (src_ext, src_low3) = Self::hw_reg_enc(rhs_hw);
                                self.emit(&[
                                    0x48 | (src_ext << 2) | ext,
                                    0x01,
                                    0xC0 | (src_low3 << 3) | low3,
                                ]); // add <hw>, <rhs_hw>
                            } else {
                                self.emit_expr(&args[1], func, name_to_idx);
                                self.emit(&[0x48 | ext, 0x01, 0xC0 | low3]); // add <hw>, rax
                            }
                        } else {
                            self.emit_expr(&args[1], func, name_to_idx);
                            self.emit(&[0x48 | ext, 0x01, 0xC0 | low3]); // add <hw>, rax
                        }
                        return;
                    }
                }
                if self.try_emit_reg_lea(expr, ext, low3) {
                    return;
                }
            }
            if full_64_slot {
                if let SirExpr::Lea {
                    base: None,
                    index,
                    scale: 1,
                    disp,
                } = expr
                {
                    self.emit_expr(index, func, name_to_idx);
                    let (ext, low3) = Self::hw_reg_enc(hw);
                    let rex = 0x48 | (ext << 2);
                    if *disp == 0 {
                        self.store_rax_slot(slot);
                    } else if (-128..=127).contains(disp) {
                        self.emit(&[rex, 0x8D, 0x40 | (low3 << 3), *disp as u8]); // 1-cycle `lea <hw>, [rax + disp8]`!
                    } else {
                        self.emit(&[rex, 0x8D, 0x80 | (low3 << 3)]); // 1-cycle `lea <hw>, [rax + disp32]`!
                        self.emit(&disp.to_le_bytes());
                    }
                    return;
                }
                if let SirExpr::Binary {
                    op: op @ (BinOp::Add | BinOp::Sub | BinOp::BitXor | BinOp::BitAnd | BinOp::BitOr),
                    lhs,
                    rhs,
                    ..
                } = expr
                {
                    let hw_call_safe = !Self::expr_has_any_call(rhs)
                        || matches!(
                            hw,
                            HwReg::Rbx | HwReg::R12 | HwReg::R13 | HwReg::R14 | HwReg::R15
                        );
                    if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == slot) && hw_call_safe {
                        if let SirExpr::Var(rhs_slot) = rhs.as_ref() {
                            if let Some(rhs_hw) = self.slot_hw_reg[*rhs_slot] {
                                let (dst_ext, dst_low3) = Self::hw_reg_enc(hw);
                                let (src_ext, src_low3) = Self::hw_reg_enc(rhs_hw);
                                let rex = 0x48 | (src_ext << 2) | dst_ext;
                                let op_byte = match op {
                                    BinOp::Add => 0x01,
                                    BinOp::Sub => 0x29,
                                    BinOp::BitXor => 0x31,
                                    BinOp::BitAnd => 0x21,
                                    _ => 0x09,
                                };
                                self.emit(&[rex, op_byte, 0xC0 | (src_low3 << 3) | dst_low3]);
                                return;
                            }
                        }
                        if matches!(op, BinOp::Add) && !Self::expr_reads_slot(rhs, slot) {
                            self.emit_accum_rhs_into_hw(hw, slot, rhs, func, name_to_idx);
                            return;
                        }
                        self.emit_expr(rhs, func, name_to_idx);
                        let (dst_ext, dst_low3) = Self::hw_reg_enc(hw);
                        let op_byte = match op {
                            BinOp::Add => 0x01,
                            BinOp::Sub => 0x29,
                            BinOp::BitXor => 0x31,
                            BinOp::BitAnd => 0x21,
                            _ => 0x09,
                        };
                        self.emit(&[0x48 | dst_ext, op_byte, 0xC0 | dst_low3]); // op <hw>, rax
                        return;
                    }
                    let lhs_call_safe = !Self::expr_has_any_call(lhs)
                        || matches!(
                            hw,
                            HwReg::Rbx | HwReg::R12 | HwReg::R13 | HwReg::R14 | HwReg::R15
                        );
                    if matches!(op, BinOp::Add)
                        && matches!(rhs.as_ref(), SirExpr::Var(s) if *s == slot)
                        && !Self::expr_reads_slot(lhs, slot)
                        && lhs_call_safe
                    {
                        self.emit_accum_rhs_into_hw(hw, slot, lhs, func, name_to_idx);
                        return;
                    }
                }
            }
        }
        if matches!(func.locals[slot].ty,Type::Array(..)|Type::Struct(_)) {
            match expr {
                SirExpr::Select {cond,then_val,else_val}=>{
                    self.emit_expr(cond,func,name_to_idx);self.emit(&[0x48,0x85,0xC0,0x0F,0x84]);let no=self.code.len();self.emit(&[0,0,0,0]);
                    self.emit_store_expr_into_slot(slot,then_val,func,name_to_idx);let done=self.emit_jmp_placeholder();self.patch_rel32(no,self.code.len());
                    self.emit_store_expr_into_slot(slot,else_val,func,name_to_idx);self.patch_rel32(done,self.code.len());return;
                },
                SirExpr::StdCall {func:StdFn::BlackBox,args}=>{self.emit_store_expr_into_slot(slot,&args[0],func,name_to_idx);return;},
                _=>{},
            }
        }
        match expr {
            SirExpr::ArrayLit { elems, .. } => {
                let (elem_size, _signed, is_f32) = Self::array_elem_layout(&func.locals[slot].ty);
                let base_disp = -base_off;
                for (i, el) in elems.iter().enumerate() {
                    self.emit_expr(el, func, name_to_idx);
                    let disp = base_disp + (i as i32) * i32::from(elem_size);
                    self.emit_store_rax_rbp_disp_typed(disp, elem_size, is_f32);
                }
            }
            SirExpr::ArrayRepeat { val, len, .. } => {
                let (elem_size, _signed, is_f32) = Self::array_elem_layout(&func.locals[slot].ty);
                self.emit_expr(val, func, name_to_idx);
                if is_f32 {
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                    self.emit(&[0xF2, 0x0F, 0x5A, 0xC0]);       // cvtsd2ss xmm0, xmm0
                    self.emit(&[0x66, 0x0F, 0x7E, 0xC0]);       // movd eax, xmm0
                }
                // Hardware ERMS fast fill (`rep stosb`/`stosw`/`stosd`/`stosq`) matching packed width!
                self.emit_mov_rcx_imm(*len as i64);
                let neg = -base_off;
                self.emit(&[0x48, 0x8D, 0xBD]); // lea rdi, [rbp + disp32]
                self.emit(&neg.to_le_bytes());
                match elem_size {
                    1 => self.emit(&[0xFC, 0xF3, 0xAA]),             // cld; rep stosb
                    2 => self.emit(&[0xFC, 0xF3, 0x66, 0xAB]),       // cld; rep stosw
                    4 => self.emit(&[0xFC, 0xF3, 0xAB]),             // cld; rep stosd
                    _ => self.emit(&[0xFC, 0xF3, 0x48, 0xAB]),       // cld; rep stosq
                }
            }
            SirExpr::StructLit { fields, .. } => {
                for (i, fe) in fields.iter().enumerate() {
                    self.emit_expr(fe, func, name_to_idx);
                    self.emit_store_rax_rbp(base_off - (i as i32 * 8));
                }
            }
            _ => {
                let ty = &func.locals[slot].ty;
                if ty.is_float() && self.slot_hw_reg[slot].is_none() {
                    self.emit_float_into_xmm(expr, 0, func, name_to_idx);
                    self.emit_store_xmm_rbp(0, base_off);
                    return;
                }
                self.emit_expr(expr, func, name_to_idx);
                if matches!(ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                    self.emit_store_rax_rbp(base_off);
                    self.emit_store_rdx_rbp(base_off - 8);
                } else if matches!(ty, Type::Array(_, _) | Type::Struct(_)) {
                    // Aggregate copy from source slot if `expr` is `Var(src)`
                    if let SirExpr::Var(src_slot) = expr {
                        let qwords = func.locals[slot].qword_count;
                        let src_off = self.slot_rbp_off[*src_slot];
                        let bytes=if let Type::Array(elem,n)=ty {elem.byte_size(&[])*n}else{qwords*8};
                        for q in 0..qwords {
                            self.emit_load_storage_word(src_off - (q as i32 * 8),bytes.saturating_sub(q*8).min(8));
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
                if matches!(func.locals[*slot].ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                    if self.pin_param0_str_rdi_rsi == Some(*slot) {
                        self.emit(&[0x48, 0x89, 0xF8]); // mov rax, rdi (ptr)
                        self.emit(&[0x48, 0x89, 0xF2]); // mov rdx, rsi (len)
                    } else {
                        let off = self.slot_rbp_off[*slot];
                        self.emit_load_rax_rbp(off);
                        self.emit_load_rdx_rbp(off - 8);
                    }
                } else {
                    self.load_rax_slot(*slot);
                }
            }
            SirExpr::Await { future_slot } => {
                // Phase-1 `async fn` futures resolve eagerly: the future slot
                // holds the resolved value, so `await` is a plain load. Phase-2/4
                // scheduler-backed futures (`sched.spawn`, `io.io_future`,
                // `io.irq_future`) hold a task *handle* in the slot, so `await`
                // resolves the value via `__rt_sched_value` (0 while pending).
                let is_scheduled = matches!(
                    &func.locals[*future_slot].ty,
                    Type::Future(_, crate::ast::FuturePhase::Scheduled)
                );
                if is_scheduled {
                    self.load_rax_slot(*future_slot);          // handle -> rax
                    self.emit(&[0x48, 0x89, 0xC7]);             // mov rdi, rax
                    self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                    self.emit_call_rt("__rt_sched_value");
                } else {
                    let inner_ty = match &func.locals[*future_slot].ty {
                        Type::Future(t, _) => t,
                        other => other,
                    };
                    if matches!(inner_ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                        let off = self.slot_rbp_off[*future_slot];
                        self.emit_load_rax_rbp(off);
                        self.emit_load_rdx_rbp(off - 8);
                    } else {
                        self.load_rax_slot(*future_slot);
                    }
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
                if self.cpu.popcnt {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            self.emit(&[0x31, 0xC0]); // xor eax, eax (0-cycle false-dep break)
                            self.emit(&[0xF3, 0x48 | ext, 0x0F, 0xB8, 0xC0 | low3]); // popcnt rax, <hw>
                            return;
                        }
                    }
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xF3, 0x48, 0x0F, 0xB8, 0xC0]); // hardware `popcnt rax, rax`
                } else {
                    self.emit_expr(inner, func, name_to_idx);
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
                if self.cpu.bmi1 {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            self.emit(&[0x31, 0xC0]); // xor eax, eax (false-dep break)
                            self.emit(&[0xF3, 0x48 | ext, 0x0F, 0xBC, 0xC0 | low3]); // tzcnt rax, <hw>
                            return;
                        }
                    }
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xF3, 0x48, 0x0F, 0xBC, 0xC0]); // BMI1 `tzcnt rax, rax`
                } else {
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xBA, 64, 0, 0, 0]);
                    self.emit(&[0x48, 0x0F, 0xBC, 0xC8]); // bsf rcx, rax
                    self.emit(&[0x48, 0x0F, 0x44, 0xCA]); // cmovz rcx, rdx
                    self.emit(&[0x48, 0x89, 0xC8]);
                }
            }
            SirExpr::Lzcnt(inner) => {
                if self.cpu.lzcnt {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            self.emit(&[0x31, 0xC0]); // xor eax, eax (false-dep break)
                            self.emit(&[0xF3, 0x48 | ext, 0x0F, 0xBD, 0xC0 | low3]); // lzcnt rax, <hw>
                            return;
                        }
                    }
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xF3, 0x48, 0x0F, 0xBD, 0xC0]); // ABM `lzcnt rax, rax`
                } else {
                    self.emit_expr(inner, func, name_to_idx);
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
                if self.cpu.bmi1 {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            let byte1 = if ext == 1 { 0xC2 } else { 0xE2 };
                            self.emit(&[0xC4, byte1, 0xF8, 0xF3, 0xC8 | low3]); // 1-uop `blsr rax, <hw>`!
                            return;
                        }
                    }
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xC4, 0xE2, 0xF8, 0xF3, 0xC8]); // BMI1 `blsr rax, rax`
                } else {
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0x48, 0x8D, 0x48, 0xFF, 0x48, 0x21, 0xC8]);
                }
            }
            SirExpr::Blsi(inner) => {
                if self.cpu.bmi1 {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            let byte1 = if ext == 1 { 0xC2 } else { 0xE2 };
                            self.emit(&[0xC4, byte1, 0xF8, 0xF3, 0xD8 | low3]); // 1-uop `blsi rax, <hw>`!
                            return;
                        }
                    }
                    self.emit_expr(inner, func, name_to_idx);
                    self.emit(&[0xC4, 0xE2, 0xF8, 0xF3, 0xD8]); // BMI1 `blsi rax, rax`
                } else {
                    self.emit_expr(inner, func, name_to_idx);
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
                // Cost-aware LLVM `EarlyIfConverter` heuristic:
                // When one arm hits the single-issue 64-bit multiplier/divider port (`mul`/`imul`/`idiv`)
                // and the other arm is cheap ALU, emit a flag-fused short branch so the expensive
                // multiply only executes when that arm is actually taken!
                let asymmetric_mul = Self::expr_has_mul_div_rem(then_val)
                    != Self::expr_has_mul_div_rem(else_val);
                let is_fat_or_agg = Self::expr_is_two_qword_or_agg(then_val, func)
                    || Self::expr_is_two_qword_or_agg(else_val, func);

                if !is_fat_or_agg
                    && Self::expr_is_trap_free_select_operand(cond)
                    && Self::expr_is_trap_free_select_operand(then_val)
                    && Self::expr_is_trap_free_select_operand(else_val)
                    && !asymmetric_mul
                {
                    if self.scratch_depth == 0
                        && Self::expr_preserves_r10_r11(then_val)
                        && Self::expr_preserves_r10_r11(else_val)
                        && Self::expr_preserves_r10_r11(cond)
                    {
                        // Zero-memory register-only flag-fused `Select` via `r10` (and zero-`r11` when `cond` is a direct register `cmp`!)
                        if !self.try_emit_reg_lea(then_val, 1, 2) {
                            if let SirExpr::Var(s) = then_val.as_ref() {
                                if let Some(hw) = self.slot_hw_reg[*s] {
                                    let (ext, low3) = Self::hw_reg_enc(hw);
                                    self.emit(&[0x4C | ext, 0x8B, 0xD0 | low3]); // mov r10, <hw>
                                } else {
                                    self.emit_expr(then_val, func, name_to_idx);
                                    self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
                                }
                            } else if matches!(then_val.as_ref(), SirExpr::Int(0)) {
                                self.emit(&[0x45, 0x31, 0xD2]); // xor r10d, r10d
                            } else {
                                self.emit_expr(then_val, func, name_to_idx);
                                self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax (then_val)
                            }
                        }
                        self.scratch_depth = 1;

                        // Ultra-fast zero-`r11` path: when `cond` is a direct register relational compare
                        // (`Var(hw) <op> imm32` or `Var(hw) <op> Var(hw2)`), `emit_cmp_operands` never touches `rax`!
                        // Evaluate `else_val` directly into `rax`, `cmp <hw>, ...`, `cmovcc rax, r10`!
                        let direct_reg_cmp = if let SirExpr::Binary {
                            op:
                                cmp_op @ (BinOp::Eq
                                | BinOp::Ne
                                | BinOp::Lt
                                | BinOp::Le
                                | BinOp::Gt
                                | BinOp::Ge),
                            lhs,
                            rhs,
                            ..
                        } = cond.as_ref()
                        {
                            if let SirExpr::Var(ls) = lhs.as_ref() {
                                if self.slot_hw_reg[*ls].is_some()
                                    && (matches!(
                                        rhs.as_ref(),
                                        SirExpr::Int(imm)
                                            if *imm >= i64::from(i32::MIN)
                                                && *imm <= i64::from(i32::MAX)
                                    ) || matches!(
                                        rhs.as_ref(),
                                        SirExpr::Var(rs) if self.slot_hw_reg[*rs].is_some()
                                    ))
                                {
                                    Some((*cmp_op, lhs.as_ref(), rhs.as_ref()))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };

                        if let Some((cmp_op, lhs, rhs)) = direct_reg_cmp {
                            self.emit_expr(else_val, func, name_to_idx); // directly into `rax`!
                            self.emit_cmp_operands(lhs, rhs, func, name_to_idx); // touches ONLY `<hw>` + RFLAGS!
                            let cmov_op = match cmp_op {
                                BinOp::Eq => 0x44,
                                BinOp::Ne => 0x45,
                                BinOp::Lt => 0x4C,
                                BinOp::Le => 0x4E,
                                BinOp::Gt => 0x4F,
                                BinOp::Ge => 0x4D,
                                _ => unreachable!(),
                            };
                            self.emit(&[0x49, 0x0F, cmov_op, 0xC2]); // cmovcc rax, r10
                            self.scratch_depth = 0;
                        } else {
                            self.emit_expr(else_val, func, name_to_idx);
                            self.emit(&[0x49, 0x89, 0xC3]); // mov r11, rax (else_val)
                            self.scratch_depth = 2; // protect both r10 and r11 while evaluating `cond`

                            // Pattern 1: `(x & mask) == 0` / `(x & mask) != 0` -> `test` + `cmovz`/`cmovnz`!
                            let mut fused = false;
                            if let SirExpr::Binary {
                                op: cmp_op @ (BinOp::Eq | BinOp::Ne),
                                lhs: cmp_lhs,
                                rhs: cmp_rhs,
                                ..
                            } = cond.as_ref()
                            {
                                if matches!(cmp_rhs.as_ref(), SirExpr::Int(0)) {
                                    if let SirExpr::Binary {
                                        op: BinOp::BitAnd,
                                        lhs: bit_x,
                                        rhs: bit_mask,
                                        ..
                                    } = cmp_lhs.as_ref()
                                    {
                                        if let SirExpr::Int(m) = bit_mask.as_ref() {
                                            if *m > 0 && *m <= 0x7FFF_FFFF {
                                                self.emit_test_expr_mask(
                                                    bit_x,
                                                    *m as u32,
                                                    func,
                                                    name_to_idx,
                                                );
                                                self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11 (else_val)
                                                let cmov_op = if *cmp_op == BinOp::Eq {
                                                    0x44 // cmovz
                                                } else {
                                                    0x45 // cmovnz
                                                };
                                                self.emit(&[0x49, 0x0F, cmov_op, 0xC2]); // cmovcc rax, r10
                                                fused = true;
                                            }
                                        }
                                    }
                                }
                            }
                            // Pattern 2: Direct relational `cmp` -> `cmovcc`!
                            if !fused {
                                if let SirExpr::Binary {
                                    op:
                                        cmp_op @ (BinOp::Eq
                                        | BinOp::Ne
                                        | BinOp::Lt
                                        | BinOp::Le
                                        | BinOp::Gt
                                        | BinOp::Ge),
                                    lhs,
                                    rhs,
                                    ..
                                } = cond.as_ref()
                                {
                                    self.emit_cmp_operands(lhs, rhs, func, name_to_idx);
                                    self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11 (else_val)
                                    let cmov_op = match cmp_op {
                                        BinOp::Eq => 0x44,
                                        BinOp::Ne => 0x45,
                                        BinOp::Lt => 0x4C,
                                        BinOp::Le => 0x4E,
                                        BinOp::Gt => 0x4F,
                                        BinOp::Ge => 0x4D,
                                        _ => unreachable!(),
                                    };
                                    self.emit(&[0x49, 0x0F, cmov_op, 0xC2]); // cmovcc rax, r10
                                    fused = true;
                                }
                            }
                            if !fused {
                                self.emit_expr(cond, func, name_to_idx);
                                self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
                                self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11 (else_val)
                                self.emit(&[0x49, 0x0F, 0x45, 0xC2]); // cmovnz rax, r10
                            }
                            self.scratch_depth = 0;
                        }
                    } else {
                        self.emit_expr(then_val, func, name_to_idx);
                        self.code.push(0x50); // push then_val
                        self.emit_expr(else_val, func, name_to_idx);
                        self.code.push(0x50); // push else_val
                        self.emit_expr(cond, func, name_to_idx);
                        self.emit(&[0x5A, 0x59]);
                        self.emit(&[0x48, 0x85, 0xC0]);
                        self.emit(&[0x48, 0x89, 0xD0]);
                        self.emit(&[0x48, 0x0F, 0x45, 0xC1]);
                    }
                } else {
                    // Flag-fused branched Select with automatic 2-byte `rel8` jump compaction!
                    let relocs_before = self.relocs.len();
                    let jcc_else = self.emit_cond_jump_false(cond, func, name_to_idx);
                    self.emit_expr(then_val, func, name_to_idx);
                    let jmp = self.emit_jmp_placeholder();
                    let else_pos = self.code.len();
                    self.patch_rel32(jcc_else, else_pos);
                    self.emit_expr(else_val, func, name_to_idx);
                    let end_pos = self.code.len();
                    self.patch_rel32(jmp, end_pos);

                    // Compact `E9 rel32` -> `EB rel8` (saves 3B) & `0F 8x rel32` -> `7x rel8` (saves 4B)
                    // whenever pure relative expressions fit within signed 8-bit displacement!
                    if self.relocs.len() == relocs_before {
                        let mut cur_else = else_pos;
                        let else_len = end_pos - else_pos;
                        if else_len <= 127 && jmp >= 1 && self.code[jmp - 1] == 0xE9 {
                            let jmp_op = jmp - 1;
                            self.code[jmp_op] = 0xEB;
                            self.code[jmp_op + 1] = else_len as u8;
                            self.code.copy_within(else_pos..end_pos, jmp_op + 2);
                            self.code.truncate(end_pos - 3);
                            cur_else = jmp_op + 2;
                            self.patch_rel32(jcc_else, cur_else);
                        }
                        let then_plus_jmp_len = cur_else - (jcc_else + 4);
                        if then_plus_jmp_len <= 127
                            && jcc_else >= 2
                            && self.code[jcc_else - 2] == 0x0F
                            && (0x80..=0x8F).contains(&self.code[jcc_else - 1])
                        {
                            let jcc_op = jcc_else - 2;
                            let short_cc = self.code[jcc_else - 1] - 0x10; // 0x84->0x74, 0x85->0x75, etc.
                            let total_end = self.code.len();
                            self.code[jcc_op] = short_cc;
                            self.code[jcc_op + 1] = then_plus_jmp_len as u8;
                            self.code.copy_within((jcc_else + 4)..total_end, jcc_op + 2);
                            self.code.truncate(total_end - 4);
                        }
                    }
                }
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                if self.try_emit_reg_lea(expr, 0, 0) {
                    return;
                }
                let scale_bits = match scale {
                    1 => 0u8,
                    2 => 1u8,
                    4 => 2u8,
                    8 => 3u8,
                    _ => 0u8,
                };
                if let Some(b) = base {
                    if self.is_trivial_scalar(b, func) {
                        // Preserve the base before evaluating the index. The
                        // trivial forms are loads/immediates, but their order
                        // is still part of the LEA contract.
                        self.emit_trivial_into_rcx(b);
                        self.code.push(0x51); // push rcx = base
                    } else {
                        self.emit_expr(b, func, name_to_idx);
                        self.code.push(0x50); // push base
                    }
                    // Keep the preserved base while the index is evaluated,
                    // with 16-byte stack alignment for any nested call.
                    self.emit(&[0x6A, 0x00]); // push 0 (alignment qword)
                    self.emit_expr(index, func, name_to_idx);
                    self.emit_add_rsp_bytes(8); // discard alignment qword
                    self.code.push(0x59); // rcx = base, rax = index
                    let sib = (scale_bits << 6) | 0x01; // index=rax(0), base=rcx(1)
                    if *disp == 0 {
                        self.emit(&[0x48, 0x8D, 0x04, sib]);
                    } else if (-128..=127).contains(disp) {
                        self.emit(&[0x48, 0x8D, 0x44, sib, *disp as u8]);
                    } else {
                        self.emit(&[0x48, 0x8D, 0x84, sib]);
                        self.emit(&disp.to_le_bytes());
                    }
                } else if *scale == 1 {
                    self.emit_expr(index, func, name_to_idx);
                    // 1-cycle ALU `add rax, disp` (avoids 2-cycle SIB `[0 + rax*1 + disp32]` on AMD Zen/Zen+!)
                    if *disp == 1 {
                        self.emit(&[0x48, 0xFF, 0xC0]); // inc rax
                    } else if *disp == -1 {
                        self.emit(&[0x48, 0xFF, 0xC8]); // dec rax
                    } else if (-128..=127).contains(disp) {
                        if *disp != 0 {
                            self.emit(&[0x48, 0x83, 0xC0, *disp as u8]); // add rax, imm8
                        }
                    } else {
                        self.emit(&[0x48, 0x05]); // add rax, imm32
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
                op,
                lhs,
                rhs,
                lhs_iv,
                ..
            } => self.emit_binop_iv(*op, lhs, rhs, *lhs_iv, func, name_to_idx),
            SirExpr::FloatBin {
                op, lhs, rhs, ..
            } => self.emit_float_binop(*op, lhs, rhs, func, name_to_idx),
            SirExpr::Fma { .. } => {
                // Pillar #19: Direct XMM single-rounding hardware FMA (`vfmadd213sd`) — ZERO GPR/stack round-trips!
                self.emit_float_into_xmm(expr, 0, func, name_to_idx);
                self.emit_movq_rax_from_xmm(0);
            }
            SirExpr::RuntimeDivMagic {
                dividend, divisor, ..
            } => {
                // Pillar #12: Safe signed 64-bit runtime invariant division
                self.emit_binop(BinOp::Div, dividend, divisor, func, name_to_idx);
            }
            SirExpr::Index { base_slot, idx, .. } => {
                let (elem_size, signed, is_f32) =
                    Self::array_elem_layout(&func.locals[*base_slot].ty);
                let base_disp = -self.slot_rbp_off[*base_slot];
                // 1. Constant index `arr[k]` -> 1-instruction `[rbp + disp32]` load!
                if let SirExpr::Int(k) = idx.as_ref() {
                    if *k >= 0 {
                        let disp = base_disp + (*k as i32) * i32::from(elem_size);
                        self.emit_load_rax_rbp_disp_typed(disp, elem_size, signed, is_f32);
                        return;
                    }
                }
                // 2. Hardware-register index `arr[i]` -> 1-instruction SIB `[rbp + hw*S + disp32]` load!
                if let SirExpr::Var(idx_slot) = idx.as_ref() {
                    if let Some(hw) = self.slot_hw_reg[*idx_slot] {
                        let (idx_ext, idx_low3) = Self::hw_reg_enc(hw);
                        self.emit_load_rax_sib_rbp_typed(
                            idx_ext, idx_low3, elem_size, base_disp, signed, is_f32,
                        );
                        return;
                    }
                }
                // 3. General index -> `emit_expr(idx)` (`rax`) + 1-instruction SIB `[rbp + rax*S + disp32]` load!
                self.emit_expr(idx, func, name_to_idx);
                self.emit_load_rax_sib_rbp_typed(0, 0, elem_size, base_disp, signed, is_f32);
            }
            SirExpr::SafeGetOr {
                base_slot,
                len,
                idx,
                fallback,
            } => {
                let (elem_size, signed, is_f32) =
                    Self::array_elem_layout(&func.locals[*base_slot].ty);
                let base_disp = -self.slot_rbp_off[*base_slot];
                self.emit_expr(idx, func, name_to_idx);
                // Unsigned compare `cmp rax, len`: handles BOTH `idx < 0` and `idx >= len` in ONE instruction!
                self.emit_mov_rcx_imm(*len as i64);
                self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                self.emit(&[0x0F, 0x83]); // jae out_of_bounds
                let jae_oob = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit_load_rax_sib_rbp_typed(0, 0, elem_size, base_disp, signed, is_f32);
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

    fn expr_has_any_call(e: &SirExpr) -> bool {
        match e {
            SirExpr::Call { .. } | SirExpr::StdCall { .. } | SirExpr::ParReduce { .. } => true,
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Tzcnt(a)
            | SirExpr::Lzcnt(a)
            | SirExpr::Bswap(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a)
            | SirExpr::Index { idx: a, .. } => Self::expr_has_any_call(a),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::AndNot(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => Self::expr_has_any_call(lhs) || Self::expr_has_any_call(rhs),
            SirExpr::Fma { a, b, c }
            | SirExpr::Clamp(a, b, c)
            | SirExpr::Select {
                cond: a,
                then_val: b,
                else_val: c,
            } => {
                Self::expr_has_any_call(a)
                    || Self::expr_has_any_call(b)
                    || Self::expr_has_any_call(c)
            }
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().is_some_and(|b| Self::expr_has_any_call(b))
                    || Self::expr_has_any_call(index)
            }
            SirExpr::SafeGetOr { idx, fallback, .. } => {
                Self::expr_has_any_call(idx) || Self::expr_has_any_call(fallback)
            }
            _ => false,
        }
    }

    // Bounded scratch-demand hint, not a proof of FP equivalence. Exhausting
    // its 64-node budget chooses spills; it never skips expression evaluation.
    fn float_scratch_fits(expr:&SirExpr,dst:u8)->bool {
        fn fits(expr:&SirExpr,dst:u8,work:&mut usize)->bool {
            if dst>4||*work==0 {return false;}
            *work-=1;
            match expr {
                SirExpr::FloatBits(_)|SirExpr::Var(_)=>true,
                SirExpr::FloatBin {op:BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div,lhs,rhs,..}=>{
                    fits(lhs,dst,work) && (matches!(rhs.as_ref(),SirExpr::Var(_)) || (dst<4&&fits(rhs,dst+1,work)))
                }
                SirExpr::Fma {a,b,c}=>dst<=2&&fits(a,dst,work)&&fits(b,dst+1,work)&&fits(c,dst+2,work),
                _=>false,
            }
        }
        fits(expr,dst,&mut 64)
    }

    /// Evaluate FP into scratch `dst_xmm`, spilling only when a nested subtree
    /// cannot stay above its caller's lower live XMM temporaries.
    fn emit_float_into_xmm(
        &mut self,
        expr: &SirExpr,
        dst_xmm: u8,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        // Software FMA evaluates scalar arguments through emit_expr (XMM0).
        // Its integer helper preserves XMM, but argument evaluation does not.
        if dst_xmm>0 && (!Self::float_scratch_fits(expr,dst_xmm)||(!self.cpu.fma&&matches!(expr,SirExpr::Fma {..}))) {
            for live in 0..dst_xmm {
                self.emit_movq_rax_from_xmm(live);self.code.push(0x50);
            }
            self.emit_float_into_xmm(expr,0,func,name_to_idx);
            self.emit_movsd_xmm_xmm(dst_xmm,0);
            for live in (0..dst_xmm).rev() {
                self.code.push(0x58);self.emit_movq_xmm_from_rax(live);
            }
            return;
        }
        match expr {
            SirExpr::FloatBits(0) => {
                self.emit(&[0x66, 0x0F, 0x57, 0xC0 | ((dst_xmm & 7) << 3) | (dst_xmm & 7)]);
            }
            SirExpr::FloatBits(bits) => {
                self.emit_mov_rax_imm(*bits as i64);
                self.emit_movq_xmm_from_rax(dst_xmm);
            }
            SirExpr::Var(s) => {
                if let Some(xr) = self.slot_xmm_reg[*s] {
                    self.emit_movsd_xmm_xmm(dst_xmm, xr);
                } else {
                    self.emit_load_xmm_rbp(dst_xmm, self.slot_rbp_off[*s]);
                }
            }
            SirExpr::FloatBin {
                op: op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div),
                lhs,
                rhs,
                ..
            } => {
                let op_byte = match op {
                    BinOp::Add => 0x58,
                    BinOp::Sub => 0x5C,
                    BinOp::Mul => 0x59,
                    _ => 0x5E,
                };
                if let SirExpr::Var(rs) = rhs.as_ref() {
                    if let Some(rx) = self.slot_xmm_reg[*rs] {
                        self.emit_float_into_xmm(lhs, dst_xmm, func, name_to_idx);
                        self.emit_sse_sd_rr(op_byte, dst_xmm, rx);
                        return;
                    }
                    self.emit_float_into_xmm(lhs, dst_xmm, func, name_to_idx);
                    let neg = -self.slot_rbp_off[*rs];
                    self.emit(&[0xF2, 0x0F, op_byte, 0x85 | ((dst_xmm & 7) << 3)]);
                    self.emit(&neg.to_le_bytes());
                    return;
                }
                if dst_xmm < 4 && !Self::expr_has_any_call(rhs) {
                    let rhs_xmm = dst_xmm + 1;
                    self.emit_float_into_xmm(lhs, dst_xmm, func, name_to_idx);
                    self.emit_float_into_xmm(rhs, rhs_xmm, func, name_to_idx);
                    self.emit_sse_sd_rr(op_byte, dst_xmm, rhs_xmm);
                } else {
                    self.emit_float_into_xmm(lhs, dst_xmm, func, name_to_idx);
                    self.emit_movq_rax_from_xmm(dst_xmm);
                    self.code.push(0x50);
                    self.emit_float_into_xmm(rhs, dst_xmm, func, name_to_idx);
                    self.emit_movsd_xmm_xmm(4, dst_xmm);
                    self.code.push(0x58);
                    self.emit_movq_xmm_from_rax(dst_xmm);
                    self.emit_sse_sd_rr(op_byte, dst_xmm, 4);
                }
            }
            SirExpr::Fma { a, b, c } => {
                if !self.cpu.fma{
                    self.emit_expr(a,func,name_to_idx);self.code.push(0x50);
                    self.emit_expr(b,func,name_to_idx);self.code.push(0x50);
                    self.emit_expr(c,func,name_to_idx);self.emit(&[0x48,0x89,0xC2,0x59,0x58]);
                    self.emit_call_rt("__rt_soft_fma");self.emit_movq_xmm_from_rax(dst_xmm);return;
                }
                if dst_xmm <= 2 && !Self::expr_has_any_call(b) && !Self::expr_has_any_call(c) {
                    let b_xmm = dst_xmm + 1;
                    let c_xmm = dst_xmm + 2;
                    self.emit_float_into_xmm(a, dst_xmm, func, name_to_idx);
                    self.emit_float_into_xmm(b, b_xmm, func, name_to_idx);
                    self.emit_float_into_xmm(c, c_xmm, func, name_to_idx);
                    let vvvv = ((!b_xmm) & 0x0F) << 3;
                    self.emit(&[
                        0xC4,
                        0xE2,
                        0x81 | vvvv,
                        0xA9,
                        0xC0 | ((dst_xmm & 7) << 3) | (c_xmm & 7),
                    ]);
                } else {
                    self.emit_expr(a, func, name_to_idx);
                    self.code.push(0x50);
                    self.emit_expr(b, func, name_to_idx);
                    self.code.push(0x50);
                    self.emit_expr(c, func, name_to_idx);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xD0]);
                    self.code.push(0x59);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]);
                    self.code.push(0x58);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]);
                    self.emit(&[0xC4, 0xE2, 0xF1, 0xA9, 0xC2]);
                    self.emit_movsd_xmm_xmm(dst_xmm, 0);
                }
            }
            _ => {
                self.emit_expr(expr, func, name_to_idx);
                self.emit_movq_xmm_from_rax(dst_xmm);
            }
        }
    }

    // RN-even integral rounding over binary64. SSE2 fallback rounds the
    // magnitude with 2^52, corrects floor/ceil/trunc, then restores the sign.
    // Guarding |x|>=2^52 avoids integer-conversion overflow and preserves all
    // NaN payloads/infinities. Signed zero is preserved on both CPU paths.
    fn emit_float_round(&mut self,op:StdFn){
        self.emit(&[0x48,0x89,0xC1,0x48,0x0F,0xBA,0xF0,0x3F,0x48,0xBA]); // rcx=original; rax=abs
        self.emit(&0x4330_0000_0000_0000u64.to_le_bytes());
        self.emit(&[0x48,0x39,0xD0,0x0F,0x83]);let passthrough=self.code.len();self.emit(&[0,0,0,0]);
        if self.cpu.sse4_2{
            self.emit(&[0x66,0x48,0x0F,0x6E,0xC1]); // signed original to xmm0
            self.emit(&[0x66,0x0F,0x3A,0x0B,0xC0,match op{StdFn::Ffloor=>0x09,StdFn::Fceil=>0x0A,StdFn::Ftrunc=>0x0B,_=>0x08}]);self.emit_movq_rax_from_xmm(0);
        }else{
            self.emit_movq_xmm_from_rax(0);self.emit(&[0x66,0x48,0x0F,0x6E,0xCA]); // xmm1=2^52
            self.emit(&[0xF2,0x0F,0x10,0xD0,0xF2,0x0F,0x58,0xD1,0xF2,0x0F,0x5C,0xD1]); // xmm2=RN(abs(x))
            if op!=StdFn::Fround{
                self.emit_mov_rax_imm(1.0f64.to_bits() as i64);self.emit_movq_xmm_from_rax(1);
                if op==StdFn::Ftrunc{self.emit_round_adjust(false);}else{
                    self.emit(&[0x48,0x85,0xC9,0x0F,0x88]);let negative=self.code.len();self.emit(&[0,0,0,0]);
                    self.emit_round_adjust(op==StdFn::Fceil);let adjusted=self.emit_jmp_placeholder();
                    self.patch_rel32(negative,self.code.len());self.emit_round_adjust(op==StdFn::Ffloor);self.patch_rel32(adjusted,self.code.len());
                }
            }
            self.emit_movq_rax_from_xmm(2);self.emit(&[0x48,0xC1,0xE9,0x3F,0x48,0xC1,0xE1,0x3F,0x48,0x09,0xC8]);
        }
        let done=self.emit_jmp_placeholder();self.patch_rel32(passthrough,self.code.len());self.emit(&[0x48,0x89,0xC8]);self.patch_rel32(done,self.code.len());
    }
    fn emit_round_adjust(&mut self,ceil:bool){
        self.emit(&[0x66,0x0F,0x2E,0xD0,0x0F,if ceil{0x83}else{0x86}]);let skip=self.code.len();self.emit(&[0,0,0,0]);
        self.emit(&[0xF2,0x0F,if ceil{0x58}else{0x5C},0xD1]);self.patch_rel32(skip,self.code.len());
    }

    fn emit_float_binop(
        &mut self,
        op: BinOp,
        lhs: &SirExpr,
        rhs: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
            let tmp = SirExpr::FloatBin {
                op,
                lhs: Box::new(lhs.clone()),
                rhs: Box::new(rhs.clone()),
                fast_math: false,
            };
            self.emit_float_into_xmm(&tmp, 0, func, name_to_idx);
            self.emit_movq_rax_from_xmm(0);
            return;
        }
        if !Self::expr_has_any_call(rhs) {
            self.emit_float_into_xmm(lhs, 0, func, name_to_idx);
            self.emit_float_into_xmm(rhs, 1, func, name_to_idx);
        } else {
            self.emit_expr(lhs, func, name_to_idx);
            self.code.push(0x50);
            self.emit_expr(rhs, func, name_to_idx);
            self.emit(&[0x48, 0x89, 0xC1]);
            self.code.push(0x58);
            self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]);
            self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]);
        }

        match op {
            BinOp::Lt => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                self.emit(&[0x0F, 0x97, 0xC0, 0x0F, 0xB6, 0xC0]);
            }
            BinOp::Le => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                self.emit(&[0x0F, 0x93, 0xC0, 0x0F, 0xB6, 0xC0]);
            }
            BinOp::Gt => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[0x0F, 0x97, 0xC0, 0x0F, 0xB6, 0xC0]);
            }
            BinOp::Ge => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[0x0F, 0x93, 0xC0, 0x0F, 0xB6, 0xC0]);
            }
            BinOp::Eq => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[
                    0x0F, 0x94, 0xC0, 0x0F, 0x9B, 0xC1, 0x20, 0xC8, 0x0F, 0xB6, 0xC0,
                ]);
            }
            BinOp::Ne => {
                self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.emit(&[
                    0x0F, 0x95, 0xC0, 0x0F, 0x9A, 0xC1, 0x08, 0xC8, 0x0F, 0xB6, 0xC0,
                ]);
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

        // Load effective trip count into `r9` (clamped `0..=len` for dynamic `0..n` loops!)
        if let Some(ls) = kind.dyn_len_slot() {
            self.load_rax_slot(ls);
            self.emit(&[0x49, 0x89, 0xC1]); // mov r9, rax
            self.emit(&[0x4D, 0x85, 0xC9, 0x4C, 0x0F, 0x4E, 0xC9]); // test r9, r9; cmovle r9, rcx (0)
            self.emit_mov_rax_imm(len as i64);
            self.emit(&[0x49, 0x39, 0xC1, 0x4C, 0x0F, 0x4F, 0xC8]); // cmp r9, rax; cmovg r9, rax
        } else {
            self.emit_mov_rax_imm(len as i64);
            self.emit(&[0x49, 0x89, 0xC1]); // mov r9, rax
        }

        // Pre-broadcast scalar constants for `ScaleBiasI64` / `ScaleBiasF64` when AVX2 is active
        let avx2_scale_i64_ok = match kind {
            VecLoopKind::ScaleBiasI64 { mul_k, .. } => {
                mul_k == 1 || mul_k == 3 || (mul_k > 0 && (mul_k as u64).is_power_of_two())
            }
            _ => false,
        };
        if self.cpu.avx2 && len >= 4 {
            match kind {
                VecLoopKind::ScaleBiasI64 { add_b, .. } if avx2_scale_i64_ok => {
                    self.emit_mov_rax_imm(add_b);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xD8]); // movq xmm3, rax
                    self.emit(&[0xC4, 0xE2, 0x7D, 0x59, 0xDB]); // vpbroadcastq ymm3, xmm3
                }
                VecLoopKind::ScaleBiasF64 {
                    mul_bits, add_bits, ..
                } => {
                    self.emit_mov_rax_imm(mul_bits as i64);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xD0]); // movq xmm2, rax
                    self.emit(&[0xC4, 0xE2, 0x7D, 0x19, 0xD2]); // vbroadcastsd ymm2, xmm2
                    self.emit_mov_rax_imm(add_bits as i64);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xD8]); // movq xmm3, rax
                    self.emit(&[0xC4, 0xE2, 0x7D, 0x19, 0xDB]); // vbroadcastsd ymm3, xmm3
                }
                _ => {}
            }
        }

        let can_avx2 = self.cpu.avx2
            && len >= 4
            && (avx2_scale_i64_ok
                || matches!(
                    kind,
                    VecLoopKind::AddI64
                        | VecLoopKind::SubI64
                        | VecLoopKind::XorI64
                        | VecLoopKind::CopyFillI64
                        | VecLoopKind::AddF64
                        | VecLoopKind::DynAddI64 { .. }
                        | VecLoopKind::DynAddF64 { .. }
                        | VecLoopKind::ScaleBiasF64 { .. }
                ));

        if can_avx2 {
            // `r8 = r9 & !3` (vectorized multiple-of-4 bound)
            self.emit(&[0x4D, 0x89, 0xC8, 0x49, 0x83, 0xE0, 0xFC]);
            let vhead = self.code.len();
            self.emit(&[0x4C, 0x39, 0xC1, 0x0F, 0x8D]); // cmp rcx, r8; jge vdone
            let jge_vdone = self.code.len();
            self.emit(&[0, 0, 0, 0]);

            self.emit(&[0xC5, 0xFE, 0x6F, 0x04, 0xCE]); // vmovdqu ymm0, [rsi + rcx*8]
            match kind {
                VecLoopKind::AddI64 | VecLoopKind::DynAddI64 { .. } => {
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
                VecLoopKind::AddF64 | VecLoopKind::DynAddF64 { .. } => {
                    self.emit(&[0xC5, 0xFD, 0x10, 0x0C, 0xCA]); // vmovupd ymm1, [rdx + rcx*8]
                    self.emit(&[0xC5, 0xFD, 0x58, 0xC1]); // vaddpd ymm0, ymm0, ymm1
                }
                VecLoopKind::ScaleBiasI64 { mul_k, add_b, .. } => {
                    if mul_k == 3 {
                        self.emit(&[0xC5, 0xF5, 0x73, 0xF0, 0x01]); // vpsllq ymm1, ymm0, 1
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                    } else if mul_k > 1 {
                        let sh = (mul_k as u64).trailing_zeros() as u8;
                        self.emit(&[0xC5, 0xFD, 0x73, 0xF0, sh]); // vpsllq ymm0, ymm0, sh
                    }
                    if add_b != 0 {
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC3]); // vpaddq ymm0, ymm0, ymm3
                    }
                }
                VecLoopKind::ScaleBiasF64 { .. } => {
                    // ScaleBiasF64 is two-rounding mul then add, just like its
                    // scalar tail. ISA availability is not contraction permission.
                    self.emit(&[0xC5, 0xFD, 0x59, 0xC2]); // vmulpd ymm0, ymm0, ymm2
                    self.emit(&[0xC5, 0xFD, 0x58, 0xC3]); // vaddpd ymm0, ymm0, ymm3
                }
                VecLoopKind::CopyFillI64 => {}
                _ => {}
            }
            if non_temporal {
                self.emit(&[0xC5, 0xFD, 0xE7, 0x04, 0xCF]); // vmovntdq [rdi + rcx*8], ymm0 ( only when aligned, wait: stack may be 16B aligned, use vmovdqu for safety!)
                let cur = self.code.len();
                self.code.truncate(cur - 5);
                self.emit(&[0xC5, 0xFE, 0x7F, 0x04, 0xCF]); // vmovdqu [rdi + rcx*8], ymm0
            } else {
                self.emit(&[0xC5, 0xFE, 0x7F, 0x04, 0xCF]); // vmovdqu [rdi + rcx*8], ymm0
            }
            self.emit(&[0x48, 0x83, 0xC1, 0x04]); // add rcx, 4
            let jmp_v = self.emit_jmp_placeholder();
            self.patch_rel32(jmp_v, vhead);
            let vdone = self.code.len();
            self.patch_rel32(jge_vdone, vdone);
            self.emit(&[0xC5, 0xF8, 0x77]); // vzeroupper
        }

        // Scalar tail `while rcx < r9`
        {
            let shead = self.code.len();
            self.emit(&[0x4C, 0x39, 0xC9, 0x0F, 0x8D]); // cmp rcx, r9; jge sdone
            let jge_sdone = self.code.len();
            self.emit(&[0, 0, 0, 0]);

            match kind {
                VecLoopKind::AddI64 | VecLoopKind::DynAddI64 { .. } => {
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
                VecLoopKind::AddF64 | VecLoopKind::DynAddF64 { .. } => {
                    self.emit(&[0xF2, 0x0F, 0x10, 0x04, 0xCE]); // movsd xmm0, [rsi + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x58, 0x04, 0xCA]); // addsd xmm0, [rdx + rcx*8]
                    self.emit(&[0xF2, 0x0F, 0x11, 0x04, 0xCF]); // movsd [rdi + rcx*8], xmm0
                }
                VecLoopKind::FmaF64 => {
                    if self.cpu.fma{
                        self.emit(&[0xF2,0x0F,0x10,0x04,0xCE,0xF2,0x0F,0x10,0x0C,0xCA,0xF2,0x0F,0x10,0x14,0xCF]);
                        self.emit(&[0xC4,0xE2,0xF1,0xA9,0xC2,0xF2,0x0F,0x11,0x04,0xCF]);
                    }else{
                        // Preserve the loop's pointer/index/length scratch state.
                        self.emit(&[0x51,0x52,0x41,0x52,0x41,0x53]);
                        self.emit(&[0x48,0x8B,0x04,0xCE,0x48,0x8B,0x14,0xCA,0x48,0x8B,0x0C,0xCF]); // a, b, c
                        self.emit(&[0x48,0x87,0xCA]); // rcx=b, rdx=c
                        self.emit_call_rt("__rt_soft_fma");self.emit(&[0x41,0x5B,0x41,0x5A,0x5A,0x59,0x48,0x89,0x04,0xCF]);
                    }
                }
                VecLoopKind::ScaleBiasI64 { mul_k, add_b, .. } => {
                    self.emit(&[0x48, 0x8B, 0x04, 0xCE]); // mov rax, [rsi + rcx*8]
                    if mul_k != 1 {
                        self.emit_mov_rax_imm(mul_k);
                        self.emit(&[0x48, 0x0F, 0xAF, 0x04, 0xCE]); // imul rax, [rsi + rcx*8]
                    }
                    if add_b != 0 {
                        self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax
                        self.emit_mov_rax_imm(add_b);
                        self.emit(&[0x4C, 0x01, 0xC0]); // add rax, r8
                    }
                    self.emit(&[0x48, 0x89, 0x04, 0xCF]);
                }
                VecLoopKind::ScaleBiasF64 {
                    mul_bits, add_bits, ..
                } => {
                    self.emit(&[0xF2, 0x0F, 0x10, 0x04, 0xCE]); // movsd xmm0, [rsi + rcx*8]
                    self.emit_mov_rax_imm(mul_bits as i64);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC8]); // movq xmm1, rax
                    self.emit(&[0xF2, 0x0F, 0x59, 0xC1]); // mulsd xmm0, xmm1
                    self.emit_mov_rax_imm(add_bits as i64);
                    self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC8]);
                    self.emit(&[0xF2, 0x0F, 0x58, 0xC1]); // addsd xmm0, xmm1
                    self.emit(&[0xF2, 0x0F, 0x11, 0x04, 0xCF]);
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

    fn emit_test_expr_mask(
        &mut self,
        bit_x: &SirExpr,
        mask: u32,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        if mask <= 255 {
            if let SirExpr::Var(s) = bit_x {
                if let Some(hw) = self.slot_hw_reg[*s] {
                    let (ext, low3) = Self::hw_reg_enc(hw);
                    if ext == 1 {
                        self.emit(&[0x41, 0xF6, 0xC0 | low3, mask as u8]); // test r8b..r15b, imm8
                    } else if low3 >= 4 {
                        self.emit(&[0x40, 0xF6, 0xC0 | low3, mask as u8]); // REX `test spl/bpl/sil/dil, imm8`
                    } else {
                        self.emit(&[0xF6, 0xC0 | low3, mask as u8]); // test al/cl/dl/bl, imm8
                    }
                    return;
                }
            }
            self.emit_expr(bit_x, func, name_to_idx);
            self.emit(&[0xA8, mask as u8]); // test al, imm8
        } else {
            self.emit_expr(bit_x, func, name_to_idx);
            self.code.push(0xA9); // test eax, imm32
            self.emit(&mask.to_le_bytes());
        }
    }

    fn emit_cond_jump_false(
        &mut self,
        cond: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) -> usize {
        if let SirExpr::FloatBin {
            op: cmp_op @ (BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge),
            lhs,
            rhs,
            ..
        } = cond
        {
            if !Self::expr_has_any_call(rhs) {
                self.emit_float_into_xmm(lhs, 0, func, name_to_idx);
                self.emit_float_into_xmm(rhs, 1, func, name_to_idx);
                let inv_jcc = match cmp_op {
                    BinOp::Lt => {
                        self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                        0x86 // jbe (false or NaN)
                    }
                    BinOp::Le => {
                        self.emit(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
                        0x82 // jb (false or NaN)
                    }
                    BinOp::Gt => {
                        self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                        0x86 // jbe (false or NaN)
                    }
                    _ => {
                        self.emit(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                        0x82 // jb (false or NaN)
                    }
                };
                self.emit(&[0x0F, inv_jcc]);
                let patch = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                return patch;
            }
        }
        if let SirExpr::Binary {
            op: cmp_op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge),
            lhs,
            rhs,
            ..
        } = cond
        {
            if matches!(cmp_op, BinOp::Eq | BinOp::Ne) && matches!(rhs.as_ref(), SirExpr::Int(0)) {
                if let SirExpr::Binary {
                    op: BinOp::BitAnd,
                    lhs: bit_x,
                    rhs: bit_mask,
                    ..
                } = lhs.as_ref()
                {
                    if let SirExpr::Int(m) = bit_mask.as_ref() {
                        if *m > 0 && *m <= 0x7FFF_FFFF {
                            self.emit_test_expr_mask(bit_x, *m as u32, func, name_to_idx);
                            let inv_jcc = if *cmp_op == BinOp::Eq {
                                0x85 // jnz (jump when (x & m) != 0)
                            } else {
                                0x84 // jz
                            };
                            self.emit(&[0x0F, inv_jcc]);
                            let patch = self.code.len();
                            self.emit(&[0, 0, 0, 0]);
                            return patch;
                        }
                    }
                }
            }
            self.emit_cmp_operands(lhs, rhs, func, name_to_idx);
            let inv_jcc = match cmp_op {
                BinOp::Eq => 0x85, // jne
                BinOp::Ne => 0x84, // je
                BinOp::Lt => 0x8D, // jge
                BinOp::Le => 0x8F, // jg
                BinOp::Gt => 0x8E, // jle
                BinOp::Ge => 0x8C, // jl
                _ => unreachable!(),
            };
            self.emit(&[0x0F, inv_jcc]);
            let patch = self.code.len();
            self.emit(&[0, 0, 0, 0]);
            return patch;
        }
        self.emit_expr(cond, func, name_to_idx);
        self.emit_jz_placeholder()
    }

    fn emit_cond_jump_true(
        &mut self,
        cond: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) -> usize {
        let patch = self.emit_cond_jump_false(cond, func, name_to_idx);
        debug_assert_eq!(self.code[patch - 2], 0x0F);
        self.code[patch - 1] ^= 1;
        patch
    }

    /// Emits a 1-instruction 64-bit `lea dst, [base + index*scale + disp]` directly from allocated GPRs!
    fn try_emit_reg_lea(&mut self, expr: &SirExpr, dst_ext: u8, dst_low3: u8) -> bool {
        let SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } = expr
        else {
            return false;
        };
        let SirExpr::Var(idx_s) = index.as_ref() else {
            return false;
        };
        let Some(idx_hw) = self.slot_hw_reg[*idx_s] else {
            return false;
        };
        let (idx_ext, idx_low3) = Self::hw_reg_enc(idx_hw);

        if let Some(b) = base {
            let SirExpr::Var(base_s) = b.as_ref() else {
                return false;
            };
            let Some(base_hw) = self.slot_hw_reg[*base_s] else {
                return false;
            };
            let (base_ext, base_low3) = Self::hw_reg_enc(base_hw);
            return crate::lir_x86_64::encode_sib_lea_regs(
                (dst_ext, dst_low3),
                Some((base_ext, base_low3)),
                (idx_ext, idx_low3),
                *scale,
                *disp,
                &mut self.code,
            );
        }

        if *scale > 1 {
            return crate::lir_x86_64::encode_sib_lea_regs(
                (dst_ext, dst_low3),
                None,
                (idx_ext, idx_low3),
                *scale,
                *disp,
                &mut self.code,
            );
        }

        // `base == None && scale == 1`: `lea dst, [idx_hw + disp]` (or `mov dst, idx_hw` if `disp == 0`)
        if *disp == 0 {
            if dst_ext != idx_ext || dst_low3 != idx_low3 {
                self.emit(&[
                    0x48 | (idx_ext << 2) | dst_ext,
                    0x89,
                    0xC0 | (idx_low3 << 3) | dst_low3,
                ]);
            }
            return true;
        }
        let rex = 0x48 | (dst_ext << 2) | idx_ext;
        if (-128..=127).contains(disp) {
            self.emit(&[rex, 0x8D, 0x40 | (dst_low3 << 3) | idx_low3]);
            if idx_low3 == 4 {
                self.code.push(0x24); // SIB required when base low3 == 4 (`r12`)
            }
            self.code.push(*disp as u8);
        } else {
            self.emit(&[rex, 0x8D, 0x80 | (dst_low3 << 3) | idx_low3]);
            if idx_low3 == 4 {
                self.code.push(0x24);
            }
            self.emit(&disp.to_le_bytes());
        }
        true
    }

    fn emit_cmp_operands(
        &mut self,
        lhs: &SirExpr,
        rhs: &SirExpr,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        if let SirExpr::Var(ls) = lhs {
            if let Some(l_hw) = self.slot_hw_reg[*ls] {
                if let SirExpr::Int(imm) = rhs {
                    if *imm == 0 {
                        let (ext, low3) = Self::hw_reg_enc(l_hw);
                        self.emit(&[
                            0x48 | (ext << 2) | ext,
                            0x85,
                            0xC0 | (low3 << 3) | low3,
                        ]); // test <l_hw>, <l_hw>
                        return;
                    }
                    if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) {
                        self.cmp_hw_imm32(l_hw, *imm as i32);
                        return;
                    }
                } else if let SirExpr::Var(rs) = rhs {
                    if let Some(r_hw) = self.slot_hw_reg[*rs] {
                        self.cmp_hw_regs(l_hw, r_hw);
                        return;
                    }
                } else if let SirExpr::StdCall {
                    func: StdFn::StrLen,
                    args,
                } = rhs
                {
                    if args.len() == 1 {
                        if let SirExpr::Var(s) = &args[0] {
                            if self.pin_param0_str_rdi_rsi == Some(*s) {
                                self.cmp_hw_regs(l_hw, HwReg::Rsi);
                                return;
                            }
                        }
                    }
                }
            }
        }
        if let SirExpr::Int(imm) = rhs {
            if *imm == 0 {
                self.emit_expr(lhs, func, name_to_idx);
                self.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
                return;
            }
            if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) {
                self.emit_expr(lhs, func, name_to_idx);
                let imm32 = *imm as i32;
                if (-128..=127).contains(&imm32) {
                    self.emit(&[0x48, 0x83, 0xF8, imm32 as u8]); // cmp rax, imm8
                } else {
                    self.emit(&[0x48, 0x3D]); // cmp rax, imm32
                    self.emit(&imm32.to_le_bytes());
                }
                return;
            }
        }
        if self.is_trivial_scalar(rhs, func) {
            self.emit_expr(lhs, func, name_to_idx);
            self.emit_trivial_into_rcx(rhs);
            self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
        } else if self.scratch_depth < 2 && Self::expr_preserves_r10_r11(rhs) {
            let d = self.scratch_depth;
            self.emit_expr(lhs, func, name_to_idx);
            if d == 0 {
                self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
            } else {
                self.emit(&[0x49, 0x89, 0xC3]); // mov r11, rax
            }
            self.scratch_depth = d + 1;
            self.emit_expr(rhs, func, name_to_idx);
            self.scratch_depth = d;
            self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs)
            if d == 0 {
                self.emit(&[0x4C, 0x89, 0xD0]); // mov rax, r10 (lhs)
            } else {
                self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11 (lhs)
            }
            self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
        } else {
            self.emit_expr(lhs, func, name_to_idx);
            self.code.push(0x50);
            self.emit_expr(rhs, func, name_to_idx);
            self.emit(&[0x48, 0x89, 0xC1]);
            self.code.push(0x58);
            self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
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
        self.emit_binop_iv(op, lhs, rhs, crate::ast::Interval::full_i64(), func, name_to_idx);
    }

    fn emit_binop_iv(
        &mut self,
        op: BinOp,
        lhs: &SirExpr,
        rhs: &SirExpr,
        lhs_iv: crate::ast::Interval,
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

        if self.diagnostic {
            self.emit_expr(lhs,func,name_to_idx);
            self.code.push(0x50);
            self.emit_expr(rhs,func,name_to_idx);
            self.emit(&[0x48,0x89,0xC1]);
            self.code.push(0x58);
            self.emit_scalar_op_rcx(op);
            return;
        }

        // Granlund-Montgomery Magic Multiplier for division/modulo by positive constant `d >= 2`!
        if matches!(op, BinOp::Div | BinOp::Rem) {
            if let SirExpr::Int(d) = rhs {
                if *d >= 2 {
                    // Ultra-fast Proven Non-Negative (`lhs_iv.lo >= 0`) Unsigned Magic Division!
                    // Eliminates `mov r8, rax`, `add rdx, r8`, `mov rcx, rdx`, `shr rcx, 63`, `lea`,
                    // AND uses loop-hoisted `r8`/`r9` multipliers (`mul r8` = 3 bytes!) when available!
                    if (op == BinOp::Div || op == BinOp::Rem) && lhs_iv.lo >= 0 {
                        if (*d as u64).is_power_of_two() {
                            if op == BinOp::Div {
                                self.emit_expr(lhs, func, name_to_idx);
                                let k = d.trailing_zeros() as u8;
                                if k > 0 {
                                    self.emit(&[0x48, 0xC1, 0xE8, k]); // shr rax, k
                                }
                                return;
                            }
                            // Rem: non-negative `x % 2^k` == `x & (2^k - 1)` (single `and rax, imm32`).
                            // Mask fits imm32 for `d <= 2^31`; larger powers fall through to the magic path.
                            if *d <= (1i64 << 31) {
                                self.emit_expr(lhs, func, name_to_idx);
                                self.emit(&[0x48, 0x81, 0xE0]); // and rax, imm32
                                self.emit(&(((*d - 1) as i32).to_le_bytes()));
                                return;
                            }
                            // d > 2^31: mask too large for imm32 — fall through to the magic path.
                        }
                        // Unsigned Granlund–Montgomery round-up magic: `floor(x/d) = (x*m) >> (64+shift)`,
                        // exact for all `0 <= x < 2^64` with NO `+x` correction. This is a *different*
                        // magic from the signed one, so it must be computed with `magic_unsigned_i64`.
                        // When no 64-bit round-up magic exists for `d` (e.g. `d=7`), fall through to the
                        // signed path below, which is correct for all `x` (including `x >= 0`).
                        if let Some((m, shift)) = crate::trust::magic_unsigned_i64(*d)
                            .filter(|&(m, sh)| crate::trust::check_magic_triple_unsigned(*d as u64, m, sh))
                        {
                            // S9/C2: triple verified above; on divergence
                            // control falls through to the signed template.
                        // BMI2 `mulx` path (x86-64-v2+): move the dividend `x` into `rdx`, then
                        // `mulx rax, rcx, <m>` writes `rax:rdx = rcx * m` — `rax` ends up holding the
                        // high 64 bits of `x*m` (ready for the `shr`). Div only: `mulx` clobbers `rax`
                        // (low64), losing the dividend `x` that Rem needs, so BMI2+Rem uses the baseline
                        // tail below. (Encodings preserved from the original signed-magic BMI2 path.)
                        if self.cpu.bmi2 && op == BinOp::Div {
                            if let SirExpr::Var(s) = lhs {
                                if let Some(hw) = self.slot_hw_reg[*s] {
                                    let (ext, low3) = Self::hw_reg_enc(hw);
                                    self.emit(&[0x48 | (ext << 2), 0x89, 0xC2 | (low3 << 3)]); // mov rdx, <hw>
                                } else {
                                    self.emit_expr(lhs, func, name_to_idx);
                                    self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax
                                }
                            } else {
                                self.emit_expr(lhs, func, name_to_idx);
                                self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax
                            }
                            if self.hoisted_magic_r8 == Some(m as i64) {
                                self.emit(&[0xC4, 0xC2, 0xF3, 0xF6, 0xC0]); // mulx rax, rcx, r8
                            } else if self.hoisted_magic_r9 == Some(m as i64) {
                                self.emit(&[0xC4, 0xC2, 0xF3, 0xF6, 0xC1]); // mulx rax, rcx, r9
                            } else {
                                self.emit_mov_rcx_imm(m as i64);
                                self.emit(&[0xC4, 0xE2, 0xF3, 0xF6, 0xC1]); // mulx rax, rcx, rcx
                            }
                            if shift > 0 {
                                self.emit(&[0x48, 0xC1, 0xE8, shift]); // shr rax, shift
                            }
                            return;
                        }
                        // `r10` is pure scratch (never allocated to a local: `HwReg` excludes R10/R11), so it
                        // is safe to hold the dividend `x` across the `mul`, which clobbers `rax` with the low 64 bits.
                        // `x` is needed by Rem (the `x - q*d` subtract).
                        self.emit_expr(lhs, func, name_to_idx);
                        if op == BinOp::Rem {
                            self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax (save dividend x)
                        }
                        if self.hoisted_magic_r8 == Some(m as i64) {
                            self.emit(&[0x49, 0xF7, 0xE0]); // mul r8 -> rdx = unsigned_high64(rax * r8)
                        } else if self.hoisted_magic_r9 == Some(m as i64) {
                            self.emit(&[0x49, 0xF7, 0xE1]); // mul r9 -> rdx = unsigned_high64(rax * r9)
                        } else {
                            self.emit_mov_rcx_imm(m as i64);
                            self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx -> rdx = unsigned_high64(rax * rcx)
                        }
                        if op == BinOp::Rem {
                            // q = rdx >> shift; rem = x - q*d.  `rcx` is free here: it held the magic
                            // multiplier (now consumed by the `mul`) or was unused in the hoisted case.
                            if shift > 0 {
                                self.emit(&[0x48, 0xC1, 0xEA, shift]); // shr rdx, shift -> q
                            }
                            self.emit_mov_rcx_imm(*d); // rcx = d
                            self.emit(&[0x48, 0x0F, 0xAF, 0xD1]); // imul rdx, rcx -> q*d
                            self.emit(&[0x49, 0x8B, 0xC2]); // mov rax, r10 -> x (opcode 8B: dest=rax=reg, src=r10=r/m)
                            self.emit(&[0x48, 0x29, 0xD0]); // sub rax, rdx -> x - q*d (remainder)
                            return;
                        }
                        self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
                        if shift > 0 {
                            self.emit(&[0x48, 0xC1, 0xE8, shift]); // shr rax, shift
                        }
                        return;
                        }
                    }

                    let (m, shift, need_add) = crate::trust::magic_signed_i64(*d);
                    // S9/C2: verify the triple before templating; on
                    // divergence fall through to the generic idiv path
                    // below (lhs not yet emitted, so no double eval).
                    if crate::trust::check_magic_triple_signed(*d, m, shift, need_add) {
                        self.emit_expr(lhs, func, name_to_idx);
                        self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax (save dividend x)
                        self.emit_mov_rcx_imm(m);
                        self.emit(&[0x48, 0xF7, 0xE9]); // imul rcx -> rdx = high64(x * m)
                        if need_add {
                            self.emit(&[0x4C, 0x01, 0xC2]); // add rdx, r8
                        }
                        if shift > 0 {
                            self.emit(&[0x48, 0xC1, 0xFA, shift]); // sar rdx, shift
                        }
                        self.emit(&[0x48, 0x89, 0xD1]); // mov rcx, rdx
                        self.emit(&[0x48, 0xC1, 0xE9, 63]); // shr rcx, 63
                        self.emit(&[0x48, 0x8D, 0x04, 0x0A]); // lea rax, [rdx + rcx] -> quotient!

                        if op == BinOp::Rem {
                            self.emit_mov_rcx_imm(*d);
                            self.emit(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                            self.emit(&[0x4C, 0x29, 0xC0]); // sub rax, r8 (q*d - x)
                            self.emit(&[0x48, 0xF7, 0xD8]); // neg rax (x - q*d)
                        }
                        return;
                    }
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

        // Direct x86_64 Immediate ALU Encodings (eliminates `mov rcx, imm` register clobber & shrinks icache!)
        if let SirExpr::Int(imm) = rhs {
            match op {
                BinOp::BitAnd => {
                    if *imm == 0xFF {
                        if let SirExpr::Var(s) = lhs {
                            if let Some(hw) = self.slot_hw_reg[*s] {
                                let (ext, low3) = Self::hw_reg_enc(hw);
                                if ext == 1 {
                                    self.emit(&[0x41, 0x0F, 0xB6, 0xC0 | low3]); // movzx eax, r12b..r15b
                                } else {
                                    self.emit(&[0x0F, 0xB6, 0xC0 | low3]); // movzx eax, bl
                                }
                                return;
                            }
                        }
                        self.emit_expr(lhs, func, name_to_idx);
                        self.emit(&[0x0F, 0xB6, 0xC0]); // movzx eax, al (zero-latency on Zen+/Skylake!)
                        return;
                    }
                    if *imm == 0xFFFF {
                        if let SirExpr::Var(s) = lhs {
                            if let Some(hw) = self.slot_hw_reg[*s] {
                                let (ext, low3) = Self::hw_reg_enc(hw);
                                if ext == 1 {
                                    self.emit(&[0x41, 0x0F, 0xB7, 0xC0 | low3]); // movzx eax, r12w..r15w
                                } else {
                                    self.emit(&[0x0F, 0xB7, 0xC0 | low3]); // movzx eax, bx
                                }
                                return;
                            }
                        }
                        self.emit_expr(lhs, func, name_to_idx);
                        self.emit(&[0x0F, 0xB7, 0xC0]); // movzx eax, ax
                        return;
                    }
                    if *imm == 0xFFFF_FFFF {
                        self.emit_expr(lhs, func, name_to_idx);
                        self.emit(&[0x89, 0xC0]); // mov eax, eax
                        return;
                    }
                    if *imm >= 0 && *imm <= 0x7FFF_FFFF {
                        self.emit_expr(lhs, func, name_to_idx);
                        if *imm <= 127 {
                            self.emit(&[0x83, 0xE0, *imm as u8]); // and eax, imm8 (zero-extends to rax!)
                        } else {
                            self.code.push(0x25); // and eax, imm32 (zero-extends to rax!)
                            self.emit(&(*imm as u32).to_le_bytes());
                        }
                        return;
                    }
                    if *imm >= i64::from(i32::MIN) && *imm < 0 {
                        self.emit_expr(lhs, func, name_to_idx);
                        let imm32 = *imm as i32;
                        if imm32 >= -128 {
                            self.emit(&[0x48, 0x83, 0xE0, imm32 as u8]); // and rax, sign_ext_imm8
                        } else {
                            self.emit(&[0x48, 0x25]); // and rax, sign_ext_imm32
                            self.emit(&imm32.to_le_bytes());
                        }
                        return;
                    }
                }
                BinOp::Add if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) => {
                    self.emit_expr(lhs, func, name_to_idx);
                    let imm32 = *imm as i32;
                    if imm32 == 1 {
                        self.emit(&[0x48, 0xFF, 0xC0]); // inc rax
                    } else if imm32 == -1 {
                        self.emit(&[0x48, 0xFF, 0xC8]); // dec rax
                    } else if (-128..=127).contains(&imm32) {
                        if imm32 != 0 {
                            self.emit(&[0x48, 0x83, 0xC0, imm32 as u8]); // add rax, imm8
                        }
                    } else {
                        self.emit(&[0x48, 0x05]); // add rax, imm32
                        self.emit(&imm32.to_le_bytes());
                    }
                    return;
                }
                BinOp::Sub if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) => {
                    self.emit_expr(lhs, func, name_to_idx);
                    let imm32 = *imm as i32;
                    if (-128..=127).contains(&imm32) {
                        if imm32 != 0 {
                            self.emit(&[0x48, 0x83, 0xE8, imm32 as u8]); // sub rax, imm8
                        }
                    } else {
                        self.emit(&[0x48, 0x2D]); // sub rax, imm32
                        self.emit(&imm32.to_le_bytes());
                    }
                    return;
                }
                BinOp::BitXor if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) => {
                    self.emit_expr(lhs, func, name_to_idx);
                    let imm32 = *imm as i32;
                    if (-128..=127).contains(&imm32) {
                        if imm32 != 0 {
                            self.emit(&[0x48, 0x83, 0xF0, imm32 as u8]); // xor rax, imm8
                        }
                    } else {
                        self.emit(&[0x48, 0x35]); // xor rax, imm32
                        self.emit(&imm32.to_le_bytes());
                    }
                    return;
                }
                BinOp::BitOr if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) => {
                    self.emit_expr(lhs, func, name_to_idx);
                    let imm32 = *imm as i32;
                    if (-128..=127).contains(&imm32) {
                        if imm32 != 0 {
                            self.emit(&[0x48, 0x83, 0xC8, imm32 as u8]); // or rax, imm8
                        }
                    } else {
                        self.emit(&[0x48, 0x0D]); // or rax, imm32
                        self.emit(&imm32.to_le_bytes());
                    }
                    return;
                }
                BinOp::Mul if *imm >= i64::from(i32::MIN) && *imm <= i64::from(i32::MAX) => {
                    self.emit_expr(lhs, func, name_to_idx);
                    let imm32 = *imm as i32;
                    if (-128..=127).contains(&imm32) {
                        self.emit(&[0x48, 0x6B, 0xC0, imm32 as u8]); // imul rax, rax, imm8
                    } else {
                        self.emit(&[0x48, 0x69, 0xC0]); // imul rax, rax, imm32
                        self.emit(&imm32.to_le_bytes());
                    }
                    return;
                }
                _ => {}
            }
        }

        if matches!(
            op,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
        ) {
            self.emit_cmp_operands(lhs, rhs, func, name_to_idx);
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
            self.emit(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
            return;
        }

        // Stackless evaluation:
        // 1. Trivial scalar `rhs` -> load directly into `rcx`!
        // 2. Pure subexpression `rhs` -> hold `lhs` in volatile scratch register `r10`/`r11` (ZERO stack memory!)
        //    and fuse commutative ops directly (`add/imul/and/or/xor rax, r10/r11`)!
        if let SirExpr::Var(s) = rhs {
            if !matches!(
                func.locals[*s].ty,
                Type::Str | Type::Ref(_) | Type::Slice { .. } | Type::Array(_, _) | Type::Struct(_)
            ) {
                if let Some(hw) = self.slot_hw_reg[*s] {
                    let (ext, low3) = Self::hw_reg_enc(hw);
                    match op {
                        BinOp::Add | BinOp::Sub | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
                            self.emit_expr(lhs, func, name_to_idx);
                            let opc = match op {
                                BinOp::Add => 0x01,
                                BinOp::Sub => 0x29,
                                BinOp::BitAnd => 0x21,
                                BinOp::BitOr => 0x09,
                                _ => 0x31,
                            };
                            self.emit(&[0x48 | (ext << 2), opc, 0xC0 | (low3 << 3)]); // <op> rax, <hw>
                            return;
                        }
                        BinOp::Mul => {
                            self.emit_expr(lhs, func, name_to_idx);
                            self.emit(&[0x48 | ext, 0x0F, 0xAF, 0xC0 | low3]); // imul rax, <hw>
                            return;
                        }
                        _ => {}
                    }
                }
            }
        }

        if self.is_trivial_scalar(rhs, func) {
            self.emit_expr(lhs, func, name_to_idx);
            self.emit_trivial_into_rcx(rhs);
        } else if matches!(
            rhs,
            SirExpr::Binary {
                op: BinOp::BitAnd,
                lhs: _,
                rhs: _,
                ..
            } | SirExpr::Popcnt(_)
        ) && {
            let snap = self.code.len();
            self.emit_expr(lhs, func, name_to_idx);
            if self.try_emit_cheap_into_rcx(rhs, func) {
                true
            } else {
                self.code.truncate(snap);
                false
            }
        } {
            // `lhs` in `rax`, masked `rhs` (`movzx ecx, <hw>b/w`) directly in `rcx`!
        } else if self.scratch_depth < 2 && Self::expr_preserves_r10_r11(rhs) {
            let d = self.scratch_depth;
            let dst_low = if d == 0 { 2 } else { 3 }; // r10=2, r11=3
            let mut emitted_into_scratch = false;
            if let SirExpr::Blsr(inner) = lhs {
                if self.cpu.bmi1 {
                    if let SirExpr::Var(s) = inner.as_ref() {
                        if let Some(hw) = self.slot_hw_reg[*s] {
                            let (ext, low3) = Self::hw_reg_enc(hw);
                            let byte1 = if ext == 1 { 0xC2 } else { 0xE2 };
                            let byte2 = if d == 0 { 0xA8 } else { 0xA0 }; // ~vvvv: r10 -> 0xA8, r11 -> 0xA0
                            self.emit(&[0xC4, byte1, byte2, 0xF3, 0xC8 | low3]); // `blsr r10/r11, <hw>`!
                            emitted_into_scratch = true;
                        }
                    }
                }
            } else if let SirExpr::Binary {
                op: BinOp::Add,
                lhs: l1,
                rhs: l2,
                ..
            } = lhs
            {
                if let (SirExpr::Var(s1), SirExpr::Var(s2)) = (l1.as_ref(), l2.as_ref()) {
                    if !matches!(func.locals[*s1].ty, Type::Str | Type::Ref(_) | Type::Slice { .. })
                        && !matches!(func.locals[*s2].ty, Type::Str | Type::Ref(_) | Type::Slice { .. })
                    {
                        if let (Some(hw1), Some(hw2)) =
                            (self.slot_hw_reg[*s1], self.slot_hw_reg[*s2])
                        {
                            let (mut ext1, mut low1) = Self::hw_reg_enc(hw1);
                            let (mut ext2, mut low2) = Self::hw_reg_enc(hw2);
                            if low1 == 5 && low2 != 5 {
                                std::mem::swap(&mut ext1, &mut ext2);
                                std::mem::swap(&mut low1, &mut low2);
                            }
                            if low1 != 5 {
                                // Single 1-cycle 2-operand `lea r10/r11, [<hw1> + <hw2>]` (no disp, scale=1)!
                                self.emit(&[
                                    0x4C | (ext2 << 1) | ext1,
                                    0x8D,
                                    0x04 | (dst_low << 3),
                                    (low2 << 3) | low1,
                                ]);
                            } else {
                                self.emit(&[0x49 | (ext1 << 2), 0x89, 0xC0 | (low1 << 3) | dst_low]);
                                self.emit(&[0x49 | (ext2 << 2), 0x01, 0xC0 | (low2 << 3) | dst_low]);
                            }
                            emitted_into_scratch = true;
                        }
                    }
                }
            } else if let SirExpr::Var(s) = lhs {
                if !matches!(func.locals[*s].ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                    if let Some(hw) = self.slot_hw_reg[*s] {
                        let (ext, low3) = Self::hw_reg_enc(hw);
                        self.emit(&[0x49 | (ext << 2), 0x89, 0xC0 | (low3 << 3) | dst_low]); // `mov r10/r11, <hw>`!
                        emitted_into_scratch = true;
                    }
                }
            }
            if !emitted_into_scratch {
                self.emit_expr(lhs, func, name_to_idx);
                if d == 0 {
                    self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
                } else {
                    self.emit(&[0x49, 0x89, 0xC3]); // mov r11, rax
                }
            }
            self.scratch_depth = d + 1;
            self.emit_expr(rhs, func, name_to_idx);
            self.scratch_depth = d;

            // Direct 1-instruction commutative register op (`rax = rhs <op> r10/r11`)!
            let modrm_comm = if d == 0 { 0xD0 } else { 0xD8 };
            match op {
                BinOp::Add => {
                    self.emit(&[0x4C, 0x01, modrm_comm]);
                    return;
                }
                BinOp::BitAnd => {
                    self.emit(&[0x4C, 0x21, modrm_comm]);
                    return;
                }
                BinOp::BitOr => {
                    self.emit(&[0x4C, 0x09, modrm_comm]);
                    return;
                }
                BinOp::BitXor => {
                    self.emit(&[0x4C, 0x31, modrm_comm]);
                    return;
                }
                BinOp::Mul => {
                    self.emit(&[0x49, 0x0F, 0xAF, if d == 0 { 0xC2 } else { 0xC3 }]);
                    return;
                }
                _ => {
                    self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs)
                    self.emit(&[0x4C, 0x89, modrm_comm]); // mov rax, r10/r11 (lhs)
                }
            }
        } else {
            self.emit_expr(lhs, func, name_to_idx);
            self.code.push(0x50); // push rax (lhs)
            self.emit_expr(rhs, func, name_to_idx);
            self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs)
            self.code.push(0x58); // pop rax (lhs)
        }

        self.emit_scalar_op_rcx(op);
    }

    fn emit_div_trap_102(&mut self) {
        self.emit(&[0xBF, 102, 0, 0, 0]); // mov edi, 102
        self.emit_call_rt("__rt_exit");
        self.emit(&[0x0F, 0x0B]); // ud2 if the exit syscall unexpectedly returns
    }

    /// Execute `idiv` only after excluding both hardware trap conditions.
    /// On entry `rax` is the dividend and `rcx` is the divisor.
    fn emit_div_or_rem_guarded(&mut self, op: BinOp) {
        debug_assert!(matches!(op, BinOp::Div | BinOp::Rem));
        self.emit(&[0x48, 0x85, 0xC9, 0x0F, 0x84]); // test rcx, rcx; jz trap
        let jz_zero = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x48, 0x83, 0xF9, 0xFF, 0x0F, 0x85]); // cmp rcx, -1; jne divide
        let jne_divisor = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x48, 0xBA]);
        self.emit(&i64::MIN.to_le_bytes()); // rdx = MIN_I64
        self.emit(&[0x48, 0x39, 0xD0, 0x0F, 0x85]); // cmp rax, rdx; jne divide
        let jne_dividend = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        let trap = self.code.len();
        self.patch_rel32(jz_zero, trap);
        self.emit_div_trap_102();
        let divide = self.code.len();
        self.patch_rel32(jne_divisor, divide);
        self.patch_rel32(jne_dividend, divide);
        self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
        if op == BinOp::Rem {
            self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
        }
    }

    /// `div_or`/`mod_or`: evaluate a and b first, but emit the fallback
    /// expression only on the zero or signed-overflow path.
    fn emit_div_or_mod_or(
        &mut self,
        args: &[SirExpr],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
        rem: bool,
    ) {
        self.emit_expr(&args[0], func, name_to_idx);
        self.code.push(0x50); // push a
        self.emit(&[0x6A, 0x00]); // alignment qword while evaluating b
        self.emit_expr(&args[1], func, name_to_idx);
        self.emit_add_rsp_bytes(8); // discard alignment qword
        self.emit(&[0x48, 0x89, 0xC1, 0x58]); // rcx = b, rax = a
        self.emit(&[0x48, 0x85, 0xC9, 0x0F, 0x84]); // test rcx, rcx; jz fallback
        let jz_fallback = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x48, 0x83, 0xF9, 0xFF, 0x0F, 0x85]); // cmp rcx, -1; jne divide
        let jne_divisor = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x48, 0xBA]);
        self.emit(&i64::MIN.to_le_bytes());
        self.emit(&[0x48, 0x39, 0xD0, 0x0F, 0x84]); // cmp rax, rdx; je fallback
        let je_overflow = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        let divide = self.code.len();
        self.patch_rel32(jne_divisor, divide);
        self.emit(&[0x48, 0x99, 0x48, 0xF7, 0xF9]); // cqo; idiv rcx
        if rem {
            self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
        }
        let jmp_done = self.emit_jmp_placeholder();
        let fallback = self.code.len();
        self.patch_rel32(jz_fallback, fallback);
        self.patch_rel32(je_overflow, fallback);
        // The saved dividend and alignment slot are already released here.
        self.emit_expr(&args[2], func, name_to_idx);
        let done = self.code.len();
        self.patch_rel32(jmp_done, done);
    }

    fn emit_scalar_op_rcx(&mut self,op:BinOp) {
        match op {
            BinOp::Add => self.emit(&[0x48, 0x01, 0xC8]),    // add rax, rcx
            BinOp::Sub => self.emit(&[0x48, 0x29, 0xC8]),    // sub rax, rcx
            BinOp::Mul => self.emit(&[0x48, 0x0F, 0xAF, 0xC1]), // imul rax, rcx
            BinOp::Div => self.emit_div_or_rem_guarded(op),
            BinOp::SafeDiv => {
                // Total safe division `a /? b`: returns 0 if `b == 0` or `(a == MIN_I64 && b == -1)`!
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
            BinOp::Rem => self.emit_div_or_rem_guarded(op),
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

    fn emit_load_storage_word(&mut self,off:i32,count:usize){
        if count==8{self.emit_load_rax_rbp(off);}else{
            self.emit(&[0x31,0xC9]); // xor ecx, ecx
            for byte in (0..count).rev(){self.emit(&[0x48,0xC1,0xE1,0x08,0x0F,0xB6,0x85]);self.emit(&(-off+byte as i32).to_le_bytes());self.emit(&[0x48,0x09,0xC1]);}
            self.emit(&[0x48,0x89,0xC8]);
        }
    }

    fn emit_copy_aggregate_to_rsp(&mut self, slot: usize, bytes: usize, temp_qword: usize) {
        let words = bytes.div_ceil(8).max(1);
        // Keep the existing packed-tail and word-load order. Only the
        // destination changes: values are snapshotted in the call's temporary
        // area before any later argument is evaluated.
        for word in (0..words).rev() {
            let off = self.slot_rbp_off[slot] - word as i32 * 8;
            let count = bytes.saturating_sub(word * 8).min(8);
            self.emit_load_storage_word(off, count);
            self.emit_store_rax_rsp_disp((temp_qword + word) * 8);
        }
    }

    fn emit_materialize_aggregate(
        &mut self,
        arg: &SirExpr,
        bytes: usize,
        temp_qword: usize,
        func: &SirFunc,
        names: &HashMap<&str, usize>,
    ) {
        match arg {
            SirExpr::Var(slot) => self.emit_copy_aggregate_to_rsp(*slot, bytes, temp_qword),
            SirExpr::ArrayLit { slot, .. }
            | SirExpr::ArrayRepeat { slot, .. }
            | SirExpr::StructLit { slot, .. } => {
                self.emit_expr(arg, func, names);
                self.emit_copy_aggregate_to_rsp(*slot, bytes, temp_qword);
            }
            SirExpr::StdCall {
                func: StdFn::BlackBox,
                args,
            } if args.len() == 1 => {
                self.emit_materialize_aggregate(&args[0], bytes, temp_qword, func, names);
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                // Select remains lazy while its result is snapshotted. The
                // condition is evaluated once, before the selected arm.
                self.emit_expr(cond, func, names);
                let no = self.emit_jz_placeholder();
                self.emit_materialize_aggregate(then_val, bytes, temp_qword, func, names);
                let done = self.emit_jmp_placeholder();
                self.patch_rel32(no, self.code.len());
                self.emit_materialize_aggregate(else_val, bytes, temp_qword, func, names);
                self.patch_rel32(done, self.code.len());
            }
            _ => unreachable!("validated aggregate argument address form"),
        }
    }

    // Marshal by the checked callee shape, never by the syntax's rax value.
    // Aggregate constructors populate backing storage; their last scalar result
    // is NOT the by-value aggregate. Packed tail bytes are loaded individually
    // so frame padding cannot become an implicit initialized input byte.
    fn emit_push_argument(&mut self,arg:&SirExpr,shape:crate::sir_physical_abi::Class,func:&SirFunc,names:&HashMap<&str,usize>){
        use crate::sir_physical_abi::Class;
        if let Class::Aggregate {bytes}=shape {
            let slot=match arg{
                SirExpr::Var(s)=>*s,
                SirExpr::ArrayLit {slot,..}|SirExpr::ArrayRepeat {slot,..}|SirExpr::StructLit {slot,..}=>{self.emit_expr(arg,func,names);*slot},
                SirExpr::StdCall {func:StdFn::BlackBox,args}=>{self.emit_push_argument(&args[0],shape,func,names);return;},
                SirExpr::Select {cond,then_val,else_val}=>{
                    self.emit_expr(cond,func,names);self.emit(&[0x48,0x85,0xC0,0x0F,0x84]);let no=self.code.len();self.emit(&[0,0,0,0]);
                    self.emit_push_argument(then_val,shape,func,names);let done=self.emit_jmp_placeholder();self.patch_rel32(no,self.code.len());
                    self.emit_push_argument(else_val,shape,func,names);self.patch_rel32(done,self.code.len());return;
                },
                _=>unreachable!("validated aggregate argument address form"),
            };
            for word in (0..shape.words()).rev(){let off=self.slot_rbp_off[slot]-word as i32*8;let count=bytes.saturating_sub(word*8).min(8);
                self.emit_load_storage_word(off,count);self.code.push(0x50);
            }return;
        }
        self.emit_expr(arg,func,names);if shape==Class::View{self.code.push(0x52);}self.code.push(0x50);
    }

    fn emit_user_call(
        &mut self,
        func_name: &str,
        args: &[SirExpr],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        let no_leaf_arg_regs = !self
            .slot_hw_reg
            .iter()
            .any(|r| matches!(r, Some(HwReg::Rsi | HwReg::Rdi | HwReg::R8 | HwReg::R9)));

        // Verified callee signatures, not expression syntax, determine word
        // arity. In particular Select/BlackBox can return a two-word value.
        let arg_abi=self.parameter_abi.get(func_name).cloned().expect("verified callee ABI");

        // Fast path A: ANY 1-argument call needs zero stack push/pop (`mov rdi, rax` or fat-ptr `rdi/rsi`)!
        if args.len() == 1 && no_leaf_arg_regs && !matches!(arg_abi[0],crate::sir_physical_abi::Class::Aggregate {..}) {
            let is_fat_ptr=arg_abi[0]==crate::sir_physical_abi::Class::View;
            self.emit_expr(&args[0], func, name_to_idx);
            self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
            if is_fat_ptr {
                self.emit(&[0x48, 0x89, 0xD6]); // mov rsi, rdx
            }
            if let Some(&callee_idx) = name_to_idx.get(func_name) {
                self.emit_call_func(callee_idx);
            }
            return;
        }

        // Fast path B: Zero-push direct register argument setup when `<= 6` scalar args have no nested calls or `rsi`/`rdi` conflicts!
        let all_direct_scalars = arg_abi.iter().all(|c|*c==crate::sir_physical_abi::Class::Word) && args.len() <= 6
            && no_leaf_arg_regs
            && args.iter().all(|a| {
                matches!(
                    a,
                    SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_)
                ) || matches!(a, SirExpr::Var(s) if !matches!(func.locals[*s].ty, Type::Str | Type::Ref(_) | Type::Slice { .. } | Type::Array(_, _) | Type::Struct(_)))
            });

        if all_direct_scalars {
            let mov_arg_from_rax: [&[u8]; 6] = [
                &[0x48, 0x89, 0xC7], // mov rdi, rax
                &[0x48, 0x89, 0xC6], // mov rsi, rax
                &[0x48, 0x89, 0xC2], // mov rdx, rax
                &[0x48, 0x89, 0xC1], // mov rcx, rax
                &[0x49, 0x89, 0xC0], // mov r8, rax
                &[0x49, 0x89, 0xC1], // mov r9, rax
            ];
            for (idx, arg) in args.iter().enumerate() {
                self.emit_expr(arg, func, name_to_idx);
                self.emit(mov_arg_from_rax[idx]);
            }
            if let Some(&callee_idx) = name_to_idx.get(func_name) {
                self.emit_call_func(callee_idx);
            }
            return;
        }

        // General path (supports 2-qword fat-pointer `str` & `&[T]`/`&mut [T]` slices + arbitrary nested expressions!)
        let total_qwords: usize = arg_abi.iter().map(|c|c.words()).sum();
        let pad_qwords = usize::from(total_qwords > 6 && ((total_qwords - 6) & 1 == 1));

        use crate::sir_physical_abi::Class;

        // Materialize every argument from left to right before doing any ABI
        // pushes. The temporary area is 16-byte aligned and is released after
        // the call, so nested calls see the same balanced stack as before.
        let mut arg_offsets = Vec::with_capacity(arg_abi.len());
        let mut next_qword = 0usize;
        for &shape in &arg_abi {
            arg_offsets.push(next_qword);
            next_qword += shape.words();
        }
        let temp_bytes = next_qword.checked_mul(8).expect("call argument extent overflow");
        let temp_alloc = (temp_bytes + 15) & !15;
        self.emit_sub_rsp_bytes(temp_alloc);

        for (index, (arg, &shape)) in args.iter().zip(arg_abi.iter()).enumerate() {
            let temp_qword = arg_offsets[index];
            match shape {
                Class::Aggregate { bytes } => {
                    self.emit_materialize_aggregate(arg, bytes, temp_qword, func, name_to_idx);
                }
                Class::View => {
                    self.emit_expr(arg, func, name_to_idx);
                    self.emit_store_rax_rsp_disp(temp_qword * 8);
                    self.emit_store_rdx_rsp_disp((temp_qword + 1) * 8);
                }
                Class::Void => {}
                Class::Word => {
                    self.emit_expr(arg, func, name_to_idx);
                    self.emit_store_rax_rsp_disp(temp_qword * 8);
                }
            }
        }

        // Add alignment only after all nested argument evaluation. Thus the
        // temporary area does not change the stack alignment seen by nested
        // calls, while the final call retains the required 16-byte alignment.
        if pad_qwords > 0 {
            self.code.push(0x50);
        }

        // Only now marshal the snapshots. Reverse traversal is required for
        // the stack ABI, but it no longer controls expression evaluation.
        let mut pushed_qwords = 0usize;
        for (index, &shape) in arg_abi.iter().enumerate().rev() {
            let temp_qword = arg_offsets[index];
            match shape {
                Class::Aggregate { .. } => {
                    for word in (0..shape.words()).rev() {
                        // Each push moves rsp down by one qword. Compensate so
                        // the load still addresses the original temp slot.
                        self.emit_load_rax_rsp_disp((temp_qword + word) * 8 + (pushed_qwords + pad_qwords) * 8);
                        self.code.push(0x50);
                        pushed_qwords += 1;
                    }
                }
                Class::View => {
                    // View is (pointer, length), pushed length then pointer.
                    self.emit_load_rax_rsp_disp((temp_qword + 1) * 8 + (pushed_qwords + pad_qwords) * 8);
                    self.code.push(0x50);
                    pushed_qwords += 1;
                    self.emit_load_rax_rsp_disp(temp_qword * 8 + (pushed_qwords + pad_qwords) * 8);
                    self.code.push(0x50);
                    pushed_qwords += 1;
                }
                Class::Void => {}
                Class::Word => {
                    self.emit_load_rax_rsp_disp(temp_qword * 8 + (pushed_qwords + pad_qwords) * 8);
                    self.code.push(0x50);
                    pushed_qwords += 1;
                }
            }
        }

        // Pop up to 6 register qwords into rdi, rsi, rdx, rcx, r8, r9
        let pop_ops: [&[u8]; 6] = [&[0x5F], &[0x5E], &[0x5A], &[0x59], &[0x41, 0x58], &[0x41, 0x59]];
        let reg_count = pushed_qwords.min(6);
        for pop_op in pop_ops.iter().take(reg_count) {
            self.emit(pop_op);
        }
        let stack_qwords = pushed_qwords - reg_count;

        if let Some(&callee_idx) = name_to_idx.get(func_name) {
            self.emit_call_func(callee_idx);
        }

        // Remove stack arguments, the alignment pad, then the materialization
        // area in their actual stack order.
        self.emit_add_rsp_bytes(stack_qwords * 8);
        self.emit_add_rsp_bytes(pad_qwords * 8);
        self.emit_add_rsp_bytes(temp_alloc);
    }

    #[allow(clippy::too_many_arguments)]
    // ---- Phase-6b: deterministic multi-core `par_reduce` (fork + shared mmap) ----

    fn emit_load_rax_rsp(&mut self, off: usize) {
        // mov rax, [rsp + off]  (off < 128)
        self.emit(&[0x48, 0x8B, 0x44, 0x24, (off * 8) as u8]);
    }
    fn emit_store_rax_rsp(&mut self, off: usize) {
        // mov [rsp + off], rax
        self.emit(&[0x48, 0x89, 0x44, 0x24, (off * 8) as u8]);
    }

    // General call materialization needs rsp-relative slots larger than the
    // small par_reduce scratch area. Use disp32 when disp8 is insufficient.
    fn emit_load_rax_rsp_disp(&mut self, off: usize) {
        if off <= 127 {
            self.emit(&[0x48, 0x8B, 0x44, 0x24, off as u8]);
        } else {
            let disp = i32::try_from(off).expect("x86 rsp displacement exceeds i32");
            self.emit(&[0x48, 0x8B, 0x84, 0x24]);
            self.emit(&disp.to_le_bytes());
        }
    }

    fn emit_store_rax_rsp_disp(&mut self, off: usize) {
        if off <= 127 {
            self.emit(&[0x48, 0x89, 0x44, 0x24, off as u8]);
        } else {
            let disp = i32::try_from(off).expect("x86 rsp displacement exceeds i32");
            self.emit(&[0x48, 0x89, 0x84, 0x24]);
            self.emit(&disp.to_le_bytes());
        }
    }

    fn emit_store_rdx_rsp_disp(&mut self, off: usize) {
        if off <= 127 {
            self.emit(&[0x48, 0x89, 0x54, 0x24, off as u8]);
        } else {
            let disp = i32::try_from(off).expect("x86 rsp displacement exceeds i32");
            self.emit(&[0x48, 0x89, 0x94, 0x24]);
            self.emit(&disp.to_le_bytes());
        }
    }

    fn emit_sub_rsp_bytes(&mut self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        if bytes <= 127 {
            self.emit(&[0x48, 0x83, 0xEC, bytes as u8]);
        } else {
            let bytes = i32::try_from(bytes).expect("x86 stack allocation exceeds i32");
            self.emit(&[0x48, 0x81, 0xEC]);
            self.emit(&bytes.to_le_bytes());
        }
    }

    fn emit_add_rsp_bytes(&mut self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        if bytes <= 127 {
            self.emit(&[0x48, 0x83, 0xC4, bytes as u8]);
        } else {
            let bytes = i32::try_from(bytes).expect("x86 stack allocation exceeds i32");
            self.emit(&[0x48, 0x81, 0xC4]);
            self.emit(&bytes.to_le_bytes());
        }
    }

    fn emit_mov_rcx_rsp(&mut self, off: usize) {
        // mov rcx, [rsp + off]
        self.emit(&[0x48, 0x8B, 0x4C, 0x24, (off * 8) as u8]);
    }
    fn emit_store_rcx_rsp(&mut self, off: usize) {
        // mov [rsp + off], rcx
        self.emit(&[0x48, 0x89, 0x4C, 0x24, (off * 8) as u8]);
    }
    fn emit_cmp_rax_rsp(&mut self, off: usize) {
        // cmp rax, [rsp + off]  (rax - mem; opcode 0x3B, not 0x39)
        self.emit(&[0x48, 0x3B, 0x44, 0x24, (off * 8) as u8]);
    }
    fn emit_add_rax_rsp(&mut self, off: usize) {
        // add rax, [rsp + off]  (rax += mem; opcode 0x03, not 0x01)
        self.emit(&[0x48, 0x03, 0x44, 0x24, (off * 8) as u8]);
    }

    /// Emit `op rcx, rax` (combine the accumulator in `rcx` with the value in
    /// `rax`), leaving the result in `rcx`. `rcx` must already hold the
    /// accumulator and `rax` the new value. Correct 64-bit destination encodings.
    fn emit_op_combine(&mut self, op: ReduceOp) {
        match op {
            ReduceOp::Add => self.emit(&[0x48, 0x01, 0xC1]), // add rcx, rax
            ReduceOp::Mul => self.emit(&[0x48, 0x0F, 0xAF, 0xC8]), // imul rcx, rax
            ReduceOp::BitXor => self.emit(&[0x48, 0x31, 0xC1]), // xor rcx, rax
            ReduceOp::BitAnd => self.emit(&[0x48, 0x23, 0xC1]), // and rcx, rax
            ReduceOp::BitOr => self.emit(&[0x48, 0x09, 0xC1]), // or rcx, rax
            ReduceOp::Min => {
                self.emit(&[0x48, 0x39, 0xC1]); // cmp rcx, rax
                self.emit(&[0x48, 0x0F, 0x4F, 0xC8]); // cmovg rcx, rax
            }
            ReduceOp::Max => {
                self.emit(&[0x48, 0x39, 0xC1]); // cmp rcx, rax
                self.emit(&[0x48, 0x0F, 0x4C, 0xC8]); // cmovl rcx, rax
            }
        }
    }

    /// `lea rdi, [rsp + byte_offset]`. The PID table starts beyond the
    /// disp8 scratch area, so this helper deliberately uses disp32 there.
    fn emit_lea_rdi_rsp_byte(&mut self, byte_offset: usize) {
        let disp = i32::try_from(byte_offset).expect("parallel stack displacement exceeds i32");
        if byte_offset <= 127 {
            self.emit(&[0x48, 0x8D, 0x7C, 0x24, byte_offset as u8]);
        } else {
            self.emit(&[0x48, 0x8D, 0xBC, 0x24]);
            self.emit(&disp.to_le_bytes());
        }
    }

    /// With `rax = worker index`, form `rdi = &pid_table[index]`.
    fn emit_par_pid_ptr(&mut self) {
        self.emit_lea_rdi_rsp_byte(PAR_TABLE_BYTE_OFFSET);
        self.emit(&[0x48, 0x8D, 0x3C, 0xC7]); // lea rdi, [rdi + rax*8]
    }

    /// Zero the complete private PID table before the first fork.
    fn emit_par_zero_pid_table(&mut self) {
        self.emit_lea_rdi_rsp_byte(PAR_TABLE_BYTE_OFFSET);
        self.emit(&[0x31, 0xC0]); // xor eax, eax
        self.emit(&[0xB9, PAR_MAX_WORKERS as u8, 0, 0, 0]); // mov ecx, 64
        self.emit(&[0xFC, 0xF3, 0x48, 0xAB]); // cld; rep stosq
        self.emit(&[0x0F, 0xAE, 0xF0]); // mfence: zeroed PID table precedes fork
    }

    /// Form `rdi = BASE + worker_index * PAR_RECORD_STRIDE` for the worker
    /// index in `rax`. The mapping is page-aligned and records are 16 bytes,
    /// so both the payload and its following validity qword are aligned.
    fn emit_par_record_ptr(&mut self, base_slot: usize) {
        self.emit(&[0x48, 0xC7, 0xC1, PAR_RECORD_STRIDE as u8, 0, 0, 0]);
        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx
        self.emit_add_rax_rsp(base_slot);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
    }

    /// Form the aligned validity-qword address for the worker index in `rax`.
    fn emit_par_valid_ptr(&mut self, base_slot: usize) {
        self.emit_par_record_ptr(base_slot);
        self.emit(&[0x48, 0x83, 0xC7, PAR_VALID_OFFSET as u8]);
    }

    /// Explicitly zero both qwords of every shared record before the first
    /// fork. Anonymous mmap is zero-filled already, but doing this here makes
    /// the publication protocol independent of that implementation detail.
    fn emit_par_zero_records(&mut self, base_slot: usize, n_slot: usize) {
        self.emit_load_rax_rsp(n_slot);
        self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (N)
        self.emit(&[0x48, 0x01, 0xC9]); // add rcx, rcx (2*N qwords)
        self.emit_load_rax_rsp(base_slot);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit(&[0x31, 0xC0, 0xFC, 0xF3, 0x48, 0xAB]); // rep stosq
        self.emit(&[0x0F, 0xAE, 0xF0]); // mfence: zeroed records precede fork
    }

    /// Store a parent-only completion state in `pid_table[i]`. After a join,
    /// 1 means a clean exit with a valid marker, -1 means a lost chunk, and
    /// the original zero means that no child was spawned for the chunk.
    fn emit_par_set_pid_status(&mut self, i_slot: usize, scratch_slot: usize, value: i64) {
        self.emit_mov_rax_imm(value);
        self.emit_store_rax_rsp(scratch_slot);
        self.emit_load_rax_rsp(i_slot);
        self.emit_par_pid_ptr();
        self.emit_load_rax_rsp(scratch_slot);
        self.emit(&[0x48, 0x89, 0x07]); // mov [rdi], rax
    }

    /// Compute `[cs, ce)` for worker `i` from cached parallel parameters. No
    /// source expression is evaluated here, including during serial recovery.
    fn emit_par_chunk_bounds(
        &mut self,
        i_slot: usize,
        chunk_slot: usize,
        len_slot: usize,
        start_slot: usize,
        cs_slot: usize,
        ce_slot: usize,
    ) {
        // cs = start + min(i * chunk, LEN).
        self.emit_load_rax_rsp(i_slot);
        self.emit_mov_rcx_rsp(chunk_slot);
        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx
        self.emit_mov_rcx_rsp(len_slot);
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cmova rax, rcx
        self.emit_add_rax_rsp(start_slot);
        self.emit_store_rax_rsp(cs_slot);

        // ce = start + min((i + 1) * chunk, LEN). A carry in the
        // unsigned product selects LEN, avoiding an overflowing product.
        self.emit_load_rax_rsp(i_slot);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_mov_rcx_rsp(chunk_slot);
        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx
        self.emit(&[0x0F, 0x82]); // jc use_len
        let ce_use_len = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_mov_rcx_rsp(len_slot);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cmova rax, rcx
        self.emit_add_rax_rsp(start_slot);
        self.emit_store_rax_rsp(ce_slot);
        let ce_done = self.emit_jmp_placeholder();
        let use_len = self.code.len();
        self.patch_rel32(ce_use_len, use_len);
        self.emit_load_rax_rsp(len_slot);
        self.emit_add_rax_rsp(start_slot);
        self.emit_store_rax_rsp(ce_slot);
        let ce_ready = self.code.len();
        self.patch_rel32(ce_done, ce_ready);
    }

    /// Join each recorded child by its exact PID and classify its shared
    /// record. The helper retries EINTR inside `__rt_scope_wait_exact`; each
    /// recorded PID is passed to wait4 once logically, never with pid -1.
    ///
    /// Only a successful exact wait with WIFEXITED, exit status zero, and
    /// `marker == PAR_VALID_QWORD` is genuine. Every other outcome marks the
    /// chunk lost. In particular, a wait error does not authorize a marker
    /// read. The parent-only table then drives serial recovery without
    /// re-evaluating cached operands or combining a lost child's payload.
    fn emit_par_join_recorded(
        &mut self,
        n_slot: usize,
        i_slot: usize,
        status_slot: usize,
        base_slot: usize,
    ) {
        let mut advance = Vec::new();
        let mut lost = Vec::new();
        let mut exited = Vec::new();
        let mut join_done = Vec::new();
        macro_rules! jcc {
            ($op:expr, $to:expr) => {{
                self.emit($op);
                $to.push(self.code.len());
                self.emit(&[0, 0, 0, 0]);
            }};
        }
        macro_rules! jmp {
            ($to:expr) => {{
                let p = self.emit_jmp_placeholder();
                $to.push(p);
            }};
        }

        self.emit(&[0x31, 0xC0]); // i = 0
        self.emit_store_rax_rsp(i_slot);
        let loop_pos = self.code.len();
        self.emit_load_rax_rsp(i_slot);
        self.emit_mov_rcx_rsp(n_slot);
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
        jcc!(&[0x0F, 0x8D], join_done); // jge join_done

        self.emit_load_rax_rsp(i_slot);
        self.emit_par_pid_ptr();
        self.emit(&[0x48, 0x8B, 0x07]); // mov rax, [rdi] (recorded PID)
        self.emit(&[0x48, 0x85, 0xC0]);
        jcc!(&[0x0F, 0x84], advance); // unspawned chunk
        self.emit(&[0x48, 0x83, 0xF8, 0x01]);
        jcc!(&[0x0F, 0x8C], lost); // invalid recorded PID
        self.emit(&[0x48, 0x81, 0xF8, 0xFF, 0xFF, 0xFF, 0x7F]);
        jcc!(&[0x0F, 0x8F], lost);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax

        // wait4(exact_pid) is the happens-before edge for the shared record:
        // the child's payload store precedes its valid store, and only after
        // this exact wait may the parent read that validity qword.
        self.emit_call_rt("__rt_scope_wait_exact");
        self.emit_store_rax_rsp(status_slot);
        self.emit(&[0x48, 0x85, 0xC0]);
        jcc!(&[0x0F, 0x88], lost); // wait error: lost chunk, no marker read
        self.emit(&[0x48, 0x3D, 0xFF, 0xFF, 0, 0]);
        jcc!(&[0x0F, 0x87], lost); // malformed wide status

        // Linux wait status: WIFEXITED is (status & 0x7f) == 0. All
        // signaled, stopped, continued, and malformed statuses are lost.
        self.emit(&[0x89, 0xC1]); // mov ecx, eax
        self.emit(&[0x83, 0xE1, 0x7F]);
        self.emit(&[0x85, 0xC9]);
        jcc!(&[0x0F, 0x84], exited);
        jmp!(lost);

        let exited_pos = self.code.len();
        for p in exited { self.patch_rel32(p, exited_pos); }
        // The low status byte must be zero for a genuine exited child, and
        // the exit code itself must be zero. No marker read occurs on either
        // failing branch.
        self.emit(&[0x89, 0xC1]); // mov ecx, eax
        self.emit(&[0x81, 0xE1, 0xFF, 0, 0, 0]);
        jcc!(&[0x0F, 0x85], lost);
        self.emit(&[0x89, 0xC2]); // mov edx, eax
        self.emit(&[0xC1, 0xEA, 0x08]); // shr edx, 8
        self.emit(&[0x85, 0xD2]);
        jcc!(&[0x0F, 0x85], lost); // nonzero exit

        // This is the sole marker read in the join. It is dominated by the
        // successful exact wait above, establishing happens-before through
        // wait4 for the child's complete payload and aligned valid store.
        self.emit(&[0x0F, 0xAE, 0xF0]); // mfence before the shared read
        self.emit_load_rax_rsp(i_slot);
        self.emit_par_valid_ptr(base_slot);
        self.emit(&[0x48, 0x8B, 0x07]); // mov rax, [rdi] (validity)
        self.emit_mov_rcx_imm(PAR_VALID_QWORD as i64);
        self.emit(&[0x48, 0x39, 0xC8]);
        jcc!(&[0x0F, 0x85], lost); // missing or invalid marker
        self.emit_par_set_pid_status(i_slot, status_slot, 1);
        jmp!(advance);

        let lost_pos = self.code.len();
        for p in lost { self.patch_rel32(p, lost_pos); }
        self.emit_par_set_pid_status(i_slot, status_slot, -1);

        let advance_pos = self.code.len();
        for p in advance { self.patch_rel32(p, advance_pos); }
        self.emit_load_rax_rsp(i_slot);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]); // i++
        self.emit_store_rax_rsp(i_slot);
        self.emit_load_rax_rsp(i_slot);
        self.emit_mov_rcx_rsp(n_slot);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x0F, 0x82]); // jb loop_pos
        let back = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.patch_rel32(back, loop_pos);

        let done_pos = self.code.len();
        for p in join_done { self.patch_rel32(p, done_pos); }
    }

    /// Deterministic multi-core `par_for` with exact-PID joins and tracked
    /// serial resume. Bounds are evaluated once in the parent, in source order
    /// (`start` then `end`). Each shared record contains a chunk-start payload
    /// and a validity qword; valid chunks are skipped during recovery, while
    /// lost or unspawned chunks are run serially from the cached bounds.
    fn emit_fork_par_for(
        &mut self,
        iter_slot: usize,
        start: &SirExpr,
        end: &SirExpr,
        body: &[SirStmt],
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        const PF_N: usize = 0;
        const PF_LEN: usize = 1;
        const PF_START: usize = 2;
        const PF_END: usize = 3;
        const PF_I: usize = 4;
        const PF_CS: usize = 5;
        const PF_CE: usize = 6;
        const PF_CHUNK: usize = 7;
        const PF_STATUS: usize = 8;
        const PF_BASE: usize = 9;
        const PF_OFF: usize = 10;

        self.emit_sub_rsp_bytes(PAR_FRAME_QWORDS * 8);
        // These are the only emissions of the source bounds. Both the parallel
        // and every recovery path below use these cached qwords.
        self.emit_expr(start, func, name_to_idx);
        self.emit_store_rax_rsp(PF_START);
        self.emit_expr(end, func, name_to_idx);
        self.emit_store_rax_rsp(PF_END);

        let mut serial_jumps = Vec::new();
        self.emit_load_rax_rsp(PF_START);
        self.emit_cmp_rax_rsp(PF_END);
        self.emit(&[0x0F, 0x8D]); // jge serial (empty/reversed)
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        self.emit_load_rax_rsp(PF_END);
        self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax
        self.emit_load_rax_rsp(PF_START);
        self.emit(&[0x48, 0x2B, 0xD0]); // sub rdx, rax
        self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
        self.emit_store_rax_rsp(PF_LEN);
        self.emit(&[0x48, 0x85, 0xC0]); // also reject a wrapped length
        self.emit(&[0x0F, 0x8E]); // jle serial
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        self.emit_call_rt("__rt_sched_workers");
        // cmov does not set flags; compare immediately before each move.
        self.emit(&[0x48, 0xC7, 0xC1, 0x01, 0, 0, 0]); // mov rcx, 1
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (rax <= 1)
        self.emit(&[0x48, 0x0F, 0x4E, 0xC1]); // cmovle rax, rcx
        self.emit(&[0x48, 0xC7, 0xC1, PAR_MAX_WORKERS as u8, 0, 0, 0]);
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (rax > 64)
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cmova rax, rcx (cap at 64)
        self.emit_store_rax_rsp(PF_N);
        // Empty chunks are not useful and keeping the index products within
        // the positive range length avoids an unnecessary empty worker.
        self.emit_load_rax_rsp(PF_N);
        self.emit_mov_rcx_rsp(PF_LEN);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cmova rax, rcx
        self.emit_store_rax_rsp(PF_N);

        // chunk = ceil(LEN / N), using quotient + remainder so LEN + N - 1
        // cannot overflow for a large positive range.
        self.emit_load_rax_rsp(PF_LEN);
        self.emit(&[0x31, 0xD2]); // xor edx, edx
        self.emit_mov_rcx_rsp(PF_N);
        self.emit(&[0x48, 0xF7, 0xF9]); // idiv rcx
        self.emit_store_rax_rsp(PF_CHUNK);
        self.emit(&[0x48, 0x85, 0xD2]); // test rdx, rdx
        self.emit(&[0x0F, 0x84]); // jz no_remainder
        let no_remainder = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_load_rax_rsp(PF_CHUNK);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(PF_CHUNK);
        let after_chunk = self.code.len();
        self.patch_rel32(no_remainder, after_chunk);

        // N payload qwords and N validity qwords share the same 16-byte record
        // layout as par_reduce. mmap failure needs no child cleanup and uses
        // the cached source bounds for the whole serial loop.
        self.emit_load_rax_rsp(PF_N);
        self.emit(&[0x48, 0xC7, 0xC1, PAR_RECORD_STRIDE as u8, 0, 0, 0]);
        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx (N * 16)
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit_call_rt("__rt_sched_mmap");
        self.emit_store_rax_rsp(PF_BASE);
        self.emit(&[0x48, 0x85, 0xC0]);
        self.emit(&[0x0F, 0x88]); // js serial
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        // Zero both qwords in every record and the private PID table before
        // the first fork. The table is never shared with a child.
        self.emit_par_zero_records(PF_BASE, PF_N);
        self.emit_par_zero_pid_table();
        self.emit(&[0x31, 0xC0]);
        self.emit_store_rax_rsp(PF_I);

        let fork_loop = self.code.len();
        self.emit_par_chunk_bounds(PF_I, PF_CHUNK, PF_LEN, PF_START, PF_CS, PF_CE);
        self.emit_load_rax_rsp(PF_I);
        self.emit(&[0x48, 0xC7, 0xC1, PAR_RECORD_STRIDE as u8, 0, 0, 0]);
        self.emit(&[0x48, 0xF7, 0xE1]); // byte offset = i * 16
        self.emit_store_rax_rsp(PF_OFF);

        // fork_registered records a positive PID in the parent's private slot
        // before the next iteration. A child returns zero and never enters the
        // parent loop.
        self.emit_load_rax_rsp(PF_I);
        self.emit_par_pid_ptr();
        self.emit_call_rt("__rt_scope_fork_registered");
        self.emit(&[0x48, 0x85, 0xC0]);
        self.emit(&[0x0F, 0x84]); // jz child
        let child_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x0F, 0x88]); // js fork_error
        let fork_error_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        // Confirm that the helper actually published the PID it returned. A
        // missing/mismatched record is handled as a lost spawn, while any
        // recorded PID remains eligible for the exact join below.
        self.emit_store_rax_rsp(PF_STATUS);
        self.emit_load_rax_rsp(PF_I);
        self.emit_par_pid_ptr();
        self.emit(&[0x48, 0x8B, 0x07]);
        self.emit_cmp_rax_rsp(PF_STATUS);
        self.emit(&[0x0F, 0x85]); // jne record_failure
        let record_failure_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        // Parent: advance only after the exact PID has been recorded.
        self.emit_load_rax_rsp(PF_I);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(PF_I);
        self.emit_load_rax_rsp(PF_I);
        self.emit_mov_rcx_rsp(PF_N);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x0F, 0x82]); // jb fork_loop
        let parent_more = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.patch_rel32(parent_more, fork_loop);
        let parent_join = self.emit_jmp_placeholder();

        // Child: run exactly this worker's half-open chunk, then publish its
        // completion record. The payload is the chunk start; it is not a
        // reduction result and is never used to skip a lost chunk.
        let child_pos = self.code.len();
        self.patch_rel32(child_jump, child_pos);
        self.emit_load_rax_rsp(PF_CS);
        self.store_rax_slot(iter_slot);
        self.loop_stack.push(LoopLabels {
            pushed_end: false,
            break_patches: Vec::new(),
            continue_target: None,
            continue_patches: Vec::new(),
        });
        let child_loop = self.code.len();
        self.load_rax_slot(iter_slot);
        self.emit_cmp_rax_rsp(PF_CE);
        self.emit(&[0x0F, 0x8D]); // jge child_done
        let child_done_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        for stmt in body {
            self.emit_stmt(stmt, func, name_to_idx);
        }
        let child_step = self.code.len();
        self.inc_slot(iter_slot);
        let child_back = self.emit_jmp_placeholder();
        self.patch_rel32(child_back, child_loop);
        let child_done = self.code.len();
        self.patch_rel32(child_done_jump, child_done);
        let labels = self.loop_stack.pop().unwrap();
        for p in labels.continue_patches { self.patch_rel32(p, child_step); }
        for p in labels.break_patches { self.patch_rel32(p, child_done); }

        // Fully write the payload before publishing marker=valid with one
        // aligned qword store. PAR_VALID_QWORD is the documented constant 1.
        self.emit_load_rax_rsp(PF_BASE);
        self.emit_add_rax_rsp(PF_OFF);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (payload address)
        self.emit_load_rax_rsp(PF_CS);
        self.emit_call_rt("__rt_sched_store");
        self.emit_load_rax_rsp(PF_BASE);
        self.emit_add_rax_rsp(PF_OFF);
        self.emit(&[0x48, 0x83, 0xC0, PAR_VALID_OFFSET as u8]);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (valid address)
        self.emit(&[0x0F, 0xAE, 0xF0]); // mfence: payload precedes valid
        self.emit(&[0x48, 0xC7, 0x07, PAR_VALID_QWORD as u8, 0, 0, 0]);
        self.emit(&[0x48, 0x31, 0xFF]); // exit(0)
        self.emit_call_rt("__rt_exit");
        self.emit(&[0x0F, 0x0B]);

        // A failed fork leaves this slot empty. Join all earlier recorded
        // children; the resume loop below serially covers this and every
        // later unspawned chunk without evaluating start/end again.
        let join_pos = self.code.len();
        self.patch_rel32(parent_join, join_pos);
        self.patch_rel32(fork_error_jump, join_pos);
        self.patch_rel32(record_failure_jump, join_pos);
        self.emit_par_join_recorded(PF_N, PF_I, PF_STATUS, PF_BASE);

        // Tracked resume: table entries are 1 for genuine completed chunks,
        // -1 for lost children, and zero for unspawned chunks. Only the latter
        // two execute the body serially, in source order.
        self.emit(&[0x31, 0xC0]);
        self.emit_store_rax_rsp(PF_I);
        let resume_loop = self.code.len();
        self.emit_load_rax_rsp(PF_I);
        self.emit_mov_rcx_rsp(PF_N);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x0F, 0x8D]); // jge resume_done
        let resume_done_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_par_chunk_bounds(PF_I, PF_CHUNK, PF_LEN, PF_START, PF_CS, PF_CE);
        self.emit_load_rax_rsp(PF_I);
        self.emit_par_pid_ptr();
        self.emit(&[0x48, 0x8B, 0x07]); // parent-only completion state
        self.emit(&[0x48, 0x83, 0xF8, 0x01]);
        self.emit(&[0x0F, 0x84]); // je resume_next (genuine partial)
        let valid_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_serial_par_for_cached(
            iter_slot,
            body,
            ParForStackSlots { start: PF_CS, end: PF_CE },
            func,
            name_to_idx,
        );
        let resume_next = self.code.len();
        self.patch_rel32(valid_jump, resume_next);
        self.emit_load_rax_rsp(PF_I);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(PF_I);
        let resume_back = self.emit_jmp_placeholder();
        self.patch_rel32(resume_back, resume_loop);
        let resume_done = self.code.len();
        self.patch_rel32(resume_done_jump, resume_done);

        // Setup failures (empty range, bad length, or mmap failure) use the
        // original whole-range serial form. Normal tracked resume jumps over
        // this block so it cannot execute a second copy of valid chunks.
        let after_resume = self.emit_jmp_placeholder();
        let serial = self.code.len();
        for p in serial_jumps { self.patch_rel32(p, serial); }
        self.emit_serial_par_for_cached(
            iter_slot,
            body,
            ParForStackSlots { start: PF_START, end: PF_END },
            func,
            name_to_idx,
        );
        let done = self.code.len();
        self.patch_rel32(after_resume, done);
        self.emit_add_rsp_bytes(PAR_FRAME_QWORDS * 8);
    }

    /// Serial `par_for` recovery using only cached bounds. The implicit loop
    /// context gives `break` and `continue` their normal range-loop meaning.
    fn emit_serial_par_for_cached(
        &mut self,
        iter_slot: usize,
        body: &[SirStmt],
        slots: ParForStackSlots,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        self.emit_load_rax_rsp(slots.start);
        self.store_rax_slot(iter_slot);
        self.loop_stack.push(LoopLabels {
            pushed_end: false,
            break_patches: Vec::new(),
            continue_target: None,
            continue_patches: Vec::new(),
        });
        let head = self.code.len();
        self.load_rax_slot(iter_slot);
        self.emit_cmp_rax_rsp(slots.end);
        self.emit(&[0x0F, 0x8D]); // jge exit
        let exit_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        for stmt in body {
            self.emit_stmt(stmt, func, name_to_idx);
        }
        let step = self.code.len();
        self.inc_slot(iter_slot);
        let back = self.emit_jmp_placeholder();
        self.patch_rel32(back, head);
        let exit = self.code.len();
        self.patch_rel32(exit_jump, exit);
        let labels = self.loop_stack.pop().unwrap();
        for p in labels.continue_patches { self.patch_rel32(p, step); }
        for p in labels.break_patches { self.patch_rel32(p, exit); }
    }

    /// Deterministic multi-core `par_reduce` with exact-PID recovery. The
    /// shared mapping contains interleaved `(payload, valid)` qword records;
    /// see `par_threads_x86.rs` for the layout and publication constant.
    fn emit_fork_par_reduce(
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
        const P6_N: usize = 0;
        const P6_BASE: usize = 1;
        const P6_LEN: usize = 2;
        const P6_INIT: usize = 3;
        const P6_I: usize = 4;
        const P6_CS: usize = 5;
        const P6_CE: usize = 6;
        const P6_OFF: usize = 7; // byte offset = worker index * 16
        const P6_ACC: usize = 8;
        const P6_CHUNK: usize = 9;
        const P6_START: usize = 10;
        const P6_END: usize = 11;
        const P6_STATUS: usize = 12;

        self.emit_sub_rsp_bytes(PAR_FRAME_QWORDS * 8);
        // Source order and exactly-once evaluation are part of the fallback
        // contract: start -> end -> init, including mmap/fork/join recovery.
        self.emit_expr(start, func, name_to_idx);
        self.emit_store_rax_rsp(P6_START);
        self.emit_expr(end, func, name_to_idx);
        self.emit_store_rax_rsp(P6_END);
        self.emit_expr(init, func, name_to_idx);
        self.emit_store_rax_rsp(P6_INIT);

        let mut serial_jumps = Vec::new();
        self.emit_load_rax_rsp(P6_START);
        self.emit_cmp_rax_rsp(P6_END);
        self.emit(&[0x0F, 0x8D]); // jge serial (empty/reversed)
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        self.emit_load_rax_rsp(P6_END);
        self.emit(&[0x48, 0x89, 0xC2]);
        self.emit_load_rax_rsp(P6_START);
        self.emit(&[0x48, 0x2B, 0xD0]);
        self.emit(&[0x48, 0x89, 0xD0]);
        self.emit_store_rax_rsp(P6_LEN);
        self.emit(&[0x48, 0x85, 0xC0]);
        self.emit(&[0x0F, 0x8E]); // jle serial (wrapped length)
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        self.emit_call_rt("__rt_sched_workers");
        // cmov does not set flags; compare immediately before each move.
        self.emit(&[0x48, 0xC7, 0xC1, 0x01, 0, 0, 0]);
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (rax <= 1)
        self.emit(&[0x48, 0x0F, 0x4E, 0xC1]); // cmovle rax, rcx
        self.emit(&[0x48, 0xC7, 0xC1, PAR_MAX_WORKERS as u8, 0, 0, 0]);
        self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (rax > 64)
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cmova rax, rcx
        self.emit_store_rax_rsp(P6_N);
        self.emit_load_rax_rsp(P6_N);
        self.emit_mov_rcx_rsp(P6_LEN);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]); // cap N to LEN
        self.emit_store_rax_rsp(P6_N);

        // Overflow-safe ceil(LEN / N).
        self.emit_load_rax_rsp(P6_LEN);
        self.emit(&[0x31, 0xD2]);
        self.emit_mov_rcx_rsp(P6_N);
        self.emit(&[0x48, 0xF7, 0xF9]); // idiv rcx
        self.emit_store_rax_rsp(P6_CHUNK);
        self.emit(&[0x48, 0x85, 0xD2]);
        self.emit(&[0x0F, 0x84]); // jz no_remainder
        let no_remainder = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_load_rax_rsp(P6_CHUNK);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(P6_CHUNK);
        let after_chunk = self.code.len();
        self.patch_rel32(no_remainder, after_chunk);

        // One record per worker: payload qword followed by its aligned valid
        // qword. mmap failure needs no child cleanup and uses cached operands.
        self.emit_load_rax_rsp(P6_N);
        self.emit(&[0x48, 0xC7, 0xC1, PAR_RECORD_STRIDE as u8, 0, 0, 0]);
        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx (N * 16)
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit_call_rt("__rt_sched_mmap");
        self.emit_store_rax_rsp(P6_BASE);
        self.emit(&[0x48, 0x85, 0xC0]);
        self.emit(&[0x0F, 0x88]); // js serial
        serial_jumps.push(self.code.len());
        self.emit(&[0, 0, 0, 0]);

        // Zero both qwords in every shared record and the private PID table
        // before the first fork. The table is never shared with a child.
        self.emit_par_zero_records(P6_BASE, P6_N);
        self.emit_par_zero_pid_table();
        self.emit(&[0x31, 0xC0]);
        self.emit_store_rax_rsp(P6_I);

        let fork_loop = self.code.len();
        // cs = start + min(i * chunk, LEN).
        self.emit_load_rax_rsp(P6_I);
        self.emit_mov_rcx_rsp(P6_CHUNK);
        self.emit(&[0x48, 0xF7, 0xE1]);
        self.emit_mov_rcx_rsp(P6_LEN);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]);
        self.emit_add_rax_rsp(P6_START);
        self.emit_store_rax_rsp(P6_CS);
        // ce = start + min((i + 1) * chunk, LEN), with carry clamping.
        self.emit_load_rax_rsp(P6_I);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_mov_rcx_rsp(P6_CHUNK);
        self.emit(&[0x48, 0xF7, 0xE1]);
        self.emit(&[0x0F, 0x82]); // jc use_len
        let ce_use_len = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_mov_rcx_rsp(P6_LEN);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x48, 0x0F, 0x47, 0xC1]);
        self.emit_add_rax_rsp(P6_START);
        self.emit_store_rax_rsp(P6_CE);
        let ce_done = self.emit_jmp_placeholder();
        let use_len = self.code.len();
        self.patch_rel32(ce_use_len, use_len);
        self.emit_load_rax_rsp(P6_LEN);
        self.emit_add_rax_rsp(P6_START);
        self.emit_store_rax_rsp(P6_CE);
        let ce_ready = self.code.len();
        self.patch_rel32(ce_done, ce_ready);
        self.emit_load_rax_rsp(P6_I);
        self.emit(&[0x48, 0xC7, 0xC1, PAR_RECORD_STRIDE as u8, 0, 0, 0]);
        self.emit(&[0x48, 0xF7, 0xE1]);
        self.emit_store_rax_rsp(P6_OFF);

        self.emit_load_rax_rsp(P6_I);
        self.emit_par_pid_ptr();
        self.emit_call_rt("__rt_scope_fork_registered");
        self.emit(&[0x48, 0x85, 0xC0]);
        self.emit(&[0x0F, 0x84]); // jz child
        let child_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x0F, 0x88]); // js fork_error
        let fork_error_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_store_rax_rsp(P6_STATUS);
        self.emit_load_rax_rsp(P6_I);
        self.emit_par_pid_ptr();
        self.emit(&[0x48, 0x8B, 0x07]);
        self.emit_cmp_rax_rsp(P6_STATUS);
        self.emit(&[0x0F, 0x85]); // jne record_failure
        let record_failure_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        // Parent advances only after the exact PID record has been confirmed.
        self.emit_load_rax_rsp(P6_I);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(P6_I);
        self.emit_load_rax_rsp(P6_I);
        self.emit_mov_rcx_rsp(P6_N);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x0F, 0x82]); // jb fork_loop
        let parent_more = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.patch_rel32(parent_more, fork_loop);
        let parent_join = self.emit_jmp_placeholder();

        // Child computes a complete private accumulator, then publishes one
        // payload qword followed by one aligned valid-marker qword.
        let child_pos = self.code.len();
        self.patch_rel32(child_jump, child_pos);
        let identity = match op {
            ReduceOp::Add | ReduceOp::BitXor | ReduceOp::BitOr => 0,
            ReduceOp::Mul => 1,
            ReduceOp::BitAnd => -1,
            ReduceOp::Min => i64::MAX,
            ReduceOp::Max => i64::MIN,
        };
        self.emit_mov_rax_imm(identity);
        self.emit_store_rax_rsp(P6_ACC);
        self.emit_load_rax_rsp(P6_CS);
        self.store_rax_slot(iter_slot);
        let child_loop = self.code.len();
        self.load_rax_slot(iter_slot);
        self.emit_cmp_rax_rsp(P6_CE);
        self.emit(&[0x0F, 0x8D]); // jge child_done
        let child_done_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_expr(body_expr, func, name_to_idx);
        self.emit_mov_rcx_rsp(P6_ACC);
        self.emit_op_combine(op);
        self.emit_store_rcx_rsp(P6_ACC);
        self.inc_slot(iter_slot);
        let child_back = self.emit_jmp_placeholder();
        self.patch_rel32(child_back, child_loop);
        let child_done = self.code.len();
        self.patch_rel32(child_done_jump, child_done);
        // payload = BASE + worker_index * 16
        self.emit_load_rax_rsp(P6_BASE);
        self.emit_add_rax_rsp(P6_OFF);
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit_load_rax_rsp(P6_ACC);
        self.emit_call_rt("__rt_sched_store");
        // valid = BASE + worker_index * 16 + 8; one aligned qword store.
        self.emit_load_rax_rsp(P6_BASE);
        self.emit_add_rax_rsp(P6_OFF);
        self.emit(&[0x48, 0x83, 0xC0, PAR_VALID_OFFSET as u8]);
        self.emit(&[0x48, 0x89, 0xC7]);
        self.emit(&[0x0F, 0xAE, 0xF0]); // mfence: payload precedes valid
        self.emit(&[0x48, 0xC7, 0x07, PAR_VALID_QWORD as u8, 0, 0, 0]);
        self.emit(&[0x48, 0x31, 0xFF]); // exit(0)
        self.emit_call_rt("__rt_exit");
        self.emit(&[0x0F, 0x0B]);

        // A failed fork leaves this slot empty. Join all earlier recorded
        // children; the combine loop below serially covers this and every
        // later unspawned chunk without evaluating the cached operands again.
        let join_pos = self.code.len();
        self.patch_rel32(parent_join, join_pos);
        self.patch_rel32(fork_error_jump, join_pos);
        self.patch_rel32(record_failure_jump, join_pos);
        self.emit_par_join_recorded(P6_N, P6_I, P6_STATUS, P6_BASE);

        // Fold INIT once, then visit chunks in source order. A genuine record
        // contributes only its published payload. A lost or unspawned chunk is
        // recomputed serially directly into the current accumulator; its old
        // payload is never read or combined.
        self.emit_load_rax_rsp(P6_INIT);
        self.emit_store_rax_rsp(P6_ACC);
        self.emit(&[0x31, 0xC0]);
        self.emit_store_rax_rsp(P6_I);
        let combine_loop = self.code.len();
        self.emit_load_rax_rsp(P6_I);
        self.emit_mov_rcx_rsp(P6_N);
        self.emit(&[0x48, 0x39, 0xC8]);
        self.emit(&[0x0F, 0x8D]); // jge combine_done
        let combine_done_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit_par_chunk_bounds(P6_I, P6_CHUNK, P6_LEN, P6_START, P6_CS, P6_CE);
        self.emit_load_rax_rsp(P6_I);
        self.emit_par_pid_ptr();
        self.emit(&[0x48, 0x8B, 0x07]); // parent-only completion state
        self.emit(&[0x48, 0x83, 0xF8, 0x01]);
        self.emit(&[0x0F, 0x85]); // jne recover_chunk
        let recover_chunk_jump = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        // Genuine partial: load only the payload validated by the exact join.
        self.emit_load_rax_rsp(P6_I);
        self.emit_par_record_ptr(P6_BASE);
        self.emit_call_rt("__rt_sched_load");
        self.emit_mov_rcx_rsp(P6_ACC);
        self.emit_op_combine(op);
        self.emit_store_rcx_rsp(P6_ACC);
        let valid_combined = self.emit_jmp_placeholder();

        let recover_chunk = self.code.len();
        self.patch_rel32(recover_chunk_jump, recover_chunk);
        // Reuse the cached serial reducer with CS/CE as the range and the
        // current accumulator as INIT. It folds each recovered element straight
        // into P6_ACC and returns that accumulator in rax.
        self.emit_serial_par_reduce_cached(
            iter_slot,
            op,
            body_expr,
            ParReduceStackSlots { start: P6_CS, end: P6_CE, init: P6_ACC },
            func,
            name_to_idx,
        );
        self.emit_store_rax_rsp(P6_ACC);
        let combine_next = self.code.len();
        self.patch_rel32(valid_combined, combine_next);
        self.emit_load_rax_rsp(P6_I);
        self.emit(&[0x48, 0x83, 0xC0, 0x01]);
        self.emit_store_rax_rsp(P6_I);
        let combine_back = self.emit_jmp_placeholder();
        self.patch_rel32(combine_back, combine_loop);
        let combine_done = self.code.len();
        self.patch_rel32(combine_done_jump, combine_done);
        self.emit_load_rax_rsp(P6_ACC);

        // Setup failures (empty range, bad length, or mmap failure) use the
        // original whole-range serial form. Normal tracked recovery jumps over
        // this block so it cannot evaluate the source operands a second time.
        let after_combine = self.emit_jmp_placeholder();
        let serial = self.code.len();
        for p in serial_jumps { self.patch_rel32(p, serial); }
        self.emit_serial_par_reduce_cached(
            iter_slot,
            op,
            body_expr,
            ParReduceStackSlots { start: P6_START, end: P6_END, init: P6_INIT },
            func,
            name_to_idx,
        );
        let done = self.code.len();
        self.patch_rel32(after_combine, done);
        self.emit_add_rsp_bytes(PAR_FRAME_QWORDS * 8);
    }

    /// Phase-6b dispatcher: real multi-core `par_reduce` with serial fallback.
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
        if self.target == TargetOs::LinuxX86_64 {
            self.emit_fork_par_reduce(iter_slot, start, end, init, op, body_expr, func, name_to_idx);
        } else {
            self.emit_serial_par_reduce(iter_slot, start, end, init, op, body_expr, func, name_to_idx);
        }
    }

    fn emit_serial_par_reduce(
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
                if matches!(idx.as_ref(), SirExpr::Var(s) if *s == iter_slot)
                    && matches!((start, end, init),
                        (SirExpr::Int(0), SirExpr::Int(_), SirExpr::Int(0)))
                {
                    // The SIMD fast paths only recognize constant bounds and
                    // init. Keep effectful or nonconstant operands on the
                    // general cached prologue, which evaluates start -> end ->
                    // init exactly once before any recovery path.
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

        // Materialize the general serial form once, in source order.  The
        // four-qword frame keeps rsp 16-byte aligned across expression calls.
        let slots = ParReduceStackSlots {
            start: 0,
            end: 1,
            init: 2,
        };
        self.emit_sub_rsp_bytes(32);
        self.emit_expr(start, func, name_to_idx);
        self.emit_store_rax_rsp(slots.start);
        self.emit_expr(end, func, name_to_idx);
        self.emit_store_rax_rsp(slots.end);
        self.emit_expr(init, func, name_to_idx);
        self.emit_store_rax_rsp(slots.init);
        self.emit_serial_par_reduce_cached(iter_slot, op, body_expr, slots, func, name_to_idx);
        self.emit_add_rsp_bytes(32);
    }

    /// Run the serial reduction using values already materialized in `slots`.
    /// This routine never emits `start`, `end`, or `init`; in particular it is
    /// safe to call after the fork prologue has taken its mmap-failure branch.
    fn emit_serial_par_reduce_cached(
        &mut self,
        iter_slot: usize,
        op: ReduceOp,
        body_expr: &SirExpr,
        slots: ParReduceStackSlots,
        func: &SirFunc,
        name_to_idx: &HashMap<&str, usize>,
    ) {
        self.emit_load_rax_rsp(slots.start);
        self.store_rax_slot(iter_slot);
        self.emit_load_rax_rsp(slots.end);
        self.code.push(0x50); // [rsp] = cached end
        // The push moved rsp down one qword, so the old init slot is now
        // one qword farther away.
        self.emit_load_rax_rsp(slots.init + 1);
        self.code.push(0x50); // [rsp] = acc, [rsp + 8] = cached end

        let head = self.code.len();
        self.load_rax_slot(iter_slot);
        self.emit_cmp_rax_rsp(1); // cmp rax, [rsp + 8] (cached end)
        self.emit(&[0x0F, 0x8D]); // jge done
        let jge_done = self.code.len();
        self.emit(&[0, 0, 0, 0]);

        self.emit_expr(body_expr, func, name_to_idx);
        self.emit_mov_rcx_rsp(0); // rcx = acc
        self.emit_op_combine(op);
        self.emit_store_rcx_rsp(0); // [rsp] = acc

        self.inc_slot(iter_slot);
        let back = self.emit_jmp_placeholder();
        self.patch_rel32(back, head);

        let done = self.code.len();
        self.patch_rel32(jge_done, done);
        self.code.push(0x58); // pop rax (final acc)
        self.emit_add_rsp_bytes(8); // discard cached end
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

        // Ultra-fast stackless, `rsi`-free unrolled 256-bit AVX2 4-accumulator (`ymm0..ymm3`) path
        // for statically sized `[int; N]` arrays (`4 <= N <= 256`, including `[int; 100]`):
        // addresses `[rbp + disp]` directly with ZERO `push/pop`, ZERO `lea rsi`, ZERO inner branches,
        // and ZERO `vzeroupper` transition stalls!
        if self.cpu.avx2 {
            if let (SirExpr::Int(0), SirExpr::Int(n), SirExpr::Int(0)) = (start, end, init) {
                let n_usz = *n as usize;
                if (4..=256).contains(&n_usz) {
                    let base_disp = -self.slot_rbp_off[base_slot];
                    let vec_chunks = n_usz / 4; // 4 x i64 (32 bytes) per `ymm`
                    let n_acc = vec_chunks.min(4);

                    for a in 0..n_acc {
                        let disp = base_disp + (a * 32) as i32;
                        let reg = a as u8;
                        if (-128..=127).contains(&disp) {
                            self.emit(&[0xC5, 0xFE, 0x6F, 0x45 | (reg << 3), disp as i8 as u8]);
                        } else {
                            self.emit(&[0xC5, 0xFE, 0x6F, 0x85 | (reg << 3)]);
                            self.emit(&disp.to_le_bytes());
                        }
                    }
                    for c in n_acc..vec_chunks {
                        let acc = (c & 3) as u8;
                        let disp = base_disp + (c * 32) as i32;
                        let vex2 = 0xFD - (acc << 3);
                        if (-128..=127).contains(&disp) {
                            self.emit(&[0xC5, vex2, 0xD4, 0x45 | (acc << 3), disp as i8 as u8]);
                        } else {
                            self.emit(&[0xC5, vex2, 0xD4, 0x85 | (acc << 3)]);
                            self.emit(&disp.to_le_bytes());
                        }
                    }
                    if n_acc == 4 {
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC2]); // vpaddq ymm0, ymm0, ymm2
                        self.emit(&[0xC5, 0xF5, 0xD4, 0xCB]); // vpaddq ymm1, ymm1, ymm3
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                    } else if n_acc == 3 {
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC2]); // vpaddq ymm0, ymm0, ymm2
                    } else if n_acc == 2 {
                        self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                    }
                    self.emit(&[0xC4, 0xE3, 0x7D, 0x39, 0xC1, 0x01]); // vextracti128 xmm1, ymm0, 1
                    self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);             // vpaddq xmm0, xmm0, xmm1
                    self.emit(&[0xC5, 0xF1, 0x73, 0xD8, 0x08]);       // vpsrldq xmm1, xmm0, 8
                    self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]);             // vpaddq xmm0, xmm0, xmm1
                    self.emit(&[0xC4, 0xE1, 0xF9, 0x7E, 0xC0]);       // vmovq rax, xmm0

                    for k in (vec_chunks * 4)..n_usz {
                        let disp = base_disp + (k * 8) as i32;
                        if (-128..=127).contains(&disp) {
                            self.emit(&[0x48, 0x03, 0x45, disp as i8 as u8]); // add rax, [rbp + disp8]
                        } else {
                            self.emit(&[0x48, 0x03, 0x85]); // add rax, [rbp + disp32]
                            self.emit(&disp.to_le_bytes());
                        }
                    }
                    return;
                }
            }
        }

        // Portable SSE2 path for fixed-width qword-array reductions. The AVX2
        // and AVX-512 paths above cover wider host profiles; on the baseline
        // x86-64 profile, fold two array elements per packed add and fully
        // unroll bounded arrays to avoid the scalar loop and its branches.
        if let (SirExpr::Int(0), SirExpr::Int(n), SirExpr::Int(0)) = (start, end, init) {
            let n_usz = *n as usize;
            if (16..=128).contains(&n_usz) {
                let base_disp = -self.slot_rbp_off[base_slot];
                self.emit(&[0x66, 0x0F, 0xEF, 0xC0]); // pxor xmm0, xmm0
                let vector_len = n_usz & !1;
                for k in (0..vector_len).step_by(2) {
                    let disp = base_disp + (k * 8) as i32;
                    if (-128..=127).contains(&disp) {
                        self.emit(&[0x66, 0x0F, 0xD4, 0x45, disp as i8 as u8]);
                    } else {
                        self.emit(&[0x66, 0x0F, 0xD4, 0x85]);
                        self.emit(&disp.to_le_bytes());
                    }
                }
                self.emit(&[0x0F, 0x12, 0xC8]); // movhlps xmm1, xmm0
                self.emit(&[0x66, 0x0F, 0xD4, 0xC1]); // paddq xmm0, xmm1
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
                if vector_len != n_usz {
                    let disp = base_disp + (vector_len * 8) as i32;
                    if (-128..=127).contains(&disp) {
                        self.emit(&[0x48, 0x03, 0x45, disp as i8 as u8]); // add rax, [rbp+disp8]
                    } else {
                        self.emit(&[0x48, 0x03, 0x85]);
                        self.emit(&disp.to_le_bytes());
                    }
                }
                return;
            }
        }

        // Preserve the source order even in the portable fallback of the
        // specialized array-sum path.  A fixed, 16-byte-multiple frame keeps
        // nested operand calls aligned; the values are cached rather than
        // evaluated again while marshaling the SIMD registers.
        self.emit_sub_rsp_bytes(32);
        self.emit_expr(start, func, name_to_idx);
        self.emit_store_rax_rsp(0);
        self.emit_expr(end, func, name_to_idx);
        self.emit_store_rax_rsp(1);
        self.emit_expr(init, func, name_to_idx);
        self.emit_store_rax_rsp(2);
        self.emit_load_rax_rsp(2); // init/acc0
        self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax
        self.emit_load_rax_rsp(0); // start
        self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
        self.emit_load_rax_rsp(1); // end (also leave rax = end)
        self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
        self.emit_add_rsp_bytes(32);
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
            StdFn::Isqrt => {
                // Exact restoring integer square root: no FP rounding and no
                // overflowing square near i64::MAX. Negative inputs map to 0.
                self.emit_expr(&args[0],func,name_to_idx);
                self.emit(&[0x48,0x89,0xC1,0x31,0xC0]); // rcx=n; result=0
                self.emit(&[0x48,0x85,0xC9,0x0F,0x8E]);
                let nonpositive=self.code.len(); self.emit(&[0;4]);
                self.emit(&[0x48,0xBA]); self.emit(&(1u64<<62).to_le_bytes());
                let head=self.code.len();
                self.emit(&[0x49,0x89,0xC0,0x49,0x01,0xD0]); // r8=result+bit
                self.emit(&[0x4C,0x39,0xC1,0x0F,0x82]); // remainder < r8
                let skip=self.code.len();self.emit(&[0;4]);
                self.emit(&[0x4C,0x29,0xC1,0x48,0xD1,0xE8,0x48,0x01,0xD0]);
                let next=self.emit_jmp_placeholder();
                let skip_pos=self.code.len();self.patch_rel32(skip,skip_pos);
                self.emit(&[0x48,0xD1,0xE8]);
                let next_pos=self.code.len();self.patch_rel32(next,next_pos);
                self.emit(&[0x48,0xC1,0xEA,0x02,0x0F,0x85]);
                let back=self.code.len();self.emit(&[0;4]);self.patch_rel32(back,head);
                let done=self.code.len();self.patch_rel32(nonpositive,done);
            }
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
            StdFn::BytesAsStr | StdFn::BlackBox => {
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
                if let SirExpr::Var(s) = &args[0] {
                    if self.pin_param0_str_rdi_rsi == Some(*s) {
                        self.emit(&[0x48, 0x89, 0xF0]); // mov rax, rsi (zero-memory register len!)
                        return;
                    }
                    if matches!(func.locals[*s].ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                        self.emit_load_rax_rbp(self.slot_rbp_off[*s] - 8);
                        return;
                    }
                }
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
                if let SirExpr::Var(s) = &args[0] {
                    if self.pin_param0_str_rdi_rsi == Some(*s) {
                        if let SirExpr::Var(idx_s) = &args[1] {
                            if let Some(hw) = self.slot_hw_reg[*idx_s] {
                                let (ext, low3) = Self::hw_reg_enc(hw);
                                self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
                                self.emit(&[0x48 | ext, 0x39, 0xF0 | low3]); // cmp <hw>, rsi
                                let jae_pos = self.code.len();
                                self.emit(&[0x73, 0x00]); // jae done (zero taken branches in-bounds!)
                                if ext != 0 {
                                    self.code.push(0x40 | (ext << 1)); // REX.X
                                }
                                self.emit(&[0x0F, 0xB6, 0x04, (low3 << 3) | 0x07]); // movzx eax, byte [rdi + <hw>]
                                let done_pos = self.code.len();
                                self.code[jae_pos + 1] = (done_pos - (jae_pos + 2)) as u8;
                                return;
                            }
                        }
                        self.emit_expr(&args[1], func, name_to_idx); // rax = idx
                        self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                        self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
                        self.emit(&[0x48, 0x39, 0xF1]); // cmp rcx, rsi
                        self.emit(&[0x73, 0x04]); // jae done (+4)
                        self.emit(&[0x0F, 0xB6, 0x04, 0x0F]); // movzx eax, byte [rdi + rcx]
                        return;
                    }
                    if matches!(func.locals[*s].ty, Type::Str | Type::Ref(_) | Type::Slice { .. }) {
                        let off = self.slot_rbp_off[*s];
                        self.emit_expr(&args[1], func, name_to_idx); // rax = idx
                        self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
                        self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
                        self.emit_load_rdx_rbp(off - 8); // rdx = len
                        self.emit(&[0x48, 0x39, 0xD1]); // cmp rcx, rdx (unsigned!)
                        let jae_pos = self.code.len();
                        self.emit(&[0x73, 0x00]); // jae done (zero unconditional jmp!)
                        self.emit_load_rdx_rbp(off); // rdx = ptr
                        self.emit(&[0x0F, 0xB6, 0x04, 0x0A]); // movzx eax, byte [rdx + rcx]
                        let done_pos = self.code.len();
                        self.code[jae_pos + 1] = (done_pos - (jae_pos + 2)) as u8;
                        return;
                    }
                }
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr, push len
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x59, 0x5A]); // rcx = len, rdx = ptr, rax = idx (preserves rsi/rdi!)
                self.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx (unsigned!)
                self.emit(&[0x73, 0x06]); // jae oob (+6)
                self.emit(&[0x0F, 0xB6, 0x04, 0x02]); // movzx eax, byte [rdx + rax]
                self.emit(&[0xEB, 0x07]); // jmp done (+7)
                self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
            }
            StdFn::DivOr => {
                self.emit_div_or_mod_or(args, func, name_to_idx, false);
            }
            StdFn::ModOr => {
                self.emit_div_or_mod_or(args, func, name_to_idx, true);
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
                // rdx = (rax >> 63) ^ MAX_I64 via `btc rdx, 63; not rdx` (zero `r8` clobber!)
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xFA, 63]); // mov rdx, rax; sar rdx, 63
                self.emit(&[0x48, 0x0F, 0xBA, 0xFA, 0x3F]); // btc rdx, 63
                self.emit(&[0x48, 0xF7, 0xD2]); // not rdx
                self.emit(&[0x48, 0x01, 0xC8]); // add rax, rcx
                self.emit(&[0x48, 0x0F, 0x40, 0xC2]); // cmovo rax, rdx! (1-cycle hardware overflow saturation!)
            }
            StdFn::SaturatingSub => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x58]);
                self.emit(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xFA, 63]);
                self.emit(&[0x48, 0x0F, 0xBA, 0xFA, 0x3F]); // btc rdx, 63
                self.emit(&[0x48, 0xF7, 0xD2]); // not rdx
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
                        let (elem_size, signed, _) =
                            Self::array_elem_layout(&func.locals[*base_slot].ty);
                        if elem_size == 8 {
                            self.emit_superscalar_4way_slice_sum(
                                *base_slot,
                                &SirExpr::Int(0),
                                &SirExpr::Int(len as i64),
                                &SirExpr::Int(0),
                                func,
                                name_to_idx,
                            );
                        } else {
                            let off = self.slot_rbp_off[*base_slot];
                            self.emit_lea_rsi_rbp(off);
                            self.emit_mov_rax_imm(len as i64);
                            self.emit(&[0x49, 0x89, 0xC0]); // mov r8, rax
                            self.emit_ptr_len_sum_avx2(elem_size, signed);
                        }
                        return;
                    }
                }
                self.emit_mov_rax_imm(0);
            }
            StdFn::SharedBorrow=>{
                let SirExpr::Var(slot)=args[0] else{unreachable!("verified shared-borrow address");};
                let off=-self.slot_rbp_off[slot];
                self.emit(&[0x48,0x8D,0x85]);self.emit(&off.to_le_bytes());
                self.emit(&[0xBA,1,0,0,0]);
            }
            StdFn::SharedRead {..}=>{
                self.emit_expr(&args[0],func,name_to_idx);
                self.emit(&[0x48,0x8B,0x00]); // scalar locals use register-word storage, also f32
            }
            StdFn::SretBorrow=>{let SirExpr::Var(slot)=args[0] else{unreachable!("checked SRET address form")};self.emit(&[0x48,0x8D,0x85]);self.emit(&(-self.slot_rbp_off[slot]).to_le_bytes());},
            StdFn::SretStore {field}=>{
                self.emit_expr(&args[1],func,name_to_idx);self.code.push(0x50);self.emit_expr(&args[0],func,name_to_idx);self.code.push(0x59);
                self.emit(&[0x48,0x89,0x88]);self.emit(&((field*8) as i32).to_le_bytes());self.emit(&[0x31,0xC0]);
            },
            StdFn::SliceFromArray => {
                let array_storage=match &args[0] {
                    SirExpr::ArrayLit {slot,elems}=>Some((*slot,elems.len())),
                    SirExpr::ArrayRepeat {slot,len,..}=>Some((*slot,*len)),
                    _=>None,
                };
                if let Some((arr_slot,len))=array_storage {
                    self.emit_expr(&args[0], func, name_to_idx);
                    let neg = -self.slot_rbp_off[arr_slot];
                    if (-128..=127).contains(&neg) {
                        self.emit(&[0x48, 0x8D, 0x45, neg as u8]);
                    } else {
                        self.emit(&[0x48, 0x8D, 0x85]);
                        self.emit(&neg.to_le_bytes());
                    }
                    if len == 0 {
                        self.emit(&[0x31, 0xD2]);
                    } else {
                        self.code.push(0xBA);
                        self.emit(&(len as u32).to_le_bytes());
                    }
                    return;
                }
                if let SirExpr::Var(arr_slot) = &args[0] {
                    if let Type::Array(_, len) = func.locals[*arr_slot].ty {
                        let neg = -self.slot_rbp_off[*arr_slot];
                        if (-128..=127).contains(&neg) {
                            self.emit(&[0x48, 0x8D, 0x45, neg as u8]); // lea rax, [rbp - off]
                        } else {
                            self.emit(&[0x48, 0x8D, 0x85]);
                            self.emit(&neg.to_le_bytes());
                        }
                        if len == 0 {
                            self.emit(&[0x31, 0xD2]);
                        } else {
                            self.code.push(0xBA);
                            self.emit(&(len as u32).to_le_bytes()); // mov edx, len
                        }
                        return;
                    }
                }
                self.emit(&[0x31, 0xC0, 0x31, 0xD2]);
            }
            StdFn::SliceFromBuf => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // push buf handle
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax (len)
                self.code.push(0x58); // pop rax (buf handle)
                // All supported slice lanes are <=8 bytes. Reserving one
                // initialized qword per element makes the erased constructor
                // safe even before a contextual packed element type is known.
                // Unsigned comparison also rejects negative counts.
                self.emit(&[0x48, 0x3B, 0x10, 0x0F, 0x86]); // cmp rdx,[rax]; jbe valid
                let valid=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0xBF,102,0,0,0]);self.emit_call_rt("__rt_exit");
                let done=self.code.len();self.patch_rel32(valid,done);
                self.emit(&[0x48, 0x8D, 0x40, 0x08]); // lea rax, [rax + 8] (data start!)
            }
            StdFn::SliceLen => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
            }
            StdFn::SliceGet {
                elem_size,
                signed,
                is_f32,
                ..
            } => {
                // Materialize the base (pointer and length) before evaluating
                // the index. This applies to Var bases as well as computed
                // bases, and keeps the saved lanes off registers that the
                // index expression may allocate.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr, push len
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x5A, 0x5E]); // rcx=idx, pop rdx=len, pop rsi=ptr
                // Single unsigned bounds check `cmp rcx, rdx; jae panic(102)`!
                self.emit(&[0x48, 0x39, 0xD1, 0x72, 0x0A]); // cmp rcx, rdx; jb ok (+10)
                self.emit(&[0xBF, 102, 0, 0, 0]);
                self.emit_call_rt("__rt_exit");
                self.emit_load_rax_rsi_rcx_typed(elem_size, signed, is_f32);
            }
            StdFn::SliceSet { elem_size, is_f32 } => {
                // Use the same base -> index -> value order for Var and
                // computed bases. In particular, do not reload a Var base
                // only after evaluating the later operands.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr, push len
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50); // push idx
                self.emit(&[0x6A, 0x00]); // keep nested value calls 16-byte aligned
                self.emit_expr(&args[2], func, name_to_idx); // rax = val
                self.emit_add_rsp_bytes(8); // discard alignment qword
                self.emit(&[0x59, 0x5A, 0x5E]); // pop rcx=idx, pop rdx=len, pop rsi=ptr
                self.emit(&[0x48, 0x39, 0xD1, 0x72, 0x0A]); // cmp rcx, rdx; jb ok (+10)
                self.emit(&[0xBF, 102, 0, 0, 0]);
                self.emit_call_rt("__rt_exit");
                self.emit_store_rax_rsi_rcx_typed(elem_size, is_f32);
            }
            StdFn::SliceSum {
                elem_size, signed, ..
            } => {
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax (ptr)
                self.emit(&[0x49, 0x89, 0xD0]); // mov r8, rdx (len)
                self.emit_ptr_len_sum_avx2(elem_size, signed);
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
            StdFn::EmptyBuf => {
                while self.rodata.len()&7!=0 {self.rodata.push(0);}
                let off=self.rodata.len();self.rodata.extend_from_slice(&[0;8]);self.emit_lea_rax_rodata(off);
            }
            StdFn::TryResizeBuf => {
                self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]);
                for (index,arg) in args.iter().enumerate(){self.emit_expr(arg,func,name_to_idx);self.code.push(0x50);if index==2{self.code.push(0x52);}}
                self.emit(&[0x59,0x5a,0x5e,0x5f]);
                self.emit_call_rt("__rt_owned_try_resize");
                self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]);
            }
            StdFn::AllocBuf => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit_checked_buffer_alloc(false);
            }
            StdFn::DropEmptyMappedPages => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x85, 0xC0]); // empty owner only
                let empty = self.emit_jz_placeholder();
                self.emit(&[0x0F, 0x0B]); // a mismatched tag/owner pair is an invariant violation
                let end = self.code.len();
                self.patch_rel32(empty, end);
                self.emit(&[0x31, 0xC0]);
            }
            StdFn::FreeBuf if matches!(self.target,TargetOs::LinuxX86_64|TargetOs::WindowsX86_64)=>{
                self.emit_expr(&args[0],func,name_to_idx);
                self.emit_owned_mapping_call("__rt_owned_free");
            }
            StdFn::FreeBuf | StdFn::DmaFree => {
                // Zero-out length header on free (defense-in-depth alongside compile-time linear check!)
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0xC7, 0x00, 0, 0, 0, 0]); // mov qword [rax], 0
            }
            StdFn::DeviceClaim => {
                // Evaluate static physical peripheral base address into linear capability handle `rax`!
                self.emit_expr(&args[0], func, name_to_idx);
            }
            StdFn::DeviceRelease => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x31, 0xC0]); // xor eax, eax
            }
            StdFn::MmioRead => {
                // `args = [cap, Int(phys_addr), Int(byte_width), Int(is_signed)]`
                if !matches!(args[0], SirExpr::Var(_)) {
                    self.emit_expr(&args[0], func, name_to_idx);
                }
                let phys_addr = match args[1] {
                    SirExpr::Int(v) => v as u64,
                    _ => 0,
                };
                let byte_width = match args[2] {
                    SirExpr::Int(v) => v as u8,
                    _ => 4,
                };
                let is_signed = matches!(args[3], SirExpr::Int(1));
                let mmio_bss_off = 0x800000usize + ((phys_addr as usize) & 0x3F_FFFF);
                match (byte_width, is_signed) {
                    (1, false) => self.emit(&[0x0F, 0xB6, 0x05]), // movzx eax, byte ptr [rip + disp32]
                    (1, true) => self.emit(&[0x48, 0x0F, 0xBE, 0x05]), // movsx rax, byte ptr [rip + disp32]
                    (2, false) => self.emit(&[0x0F, 0xB7, 0x05]), // movzx eax, word ptr [rip + disp32]
                    (2, true) => self.emit(&[0x48, 0x0F, 0xBF, 0x05]), // movsx rax, word ptr [rip + disp32]
                    (4, false) => self.emit(&[0x8B, 0x05]),       // mov eax, dword ptr [rip + disp32]
                    (4, true) => self.emit(&[0x48, 0x63, 0x05]),  // movsxd rax, dword ptr [rip + disp32]
                    _ => self.emit(&[0x48, 0x8B, 0x05]),          // mov rax, qword ptr [rip + disp32]
                }
                let p = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.relocs.push(Reloc {
                    patch_pos: p,
                    next_rip: self.code.len(),
                    kind: RelocKind::BssOff(mmio_bss_off),
                });
            }
            StdFn::MmioWrite => {
                // `args = [cap, Int(phys_addr), Int(byte_width), val]`
                if !matches!(args[0], SirExpr::Var(_)) {
                    self.emit_expr(&args[0], func, name_to_idx);
                }
                self.emit_expr(&args[3], func, name_to_idx); // rax = val
                let phys_addr = match args[1] {
                    SirExpr::Int(v) => v as u64,
                    _ => 0,
                };
                let byte_width = match args[2] {
                    SirExpr::Int(v) => v as u8,
                    _ => 4,
                };
                let mmio_bss_off = 0x800000usize + ((phys_addr as usize) & 0x3F_FFFF);
                match byte_width {
                    1 => self.emit(&[0x88, 0x05]),       // mov byte ptr [rip + disp32], al
                    2 => self.emit(&[0x66, 0x89, 0x05]), // mov word ptr [rip + disp32], ax
                    4 => self.emit(&[0x89, 0x05]),       // mov dword ptr [rip + disp32], eax
                    _ => self.emit(&[0x48, 0x89, 0x05]), // mov qword ptr [rip + disp32], rax
                }
                let p = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.relocs.push(Reloc {
                    patch_pos: p,
                    next_rip: self.code.len(),
                    kind: RelocKind::BssOff(mmio_bss_off),
                });
            }
            StdFn::DmaAlloc => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit_checked_buffer_alloc(true);
            }
            StdFn::DmaWrite => {
                // `dma_write(buf, idx, val)` — uses scratch `r10`/`rcx` (never clobbers `rsi`!)
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // push buf
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50); // push idx
                self.emit_expr(&args[2], func, name_to_idx);
                self.emit(&[0x59, 0x41, 0x5A]); // pop rcx (idx); pop r10 (buf)
                self.emit(&[0x49, 0x3B, 0x0A]); // cmp rcx, [r10] (unsigned bounds check!)
                self.emit(&[0x73, 0x05]); // jae skip (+5)
                self.emit(&[0x49, 0x89, 0x44, 0xCA, 0x08]); // mov [r10 + rcx*8 + 8], rax
            }
            StdFn::DmaRead => {
                // `dma_read(buf, idx, fallback)` — uses scratch `r10`/`rcx` (never clobbers `rsi`!)
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x41, 0x5A]); // mov rcx, rax; pop r10
                self.emit(&[0x49, 0x3B, 0x0A, 0x0F, 0x83]); // cmp rcx, [r10]; jae fb
                let jae_fb = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0x49, 0x8B, 0x44, 0xCA, 0x08]); // mov rax, [r10 + rcx*8 + 8]
                let jmp_done = self.emit_jmp_placeholder();
                let fb_pos = self.code.len();
                self.patch_rel32(jae_fb, fb_pos);
                self.emit_expr(&args[2], func, name_to_idx);
                let done = self.code.len();
                self.patch_rel32(jmp_done, done);
            }
            StdFn::DmaSubmit => {
                // Hardware DMA submission: flush CPU store buffer (`sfence`) and transition `DmaBuf -> DmaInFlight`!
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x0F, 0xAE, 0xF8]); // sfence
            }
            StdFn::DmaComplete => {
                // Hardware DMA completion: serialize CPU loads (`lfence`) and transition `DmaInFlight -> DmaBuf`!
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x0F, 0xAE, 0xE8]); // lfence
            }
            StdFn::IrqClaim => {
                // Load the IRQ-controller BSS shadow address into the linear capability handle `rax`.
                // All `irq_enable`/`irq_disable`/`irq_ack`/`irq_pending` accesses then target this
                // demand-paged shadow (never real MMIO), mirroring the MMIO device shadow model.
                let base = match args[0] {
                    SirExpr::Int(v) if v >= 0 => v as u64,
                    _ => 0,
                };
                let irq_bss_off = IRQ_BSS_BASE + ((base as usize) & 0x3F_FFFF);
                self.emit_lea_rax_bss(irq_bss_off);
            }
            StdFn::IrqRelease => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x31, 0xC0]); // xor eax, eax
            }
            StdFn::IrqEnable | StdFn::IrqDisable => {
                // `args = [cap, Int(vector)]`. Cap (base address) in `rax` -> save to `r10`,
                // then write the vector to the controller's enable (offset 0x0) or
                // disable (offset 0x4) register. Compile-time vector bounds are already proven.
                self.emit_expr(&args[0], func, name_to_idx); // rax = cap
                self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
                let vector = match args[1] {
                    SirExpr::Int(v) if v >= 0 && v < (1i64 << 32) => v as u32,
                    _ => 0,
                };
                self.emit(&[0xB8]); // mov eax, imm32
                self.emit(&vector.to_le_bytes());
                if matches!(sfn, StdFn::IrqDisable) {
                    self.emit(&[0x49, 0x89, 0x42, 0x04]); // mov dword ptr [r10 + 4], eax
                } else {
                    self.emit(&[0x49, 0x89, 0x02]); // mov dword ptr [r10], eax
                }
            }
            StdFn::IrqAck => {
                // Acknowledge pending interrupt: write 0 to controller ack register (offset 0x8).
                // Save the cap (base address) in `r10` first: `xor eax,eax` only clears the low
                // 32 bits of `rax` and would otherwise destroy the capability address!
                self.emit_expr(&args[0], func, name_to_idx); // rax = cap
                self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                self.emit(&[0x49, 0x89, 0x42, 0x08]); // mov dword ptr [r10 + 8], eax
            }
            StdFn::IrqPending => {
                // Read pending-interrupt status from controller pending register (offset 0x8).
                self.emit_expr(&args[0], func, name_to_idx); // rax = cap
                self.emit(&[0x8B, 0x40, 0x08]); // mov eax, dword ptr [rax + 8]
            }
            // ---- Phase-2 deterministic cooperative scheduler (`std.sched`) ----
            // Every helper receives the BSS scheduler-state base in `r10`.
            StdFn::SchedSpawn => {
                // rdi = ready_after, rsi = value; r10 = base; -> rax = handle
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax  (ModRM reg=rax, rm=rsi)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_spawn");
            }
            StdFn::SchedPoll | StdFn::SchedValue => {
                // arg = &Future[int] (a SharedBorrow: rax = slot ptr). Load the
                // handle from the slot, then dispatch.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x38]); // mov rdi, [rax] (handle)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt(if matches!(sfn, StdFn::SchedPoll) {
                    "__rt_sched_poll"
                } else {
                    "__rt_sched_value"
                });
            }
            StdFn::SchedYield | StdFn::SchedRun => {
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt(if matches!(sfn, StdFn::SchedYield) {
                    "__rt_sched_yield"
                } else {
                    "__rt_sched_run"
                });
            }
            StdFn::SchedSelect2 => {
                // rdi = handle a, rsi = handle b; r10 = base; -> rax = 0/1/-1
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x38]); // mov rdi, [rax]
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x30]); // mov rsi, [rax]
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_select2");
            }
            StdFn::SchedSelect3 => {
                // rdi = a, rsi = b, rdx = c; r10 = base; -> rax = 0/1/2/-1
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x38]); // mov rdi, [rax]
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x30]); // mov rsi, [rax]
                self.emit_expr(&args[2], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x10]); // mov rdx, [rax]  (ModRM reg=rdx, rm=rax)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_select3");
            }
            StdFn::SchedFree => {
                // `free(f)` consumes a linear `Future[int]` handle. The handle is
                // just an index into the BSS task table (reclaimed at program
                // end), so dropping it is an ownership no-op: evaluate the moved
                // argument for side effects and return a void result.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x31, 0xC0]); // xor rax, rax  (void result)
            }
            StdFn::SchedCancel => {
                // `cancel(f)` consumes a scheduler-backed `Future[int]/scheduled` handle,
                // marks the BSS task cancelled (state=4), and returns the same
                // handle typed `Future[int]/cancelled` for deterministic drop.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax  (handle)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_cancel");
            }
            StdFn::IoFuture => {
                // Phase-4: bind a future to a file descriptor. Spawns a task
                // with the I/O-bound sentinel `ready_after = -1` and the fd in
                // `value`; `__rt_sched_io_poll` resolves it via `poll(2)`.
                self.emit(&[0x48, 0xC7, 0xC7, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rdi, -1
                self.emit_expr(&args[0], func, name_to_idx); // fd -> rax
                self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax  (value = fd)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_spawn");
            }
            StdFn::IrqFuture => {
                // Phase-4: bind a future to an IRQ controller. Spawns a task
                // with the IRQ-bound sentinel `ready_after = -2` and the cap
                // address in `value`; `__rt_sched_io_poll` resolves it when the
                // controller's pending register is set.
                self.emit(&[0x48, 0xC7, 0xC7, 0xFE, 0xFF, 0xFF, 0xFF]); // mov rdi, -2
                self.emit_expr(&args[0], func, name_to_idx); // cap -> rax
                self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax  (value = cap)
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_spawn");
            }
            StdFn::SchedIoPoll => {
                // Phase-4: drive all I/O-bound and IRQ-bound futures to
                // readiness. rdi = timeout (ms), r10 = scheduler base;
                // rax = number of tasks driven to readiness.
                self.emit_expr(&args[0], func, name_to_idx); // timeout -> rax
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                self.emit_lea_r10_bss(SCHEDULER_BSS_BASE);
                self.emit_call_rt("__rt_sched_io_poll");
            }
            // ---- Phase-6 deterministic multi-core parallel primitives ----
            // Public sched primitives retain their source-level behavior.
            // Compiler-emitted par_reduce/par_for use exact recorded-PID waits;
            // SchedWait below is permanent any-child compatibility only.
            StdFn::SchedMmap => {
                // mmap(len) -> ptr | -1. rdi = len, rax = mapping pointer.
                self.emit_expr(&args[0], func, name_to_idx); // len -> rax
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                self.emit_call_rt("__rt_sched_mmap");
            }
            StdFn::SchedFork => {
                // fork() -> pid (parent) | 0 (child).
                self.emit_call_rt("__rt_sched_fork");
            }
            StdFn::SchedWait => {
                // Permanent public compatibility: wait() -> reaped child pid
                // | -1. Parallel emitters do not use this any-child helper;
                // they use exact recorded-PID joins instead.
                self.emit_call_rt("__rt_sched_wait");
            }
            StdFn::SchedLoad => {
                // load(ptr) -> qword at [ptr]. rdi = ptr, rax = value.
                self.emit_expr(&args[0], func, name_to_idx); // ptr -> rax
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                self.emit_call_rt("__rt_sched_load");
            }
            StdFn::SchedStore => {
                // store(ptr, val) -> (). rdi = ptr, rax = val; void result.
                self.emit_expr(&args[0], func, name_to_idx); // ptr -> rax
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax
                self.emit_expr(&args[1], func, name_to_idx); // val -> rax
                self.emit_call_rt("__rt_sched_store");
                self.emit(&[0x48, 0x31, 0xC0]); // xor rax, rax (void)
            }
            StdFn::SchedWorkers => {
                // workers() -> online CPU count (sched_getaffinity bit count, >= 1).
                self.emit_call_rt("__rt_sched_workers");
            }
            StdFn::ChanCreate => {
                // `create()` -> Chan[int]/open. r10 = channel BSS base; rax = handle.
                self.emit_lea_r10_bss(CHANNEL_BSS_BASE);
                self.emit_call_rt("__rt_chan_create");
            }
            StdFn::ChanSend => {
                // `send(&mut Chan[int]/open, value)`: rdi = handle (loaded from
                // the &mut slot), rsi = value, r10 = base; rax = 0/1.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x38]); // mov rdi, [rax]  (handle)
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax  (value)
                self.emit_lea_r10_bss(CHANNEL_BSS_BASE);
                self.emit_call_rt("__rt_chan_send");
            }
            StdFn::ChanReceive => {
                // `receive(&mut Chan[int]/open)`: rdi = handle (from the &mut
                // slot), r10 = base; rax = buffered value (0 if empty).
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x8B, 0x38]); // mov rdi, [rax]  (handle)
                self.emit_lea_r10_bss(CHANNEL_BSS_BASE);
                self.emit_call_rt("__rt_chan_receive");
            }
            StdFn::ChanClose => {
                // `close(Chan[int]/open)` consumes the open handle, marks the
                // BSS entry closed, and returns the same handle typed
                // `Chan[int]/closed`.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax  (handle)
                self.emit_lea_r10_bss(CHANNEL_BSS_BASE);
                self.emit_call_rt("__rt_chan_close");
            }
            StdFn::ChanFree => {
                // `free(c)` consumes a linear channel handle. The handle is an
                // index into the BSS channel table (reclaimed at program end),
                // so dropping it is an ownership no-op.
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x31, 0xC0]); // xor rax, rax  (void result)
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
                if let SirExpr::Binary {
                    op: op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge),
                    lhs,
                    rhs,
                    ..
                } = &args[0]
                {
                    if let SirExpr::Int(imm) = rhs.as_ref() {
                        let jcc = match op {
                            BinOp::Eq => 0x74,
                            BinOp::Ne => 0x75,
                            BinOp::Lt => 0x7C,
                            BinOp::Le => 0x7E,
                            BinOp::Gt => 0x7F,
                            _ => 0x7D,
                        };
                        if *imm == 0 {
                            if let SirExpr::Var(s) = lhs.as_ref() {
                                if let Some(hw) = self.slot_hw_reg[*s] {
                                    let (ext, low3) = Self::hw_reg_enc(hw);
                                    self.emit(&[
                                        0x48 | (ext << 2) | ext,
                                        0x85,
                                        0xC0 | (low3 << 3) | low3,
                                        jcc,
                                        0x0A,
                                    ]); // test <hw>, <hw>; jcc ok
                                    self.emit(&[0xBF, 101, 0, 0, 0]);
                                    self.emit_call_rt("__rt_exit");
                                    return;
                                }
                            }
                            self.emit_expr(lhs, func, name_to_idx);
                            self.emit(&[0x48, 0x85, 0xC0, jcc, 0x0A]); // test rax, rax; jcc ok
                            self.emit(&[0xBF, 101, 0, 0, 0]);
                            self.emit_call_rt("__rt_exit");
                            return;
                        } else if (-128..=127).contains(imm) {
                            self.emit_expr(lhs, func, name_to_idx);
                            self.emit(&[0x48, 0x83, 0xF8, *imm as u8, jcc, 0x0A]);
                            self.emit(&[0xBF, 101, 0, 0, 0]);
                            self.emit_call_rt("__rt_exit");
                            return;
                        } else if let Ok(imm32) = i32::try_from(*imm) {
                            self.emit_expr(lhs, func, name_to_idx);
                            self.emit(&[0x48, 0x3D]);
                            self.emit(&imm32.to_le_bytes());
                            self.emit(&[jcc, 0x0A]);
                            self.emit(&[0xBF, 101, 0, 0, 0]);
                            self.emit_call_rt("__rt_exit");
                            return;
                        }
                    }
                }
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x85, 0xC0, 0x75, 0x0A]); // test rax, rax; jnz ok
                self.emit(&[0xBF, 101, 0, 0, 0]); // mov edi, 101
                self.emit_call_rt("__rt_exit");
            }
            StdFn::AssertEq | StdFn::AssertNe => {
                let jcc = if matches!(sfn, StdFn::AssertEq) {
                    0x74
                } else {
                    0x75
                };
                if let SirExpr::Int(imm) = &args[1] {
                    self.emit_expr(&args[0], func, name_to_idx);
                    if *imm == 0 {
                        self.emit(&[0x48, 0x85, 0xC0, jcc, 0x0A]);
                    } else if (-128..=127).contains(imm) {
                        self.emit(&[0x48, 0x83, 0xF8, *imm as u8, jcc, 0x0A]);
                    } else if let Ok(imm32) = i32::try_from(*imm) {
                        self.emit(&[0x48, 0x3D]);
                        self.emit(&imm32.to_le_bytes());
                        self.emit(&[jcc, 0x0A]);
                    } else {
                        self.emit(&[0x48, 0xB9]); // movabs rcx, imm64
                        self.emit(&imm.to_le_bytes());
                        self.emit(&[0x48, 0x39, 0xC8, jcc, 0x0A]); // cmp rax, rcx; jcc ok
                    }
                    self.emit(&[0xBF, 101, 0, 0, 0]);
                    self.emit_call_rt("__rt_exit");
                } else {
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.code.push(0x50);
                    self.emit_expr(&args[1], func, name_to_idx);
                    self.code.push(0x59);
                    self.emit(&[0x48, 0x39, 0xC1, jcc, 0x0A]); // cmp rcx, rax; jcc ok
                    self.emit(&[0xBF, 101, 0, 0, 0]);
                    self.emit_call_rt("__rt_exit");
                }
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
            StdFn::ScopedExecute {worker}=>{
                // Private complete-scope form. There is no source-resolvable
                // function pointer or output pointer: the latter is a qword
                // in this frame, and the return is u32 on success or -errno.
                // The v1 gate admits this operation through the mandatory
                // name-bound confinement receipt; malformed sites stay E0901.
                self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]);
                for arg in args {self.emit_expr(arg,func,name_to_idx);self.emit(&[0x50]);}
                self.emit(&[0x49,0x89,0xe3,0x48,0x83,0xe4,0xf0,0x48,0x83,0xec,16]);
                self.emit(&[0x4c,0x89,0x5c,0x24,8]); // [rsp+8] = old operand stack
                self.emit(&[0x49,0x8b,0x73,0,0x49,0x8b,0x7b,8]); // count, initial
                let target=self.scoped_worker_target(worker,name_to_idx);
                self.emit_lea_rdx_func(target);self.emit(&[0x48,0x89,0xe1]); // rcx=&output
                self.emit_call_rt("__rt_scope_execute_private");
                self.emit(&[0x48,0x85,0xc0,0x0f,0x85]);
                let error=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x48,0x8b,0x04,0x24]); // successful zero-extended result
                let restore=self.code.len();self.patch_rel32(error,restore);
                self.emit(&[0x48,0x8b,0x64,0x24,8,0x48,0x83,0xc4,16]);
                self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]);
            }
            StdFn::ScopedRun {worker}=>{
                // Admitted by the v2 bounded owner-form gate: the mandatory
                // site check binds this string-table worker symbol to a
                // confined (participant, int) -> int signature, and the
                // owner operand comes from a create-bound local whose
                // provenance and exact lifetime the dataflow establishes.
                // Evaluate operands first, then keep a private 64-PID table on
                // an explicitly aligned stack even in nested expressions.
                self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]);
                for arg in args {self.emit_expr(arg,func,name_to_idx);self.emit(&[0x50]);}
                self.emit(&[0x49,0x89,0xe3,0x48,0x83,0xe4,0xf0,0x48,0x81,0xec,0x10,0x02,0,0]);
                self.emit(&[0x4c,0x89,0x9c,0x24,0,2,0,0]); // saved operand stack at [rsp+512]
                self.emit(&[0x48,0x89,0xe7,0x31,0xc0,0xb9,64,0,0,0,0xfc,0xf3,0x48,0xab]);
                self.emit(&[0x4c,0x8b,0x94,0x24,0,2,0,0,0x49,0x8b,0x32,0x49,0x8b,0x4a,8]);
                // Resolve against the final function vector, not the vector
                // order at the time the symbolic call was constructed. The
                // symbol binding is re-verified on this exact snapshot after
                // every transformation.
                let target=self.scoped_worker_target(worker,name_to_idx);
                self.emit_lea_rdx_func(target);self.emit(&[0x48,0x89,0xe7]);
                self.emit_call_rt("__rt_scope_run_joined");
                self.emit(&[0x48,0x89,0xc2,0x31,0xc9]); // save status, scan every PID
                let scan=self.code.len();self.emit(&[0x48,0x83,0x3c,0xcc,0,0x0f,0x85]);
                let unresolved=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x48,0xff,0xc1,0x48,0x83,0xf9,64,0x0f,0x82]);
                let again=self.code.len();self.emit(&[0,0,0,0]);self.patch_rel32(again,scan);
                self.emit(&[0x48,0x89,0xd0,0x48,0x8b,0xa4,0x24,0,2,0,0,0x48,0x83,0xc4,16]);
                self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]);
                let normal=self.emit_jmp_placeholder();let fail=self.code.len();self.patch_rel32(unresolved,fail);
                // A failed exact join leaves a possibly live participant. Do
                // not return to code that could destroy or reuse its owner.
                // Terminate this process without unmapping the child mappings.
                self.emit(&[0xbf,103,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
                let done=self.code.len();self.patch_rel32(normal,done);
            }
            StdFn::ScopedWordCreate|StdFn::ScopedWordDrop|StdFn::ScopedWordLoad|StdFn::ScopedWordStore|StdFn::ScopedWordCas|StdFn::ScopedWordWait|StdFn::ScopedWordWake|StdFn::LinuxOsFileGuard|StdFn::HostSignal|StdFn::HostPollOne|StdFn::HostPollMany|StdFn::HostSocketOpen|StdFn::HostSocketOpen6|StdFn::HostSocketError|StdFn::HostSocketDisconnect|StdFn::HostSocketConnect|StdFn::HostSocketBind|StdFn::HostSocketConnect6|StdFn::HostSocketMulticast|StdFn::HostSocketBind6|StdFn::HostSocketListen|StdFn::HostSocketShutdown|StdFn::HostSocketNonblocking|StdFn::HostSocketAccept|StdFn::HostSocketPair|StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostXattrRemove|StdFn::HostInotifyOpen|StdFn::HostInotifyAdd|StdFn::HostInotifyRemove|StdFn::HostTimerfdCreate|StdFn::HostTimerfdSettime|StdFn::HostTimerfdGettime|StdFn::HostEpollOpen|StdFn::HostEpollCtl|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostMemfdCreate|StdFn::HostReadv2|StdFn::HostWritev2|StdFn::HostPread|StdFn::HostPwrite|StdFn::HostFdDup3|StdFn::HostFdPipe|StdFn::HostFdDup|StdFn::HostFdSync|StdFn::HostFdDataSync|StdFn::HostMemfdGetSeals|StdFn::HostMemfdAddSeal|StdFn::HostEventfdOpen|StdFn::HostPidfdOpen|StdFn::HostPidfdSendSignal|StdFn::HostSocketOption|StdFn::HostSocketTimeout|StdFn::HostSocketMulticastInterface|StdFn::HostSocketIpOption|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostCreateNew|StdFn::HostRenameNew|StdFn::HostClockRead|StdFn::HostEnvCount|StdFn::HostEnvAt|StdFn::HostArgCount|StdFn::HostArgAt|StdFn::HostOpen|StdFn::HostReadByte|StdFn::HostWriteByte|StdFn::HostClose|StdFn::HostRead|StdFn::HostWrite|StdFn::HostRun|StdFn::HostChmod|StdFn::HostMkdir|StdFn::HostRemove|StdFn::HostRename|StdFn::HostOpenDir|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostFstat|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetrandom|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes|StdFn::HostGetpriority|StdFn::HostIoprioGet|StdFn::HostSchedGetscheduler|StdFn::HostSchedGetparam|StdFn::HostSchedGetPriorityMin|StdFn::HostSchedGetPriorityMax|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostFallocate|StdFn::HostFadvise64|StdFn::HostSyncFileRange|StdFn::HostSyncfs|StdFn::HostFlock|StdFn::HostSendfile|StdFn::HostCopyFileRange|StdFn::HostClockRes|StdFn::HostClockSleep|StdFn::HostEpollPwait2|StdFn::HostIdentity|StdFn::HostSessionQuery|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostGroupsCount|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSeek|StdFn::HostTruncate|StdFn::MapPages|StdFn::ProtectPages|StdFn::UnmapPages|StdFn::MappedLen|StdFn::MappedRead|StdFn::MappedWrite|StdFn::AdvisePages|StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostPreadv2|StdFn::HostPwritev2|StdFn::HostSplice|StdFn::HostVmsplice|StdFn::HostTee|StdFn::Msync|StdFn::Mincore|StdFn::Mlock|StdFn::Munlock|StdFn::Mlock2|StdFn::HostXattrPathGet|StdFn::HostXattrPathSet|StdFn::HostXattrPathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathGet|StdFn::HostXattrLpathSet|StdFn::HostXattrLpathList|StdFn::HostXattrLpathRemove|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg|StdFn::HostNanosleep|StdFn::HostMembarrier|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostAccess|StdFn::HostFaccessat|StdFn::HostFaccessat2|StdFn::HostStatfs|StdFn::HostFstatfs|StdFn::HostFchmod|StdFn::HostFchmodat|StdFn::HostFchown|StdFn::HostFchownat|StdFn::HostLchown|StdFn::HostMkdirat|StdFn::HostTruncatePath|StdFn::HostSetpgid|StdFn::HostSetsid|StdFn::HostSetpriority|StdFn::HostSetrlimit|StdFn::HostReadahead|StdFn::HostOpenat2|StdFn::HostPidfdGetfd|StdFn::HostUtime|StdFn::HostUtimes|StdFn::HostFutimesat|StdFn::HostUtimensat|StdFn::HostRunAt|StdFn::FutexWaitv|StdFn::FutexWake|StdFn::HostSigProcmask|StdFn::HostSigpending|StdFn::HostSigsuspend|StdFn::HostSigtimedwait|StdFn::HostSigqueue|StdFn::HostTgSigqueue|StdFn::HostSignalfd|StdFn::HostTgkill|StdFn::HostPselect|StdFn::HostWaitid|StdFn::HostSchedYield|StdFn::HostSchedSetparam|StdFn::HostSchedSetscheduler|StdFn::HostSchedSetaffinity|StdFn::HostSchedSetattr=>{
                // Preserve Golda callee-live and expression scratch registers.
                // Evaluate operands left-to-right before populating syscall ABI.
                self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]);
                for (index,arg) in args.iter().enumerate() {
                    self.emit_expr(arg,func,name_to_idx);self.code.push(0x50);
                    if (matches!(sfn,StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrRemove|StdFn::HostInotifyAdd|StdFn::HostMemfdCreate|StdFn::HostCreateNew|StdFn::HostRenameNew|StdFn::HostLstat|StdFn::HostOpen|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostChmod|StdFn::HostMkdir|StdFn::HostRemove|StdFn::HostOpenDir|StdFn::HostRename|StdFn::HostRun|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostAccess|StdFn::HostFaccessat|StdFn::HostFaccessat2|StdFn::HostStatfs|StdFn::HostFchmodat|StdFn::HostFchownat|StdFn::HostLchown|StdFn::HostMkdirat|StdFn::HostTruncatePath|StdFn::HostUtime|StdFn::HostUtimes) && index==0)||(matches!(sfn,StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadDir|StdFn::HostPread|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetrandom|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostPwrite|StdFn::HostRead|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostRenameNew|StdFn::HostRename|StdFn::HostRun|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostClockRes|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs|StdFn::HostFutimesat|StdFn::HostUtimensat|StdFn::HostOpenat2|StdFn::HostRunAt)&&index==1)||(matches!(sfn,StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrRemove|StdFn::HostInotifyAdd|StdFn::HostMemfdCreate|StdFn::HostCreateNew|StdFn::HostRenameNew|StdFn::HostLstat|StdFn::HostOpen|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes|StdFn::HostChmod|StdFn::HostMkdir|StdFn::HostRemove|StdFn::HostOpenDir|StdFn::HostRename|StdFn::HostRun) && index==0)||(matches!(sfn,StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadDir|StdFn::HostPread|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostPwrite|StdFn::HostRead|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostRenameNew|StdFn::HostRename|StdFn::HostRun|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostClockRes|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime)&&index==1)||(matches!(sfn,StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom) && index==4)||(matches!(sfn,StdFn::HostReadv2|StdFn::HostWritev2) && (index==1 || index==2))||(matches!(sfn,StdFn::ScopedWordCreate|StdFn::ScopedWordDrop) && index==1)||(matches!(sfn,StdFn::HostEpollPwait|StdFn::HostEpollPwait2) && index==3)|(matches!(sfn,StdFn::HostEpollPwait) && index==3)||(sfn==StdFn::MapPages && index==1)||(sfn==StdFn::HostPollMany && index==0)||(sfn==StdFn::ProtectPages && index==2)||(sfn==StdFn::UnmapPages && index==1)||(matches!(sfn,StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostPreadv2|StdFn::HostPwritev2|StdFn::HostUtimensat|StdFn::HostRunAt) && (index==1 || index==2))||(sfn==StdFn::HostVmsplice && index==1)||(sfn==StdFn::Mincore && index==3)||(matches!(sfn,StdFn::HostSigProcmask) && index==2)||(matches!(sfn,StdFn::HostSigpending) && index==0)||(matches!(sfn,StdFn::HostWaitid) && index==3)||(matches!(sfn,StdFn::HostPselect) && index==0)||(matches!(sfn,StdFn::HostSchedSetattr) && index==1)
                ||(matches!(sfn,StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove) && index==0)
                ||(matches!(sfn,StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove) && index==1)
                ||(matches!(sfn,StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg) && index==1)
                ||(matches!(sfn,StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg) && index==2)
                ||(sfn==StdFn::HostSocketRecvMmsg && index==3) {self.code.push(0x52);}
                }
                // The Linux and Win64 host helpers share the same argument ABI
                // (rdi/rsi = first pair, rdx/rcx = second pair, r8 = count), so
                // one pop sequence is correct for both targets.
                match sfn {
                    StdFn::HostEnvCount|StdFn::HostArgCount=>{if self.target==TargetOs::LinuxX86_64 {self.emit_lea_r10_bss(0x120);self.emit(&[0x49,0x8b,0x3a]);}},
                    StdFn::HostEnvAt|StdFn::HostArgAt=>{self.code.push(0x5f);if self.target==TargetOs::LinuxX86_64 {self.emit_lea_r10_bss(0x120);self.emit(&[0x49,0x8b,0x32]);}},
                    StdFn::HostReadv2|StdFn::HostWritev2=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostPread|StdFn::HostPwrite|StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostUtimes|StdFn::HostUtimensat|StdFn::HostRunAt|StdFn::HostOpenat2=>self.emit(&[0x41,0x59,0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostRead|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketRecv=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostSocketRecvMmsg|StdFn::HostFutimesat=>self.emit(&[0x41,0x5a,0x41,0x59,0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostRun|StdFn::HostLinkat|StdFn::HostPreadv2|StdFn::HostPwritev2=>self.emit(&[0x41,0x5a,0x41,0x59,0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostSchedGetscheduler|StdFn::HostSchedGetPriorityMin|StdFn::HostSchedGetPriorityMax|StdFn::HostNanosleep|StdFn::HostMembarrier|StdFn::HostSigsuspend=>self.emit(&[0x5f]),
                    StdFn::HostGetpriority|StdFn::HostIoprioGet=>self.emit(&[0x5e,0x5f]),
                    StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostSetpriority|StdFn::HostSetrlimit|StdFn::HostReadahead=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::HostMemfdCreate|StdFn::HostCreateNew|StdFn::HostOpenDir=>self.emit(&[0x5e,0x5f]),
                    StdFn::HostLstat|StdFn::HostStatfs|StdFn::HostLchown|StdFn::HostMkdirat|StdFn::HostUtime|StdFn::FutexWaitv|StdFn::HostSigProcmask|StdFn::HostTgSigqueue=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes|StdFn::HostSigpending|StdFn::HostSignalfd|StdFn::HostSchedSetparam|StdFn::HostSchedSetaffinity=>self.emit(&[0x5e,0x5f]),
                    StdFn::HostClockRead=>{
                        if self.target != TargetOs::WindowsX86_64 { self.emit(&[0x5a,0x5e,0x5f]); }
                        // Windows: no __rt_host_clock_read helper; no-op below.
                    },
                    StdFn::HostSeek|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostReadDir|StdFn::HostPollOne|StdFn::HostSocketConnect|StdFn::HostSocketBind|StdFn::HostSocketOption|StdFn::HostSocketTimeout|StdFn::HostSocketMulticastInterface|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostFstatfs|StdFn::HostFchown|StdFn::HostTruncatePath|StdFn::HostSigtimedwait|StdFn::HostSigqueue|StdFn::HostTgkill|StdFn::HostSchedSetscheduler|StdFn::HostPselect|StdFn::HostSchedSetattr=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::HostSocketConnect6|StdFn::HostSocketMulticast|StdFn::HostSocketBind6=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostSocketIpOption=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostPollMany|StdFn::HostEpollWait|StdFn::HostEpollCtl|StdFn::HostTimerfdSettime|StdFn::HostFallocate|StdFn::HostFadvise64|StdFn::HostSyncFileRange|StdFn::HostSendfile|StdFn::HostVmsplice|StdFn::HostTee|StdFn::Msync=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostEpollPwait|StdFn::HostEpollPwait2=>self.emit(&[0x41,0x59,0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostCopyFileRange|StdFn::HostSplice|StdFn::Mincore=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostXattrGet|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostFstatat|StdFn::HostFaccessat|StdFn::HostFaccessat2|StdFn::HostFchmodat=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostXattrSet|StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostStatx|StdFn::HostFchownat=>self.emit(&[0x41,0x59,0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostXattrList|StdFn::HostXattrRemove|StdFn::HostAccess=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::HostInotifyAdd|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove|StdFn::Mlock2=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::ScopedWordStore|StdFn::ScopedWordWait|StdFn::ScopedWordWake=>self.emit(&[0x5e,0x5f]),
                    StdFn::ScopedWordCas=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::HostFdDup3|StdFn::HostInotifyRemove|StdFn::HostMemfdAddSeal|StdFn::HostSocketListen|StdFn::HostSocketShutdown|StdFn::HostSocketNonblocking|StdFn::HostEventfdOpen|StdFn::HostPidfdSendSignal|StdFn::HostTimerfdCreate|StdFn::HostFlock|StdFn::HostClockSleep|StdFn::HostSessionQuery|StdFn::HostFchmod|StdFn::HostSetpgid|StdFn::HostPidfdGetfd=>self.emit(&[0x5e,0x5f]),
                    StdFn::HostRenameNew|StdFn::HostRename=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::HostOpen|StdFn::HostChmod|StdFn::HostMkdir|StdFn::HostRemove=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::HostTruncate|StdFn::HostWriteByte|StdFn::HostSignal=>self.emit(&[0x5e,0x5f]),
                    StdFn::ScopedWordCreate|StdFn::ScopedWordDrop|StdFn::MapPages|StdFn::UnmapPages|StdFn::Mlock|StdFn::Munlock|StdFn::FutexWake=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::ProtectPages=>self.emit(&[0x59,0x5a,0x5e,0x5f]),
                    StdFn::MappedRead|StdFn::AdvisePages=>self.emit(&[0x5e,0x5f]),
                    StdFn::MappedWrite=>self.emit(&[0x5a,0x5e,0x5f]),
                    StdFn::LinuxOsFileGuard|StdFn::HostSocketPair|StdFn::HostGroupsCount|StdFn::HostSetsid|StdFn::HostSchedYield=>{},
                    StdFn::HostWaitid=>self.emit(&[0x41,0x58,0x59,0x5a,0x5e,0x5f]),
                    _=>self.code.push(0x5f),
                }
                // Windows has no POSIX permission bits and no __rt_host_chmod
                // helper: make chmod a successful no-op instead of failing to
                // link. POSIX mode is only meaningful on Linux.
                if matches!(sfn, StdFn::LinuxOsFileGuard) {
                    self.emit(&[0x31, 0xC0]); // target-gate marker, otherwise a no-op
                } else if self.target == TargetOs::WindowsX86_64 && matches!(sfn, StdFn::HostChmod) {
                    self.emit(&[0x31, 0xC0]); // xor eax, eax (success)
                } else if self.target == TargetOs::WindowsX86_64 && matches!(sfn, StdFn::HostClockRead) {
                    // No __rt_host_clock_read Win64 helper: return 0 (epoch 0).
                    self.emit(&[0x31, 0xC0]); // xor eax, eax
                } else if self.target == TargetOs::WindowsX86_64 && matches!(sfn, StdFn::HostRename) {
                    // No __rt_host_rename Win64 helper: route to __rt_host_rename_new
                    // (MoveFileExW). Same ABI (rdi/rsi = src, rdx/rcx = dst).
                    self.emit_call_rt("__rt_host_rename_new");
                } else {
                    self.emit_call_rt(crate::host_runtime_x86::name(sfn).unwrap());
                }
                self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]);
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
                    // Windows: __rt_host_open(path, 1) -> fd; __rt_host_write(fd, content, 0, len); __rt_host_close(fd)
                    self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]); // push rdi,rsi,r8,r9,r10,r11
                    // Evaluate content FIRST so it sits deeper on the stack; path evaluated last is on top.
                    self.emit_expr(&args[1], func, name_to_idx); // rax=content_ptr, rdx=content_len
                    self.code.push(0x50); // push content_ptr
                    self.code.push(0x52); // push content_len (rdx)
                    // Evaluate path: rax=path_ptr, rdx=path_len
                    self.emit_expr(&args[0], func, name_to_idx);
                    // open: rdi=path_ptr, rsi=path_len, rdx=1 (write mode, CREATE_ALWAYS)
                    self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (path_ptr)
                    self.emit(&[0x48, 0x89, 0xD6]); // mov rsi, rdx (path_len)
                    self.emit(&[0xBA, 0x01, 0x00, 0x00, 0x00]); // mov edx, 1
                    self.emit_call_rt("__rt_host_open"); // rax = fd
                    // test rax, rax; js error (rel32) — negative fd = open failed
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x8C]);
                    let p_err = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    // Success: rax=fd. Save fd in r12 (callee-saved in Win64;
                    // the host helpers preserve it via FRAME, and WriteFile
                    // uses no other r12 scratch). Pop content from the stack.
                    self.emit(&[0x49, 0x89, 0xC4]); // mov r12, rax (save fd)
                    self.code.push(0x5A); // pop rdx = content_len
                    self.code.push(0x5E); // pop rsi = content_ptr
                    // write: rdi=fd(r12), rsi=content_ptr, rdx=content_len(buf_len), rcx=0(offset), r8=content_len(count)
                    self.emit(&[0x4C, 0x89, 0xE7]); // mov rdi, r12 (fd)
                    self.emit(&[0x48, 0x31, 0xC9]); // xor rcx, rcx (offset = 0, full 64-bit)
                    self.emit(&[0x49, 0x89, 0xD0]); // mov r8, rdx (count = content_len)
                    self.emit_call_rt("__rt_host_write"); // rax = bytes_written
                    // Save result, close fd, restore result
                    self.code.push(0x50); // push bytes_written
                    self.emit(&[0x4C, 0x89, 0xE7]); // mov rdi, r12 (fd)
                    self.emit_call_rt("__rt_host_close");
                    self.code.push(0x58); // pop rax = bytes_written
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let p_skip = self.emit_jmp_placeholder(); // jmp done
                    // Error path: rax = negative fd (error code), survives restore (restore doesn't touch rax)
                    let err_pos = self.code.len();
                    self.patch_rel32(p_err, err_pos);
                    self.code.push(0x5A); // pop rdx (discard content_len)
                    self.code.push(0x5E); // pop rsi (discard content_ptr)
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let end_pos = self.code.len();
                    self.patch_rel32(p_skip, end_pos);
                }
            }
            StdFn::Fsqrt => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                self.emit(&[0xF2, 0x0F, 0x51, 0xC0]); // sqrtsd xmm0, xmm0
                self.emit(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
            }
            StdFn::RsqrtFast => {
                // Defined over the full binary64 domain as RN(1 / RN(sqrt(x))).
                // A binary32 rsqrt seed is invalid for tiny/huge f64 operands,
                // and two Newton steps do not establish the advertised bound.
                self.emit_expr(&args[0],func,name_to_idx);
                self.emit_movq_xmm_from_rax(0);
                self.emit(&[0xF2,0x0F,0x51,0xC0]); // sqrtsd xmm0, xmm0
                self.emit_mov_rax_imm(1.0f64.to_bits() as i64);self.emit_movq_xmm_from_rax(1);
                self.emit(&[0xF2,0x0F,0x5E,0xC8]); // divsd xmm1, xmm0
                self.emit_movq_rax_from_xmm(1);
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
                // CVTT's indefinite MIN sentinel is not the language's
                // saturating conversion: NaN -> 0, positive overflow -> MAX.
                self.emit(&[0x48,0x89,0xC1,0x48,0xF7,0xD9,0x0F,0x81]); // neg rcx; jno done
                let normal=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x66,0x0F,0x2E,0xC0,0x0F,0x8A]); // unordered input
                let nan=self.code.len();self.emit(&[0,0,0,0]);
                self.emit_movq_rax_from_xmm(0);self.emit(&[0x48,0x85,0xC0,0x0F,0x88]);
                let negative=self.code.len();self.emit(&[0,0,0,0]);
                self.emit_mov_rax_imm(i64::MAX);let positive_done=self.emit_jmp_placeholder();
                self.patch_rel32(negative,self.code.len());self.emit_mov_rax_imm(i64::MIN);let negative_done=self.emit_jmp_placeholder();
                self.patch_rel32(nan,self.code.len());self.emit(&[0x31,0xC0]);
                let done=self.code.len();for patch in [normal,positive_done,negative_done]{self.patch_rel32(patch,done);}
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
                // Source calls lower to runtime/host/utf8.gld. Raw intrinsic SIR
                // must fail the target gate, never report unconditional success.
                self.emit(&[0x0f,0x0b]);
            }
            StdFn::Fabs => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x0F, 0xBA, 0xF0, 0x3F]); // btr rax, 63 (clear IEEE-754 sign bit!)
            }
            StdFn::Copysign => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx); // rax = sgn
                self.code.push(0x59); // rcx = mag
                self.emit(&[0x48, 0x0F, 0xBA, 0xF1, 0x3F]); // btr rcx, 63
                self.emit(&[0x48, 0xC1, 0xE8, 0x3F, 0x48, 0xC1, 0xE0, 0x3F, 0x48, 0x09, 0xC8]);
            }
            StdFn::Fmin | StdFn::Fmax => {
                self.emit_expr(&args[0],func,name_to_idx);self.code.push(0x50);
                self.emit_expr(&args[1],func,name_to_idx);self.code.push(0x59); // rcx=a, rax=b
                self.emit_movq_xmm_from_rax(1);self.emit(&[0x66,0x48,0x0F,0x6E,0xC1]); // xmm0=a
                self.emit(&[0x66,0x0F,0x2E,0xC0,0x0F,0x8A]);let a_nan=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x66,0x0F,0x2E,0xC9,0x0F,0x8A]);let b_nan=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x66,0x0F,0x2E,0xC1,0x0F,0x85]);let unequal=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(if sfn==StdFn::Fmin{&[0x48,0x09,0xC8]}else{&[0x48,0x21,0xC8]}); // signed-zero tie
                let equal_done=self.emit_jmp_placeholder();
                self.patch_rel32(unequal,self.code.len());self.emit(&[0xF2,0x0F,if sfn==StdFn::Fmin{0x5D}else{0x5F},0xC1]);self.emit_movq_rax_from_xmm(0);let numeric_done=self.emit_jmp_placeholder();
                self.patch_rel32(a_nan,self.code.len());self.emit(&[0x66,0x0F,0x2E,0xC9,0x0F,0x8B]);let b_numeric=self.code.len();self.emit(&[0,0,0,0]);
                self.emit(&[0x48,0x89,0xC8,0x48,0x0F,0xBA,0xE8,0x33]); // both NaN: quiet first payload
                let both_done=self.emit_jmp_placeholder();
                self.patch_rel32(b_nan,self.code.len());self.emit(&[0x48,0x89,0xC8]);
                let done=self.code.len();for patch in [equal_done,numeric_done,b_numeric,both_done]{self.patch_rel32(patch,done);}
            }
            StdFn::Ffloor | StdFn::Fceil | StdFn::Ftrunc | StdFn::Fround => {
                self.emit_expr(&args[0],func,name_to_idx);self.emit_float_round(sfn);
            }
            StdFn::SpinLoopHint => {
                self.emit(&[0xF3, 0x90, 0x31, 0xC0]); // pause; xor eax, eax
            }
            StdFn::AtomicLoad => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC1, 0x5E, 0x31, 0xC0]); // rcx = idx, rsi = buf, rax = 0
                self.emit(&[0x48, 0x3B, 0x0E, 0x73, 0x05]); // cmp rcx, [rsi]; jae skip
                self.emit(&[0x48, 0x8B, 0x44, 0xCE, 0x08]); // mov rax, [rsi + rcx*8 + 8]
            }
            StdFn::AtomicStore => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[2], func, name_to_idx);
                self.emit(&[0x59, 0x5E]); // rcx = idx, rsi = buf, rax = val
                self.emit(&[0x48, 0x3B, 0x0E, 0x73, 0x05]); // cmp rcx, [rsi]; jae skip
                self.emit(&[0x48, 0x87, 0x44, 0xCE, 0x08]); // xchg [rsi + rcx*8 + 8], rax (SeqCst!)
            }
            StdFn::AtomicFetchAdd => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[2], func, name_to_idx);
                self.emit(&[0x59, 0x5E]); // rcx = idx, rsi = buf, rax = delta
                self.emit(&[0x48, 0x3B, 0x0E, 0x73, 0x07]); // skip the entire 7-byte locked instruction
                self.emit(&[0xF0, 0x48, 0x0F, 0xC1, 0x44, 0xCE, 0x08]); // lock xadd [rsi + rcx*8 + 8], rax
            }
            StdFn::AtomicCas => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[2], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[3], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC2, 0x58, 0x59, 0x5E]); // rdx=desired, rax=expected, rcx=idx, rsi=buf
                self.emit(&[0x48, 0x3B, 0x0E, 0x73, 0x07]); // skip the entire 7-byte locked instruction
                self.emit(&[0xF0, 0x48, 0x0F, 0xB1, 0x54, 0xCE, 0x08]); // lock cmpxchg [rsi + rcx*8 + 8], rdx
            }
            StdFn::BufFill => {
                // `buf_fill(buf, off, count, val)`
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[2], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[3], func, name_to_idx);
                // rax=val, pop r8 (count), pop rcx (off), pop rsi (buf)
                self.emit(&[0x41, 0x58, 0x59, 0x5E]);
                let lp = self.code.len();
                self.emit(&[0x4D, 0x85, 0xC0, 0x7E, 0x00]); // test r8, r8; jle done
                let p1 = self.code.len() - 1;
                self.emit(&[0x48, 0x3B, 0x0E, 0x73, 0x00]); // cmp rcx, [rsi]; jae done
                let p2 = self.code.len() - 1;
                self.emit(&[0x48, 0x89, 0x44, 0xCE, 0x08]); // mov [rsi + rcx*8 + 8], rax
                self.emit(&[0x48, 0xFF, 0xC1, 0x49, 0xFF, 0xC8]); // inc rcx; dec r8
                let back = (lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back as u8]);
                let done = self.code.len();
                self.code[p1] = (done - (p1 + 1)) as u8;
                self.code[p2] = (done - (p2 + 1)) as u8;
            }
            StdFn::BufCopy => {
                // `buf_copy(dst, dst_off, src, src_off, count)`
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[2], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[3], func, name_to_idx);
                self.code.push(0x50);
                self.emit_expr(&args[4], func, name_to_idx);
                // rax=count, pop r9(src_off), pop rsi(src), pop r8(dst_off), pop rdi(dst)
                self.emit(&[0x41, 0x59, 0x5E, 0x41, 0x58, 0x5F]);
                let lp = self.code.len();
                self.emit(&[0x48, 0x85, 0xC0, 0x7E, 0x00]); // test rax, rax; jle done
                let p1 = self.code.len() - 1;
                self.emit(&[0x4C, 0x3B, 0x07, 0x73, 0x00]); // cmp r8, [rdi]; jae done
                let p2 = self.code.len() - 1;
                self.emit(&[0x4C, 0x3B, 0x0E, 0x73, 0x00]); // cmp r9, [rsi]; jae done
                let p3 = self.code.len() - 1;
                self.emit(&[0x4A, 0x8B, 0x4C, 0xCE, 0x08]); // mov rcx, [rsi + r9*8 + 8]
                self.emit(&[0x4A, 0x89, 0x4C, 0xC7, 0x08]); // mov [rdi + r8*8 + 8], rcx
                self.emit(&[0x49, 0xFF, 0xC0, 0x49, 0xFF, 0xC1, 0x48, 0xFF, 0xC8]); // inc r8; inc r9; dec rax
                let back = (lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back as u8]);
                let done = self.code.len();
                self.code[p1] = (done - (p1 + 1)) as u8;
                self.code[p2] = (done - (p2 + 1)) as u8;
                self.code[p3] = (done - (p3 + 1)) as u8;
            }
            StdFn::GetPid => {
                if self.target == TargetOs::LinuxX86_64 {
                    self.emit(&[0xB8, 39, 0, 0, 0, 0x0F, 0x05]); // sys_getpid
                } else {
                    self.emit_mov_rax_imm(1);
                }
            }
            StdFn::FileExists => {
                if self.target == TargetOs::LinuxX86_64 {
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax (path)
                    self.emit(&[0x48, 0xC7, 0xC7, 0x9C, 0xFF, 0xFF, 0xFF]); // AT_FDCWD
                    self.emit(&[0x31, 0xD2, 0x45, 0x31, 0xD2]); // O_RDONLY = 0, mode = 0
                    self.emit(&[0xB8, 0x01, 0x01, 0x00, 0x00, 0x0F, 0x05]); // sys_openat
                    self.emit(&[0x48, 0x85, 0xC0, 0x78, 0x00]); // test rax, rax; js missing
                    let p_miss = self.code.len() - 1;
                    self.emit(&[0x48, 0x89, 0xC7, 0xB8, 3, 0, 0, 0, 0x0F, 0x05]); // mov rdi, rax; sys_close
                    self.emit(&[0xB8, 1, 0, 0, 0, 0xEB, 0x02]); // mov eax, 1; jmp done
                    let miss_pos = self.code.len();
                    self.code[p_miss] = (miss_pos - (p_miss + 1)) as u8;
                    self.emit(&[0x31, 0xC0]); // xor eax, eax
                } else {
                    // Windows: __rt_host_open(path, 0) -> fd; if fd >= 0: __rt_host_close(fd); true else false
                    self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]); // push rdi,rsi,r8,r9,r10,r11
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.code.push(0x50); // push path_ptr
                    self.code.push(0x52); // push path_len (rdx)
                    self.code.push(0x5E); // pop rsi = path_len
                    self.code.push(0x5F); // pop rdi = path_ptr
                    self.emit(&[0x31, 0xD2]); // xor edx, edx (rdx = 0, read mode)
                    self.emit_call_rt("__rt_host_open"); // rax = fd
                    // test rax, rax; js missing (rel32)
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x8C]);
                    let p_miss2 = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    // Success: close fd, return true, then restore callee-live
                    self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (fd)
                    self.emit_call_rt("__rt_host_close");
                    self.emit(&[0xB8, 1, 0, 0, 0]); // mov eax, 1
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let p_skip = self.emit_jmp_placeholder(); // jmp done
                    // Missing: return false, restore callee-live
                    let missing_start = self.code.len();
                    self.emit(&[0x31, 0xC0]); // xor eax, eax
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let done_pos = self.code.len();
                    // js must land ON the missing branch, not past it (else rax keeps raw negative errno).
                    self.patch_rel32(p_miss2, missing_start);
                    self.patch_rel32(p_skip, done_pos);
                }
            }
            StdFn::FileSize => {
                if self.target == TargetOs::LinuxX86_64 {
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.emit(&[0x48, 0x89, 0xC6]); // mov rsi, rax (path)
                    self.emit(&[0x48, 0xC7, 0xC7, 0x9C, 0xFF, 0xFF, 0xFF]); // AT_FDCWD
                    self.emit(&[0x31, 0xD2, 0x45, 0x31, 0xD2]);
                    self.emit(&[0xB8, 0x01, 0x01, 0x00, 0x00, 0x0F, 0x05]); // sys_openat
                    self.emit(&[0x48, 0x85, 0xC0, 0x78, 0x00]); // test rax, rax; js missing
                    let p_miss = self.code.len() - 1;
                    self.emit(&[0x48, 0x89, 0xC7, 0x57]); // mov rdi, rax; push rdi (fd)
                    self.emit(&[0x48, 0x31, 0xF6, 0xBA, 2, 0, 0, 0]); // rsi=0 (64-bit), edx=SEEK_END(2)
                    self.emit(&[0xB8, 8, 0, 0, 0, 0x0F, 0x05]); // sys_lseek -> rax = size
                    self.emit(&[0x5F, 0x50]); // pop rdi(fd); push rax(size)
                    self.emit(&[0xB8, 3, 0, 0, 0, 0x0F, 0x05]); // sys_close
                    self.emit(&[0x58, 0xEB, 0x07]); // pop rax; jmp done
                    let miss_pos = self.code.len();
                    self.code[p_miss] = (miss_pos - (p_miss + 1)) as u8;
                    self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
                } else {
                    // Windows: __rt_host_open(path, 0) -> fd; __rt_host_seek(fd, 0, 2=END) -> size; __rt_host_close(fd)
                    self.emit(&[0x57,0x56,0x41,0x50,0x41,0x51,0x41,0x52,0x41,0x53]); // push rdi,rsi,r8,r9,r10,r11
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.code.push(0x50); // push path_ptr
                    self.code.push(0x52); // push path_len (rdx)
                    self.code.push(0x5E); // pop rsi = path_len
                    self.code.push(0x5F); // pop rdi = path_ptr
                    self.emit(&[0x31, 0xD2]); // xor edx, edx (rdx = 0, read mode)
                    self.emit_call_rt("__rt_host_open"); // rax = fd
                    // test rax, rax; js missing (rel32)
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x8C]);
                    let p_miss3 = self.code.len();
                    self.emit(&[0, 0, 0, 0]);
                    // Success: rax=fd. Keep fd on the stack for close; seek to
                    // end, then close and restore the size (rax is clobbered by
                    // close, so the size rides the stack across it).
                    self.emit(&[0x48, 0x89, 0xC7]); // mov rdi, rax (fd)
                    self.code.push(0x57); // push rdi (fd) for close -> [fd]
                    self.emit(&[0x48, 0x31, 0xF6]); // xor rsi, rsi (offset = 0, full 64-bit)
                    self.emit(&[0xBA, 0x02, 0x00, 0x00, 0x00]); // mov edx, 2 (SEEK_END)
                    self.emit_call_rt("__rt_host_seek"); // rax = new_pos (file size)
                    self.code.push(0x5F); // pop rdi = fd (for close), stack=[]
                    self.code.push(0x50); // push rax (size) -> [size]
                    self.emit_call_rt("__rt_host_close");
                    self.code.push(0x58); // pop rax = size
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let p_skip3 = self.emit_jmp_placeholder(); // jmp done
                    // Missing: return -1, restore callee-live
                    let missing_start3 = self.code.len();
                    self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1
                    self.emit(&[0x41,0x5b,0x41,0x5a,0x41,0x59,0x41,0x58,0x5e,0x5f]); // restore callee-live
                    let done_pos3 = self.code.len();
                    // js must land ON the missing branch, not past it (else rax keeps raw negative errno).
                    self.patch_rel32(p_miss3, missing_start3);
                    self.patch_rel32(p_skip3, done_pos3);
                }
            }
            StdFn::StrSlice | StdFn::SliceSubslice { .. } => {
                let elem_size = match sfn {
                    StdFn::SliceSubslice { elem_size } => elem_size,
                    _ => 1,
                };
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr, push len
                self.emit_expr(&args[1], func, name_to_idx);
                self.code.push(0x50); // push start
                self.emit_expr(&args[2], func, name_to_idx);
                // Uses ONLY volatile scratch `rax, rcx, rdx, r10, r11` (never clobbers `rsi, rdi, r8, r9`)!
                // r11 = end, pop r10 (start), pop rcx (len), pop rax (ptr)
                self.emit(&[0x49, 0x89, 0xC3, 0x41, 0x5A, 0x59, 0x58]);
                self.emit(&[0x31, 0xD2]); // xor edx, edx (rdx = 0)
                self.emit(&[0x4D, 0x85, 0xD2, 0x4C, 0x0F, 0x48, 0xD2]); // if r10 < 0: r10 = 0
                self.emit(&[0x49, 0x39, 0xCA, 0x4C, 0x0F, 0x4F, 0xD1]); // if r10 > rcx: r10 = rcx
                self.emit(&[0x4D, 0x39, 0xD3, 0x4D, 0x0F, 0x4C, 0xDA]); // if r11 < r10: r11 = r10
                self.emit(&[0x49, 0x39, 0xCB, 0x4C, 0x0F, 0x4F, 0xD9]); // if r11 > rcx: r11 = rcx
                self.emit(&[0x4C, 0x89, 0xDA, 0x4C, 0x29, 0xD2]); // mov rdx, r11; sub rdx, r10
                match elem_size {
                    1 => self.emit(&[0x4A, 0x8D, 0x04, 0x10]), // lea rax, [rax + r10]
                    2 => self.emit(&[0x4A, 0x8D, 0x04, 0x50]), // lea rax, [rax + r10*2]
                    4 => self.emit(&[0x4A, 0x8D, 0x04, 0x90]), // lea rax, [rax + r10*4]
                    8 => self.emit(&[0x4A, 0x8D, 0x04, 0xD0]), // lea rax, [rax + r10*8]
                    sz => {
                        self.emit(&[0x4D, 0x6B, 0xD2, sz]); // imul r10, r10, sz
                        self.emit(&[0x4C, 0x01, 0xD0]); // add rax, r10
                    }
                }
            }
            StdFn::FatPtrRawPtr => {
                // `emit_expr` on any 2-qword `str` / `&[T]` places `(ptr, len)` in `(rax, rdx)` — `rax` already holds `ptr`!
                self.emit_expr(&args[0], func, name_to_idx);
            }
            StdFn::FatPtrRawLen => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
            }
            StdFn::FatPtrMake => {
                // Fast zero-stack path when SROA scalarized `(ptr, len)` into physical GPRs!
                if let (SirExpr::Var(sp), SirExpr::Var(sl)) = (&args[0], &args[1]) {
                    if let (Some(hwp), Some(hwl)) = (self.slot_hw_reg[*sp], self.slot_hw_reg[*sl]) {
                        let (ep, lp) = Self::hw_reg_enc(hwp);
                        let (el, ll) = Self::hw_reg_enc(hwl);
                        self.emit(&[0x48 | (ep << 2), 0x89, 0xC0 | (lp << 3)]); // mov rax, <hwp>
                        self.emit(&[0x48 | (el << 2), 0x89, 0xC2 | (ll << 3)]); // mov rdx, <hwl>
                        return;
                    }
                }
                if self.scratch_depth < 2 && Self::expr_preserves_r10_r11(&args[1]) {
                    let d = self.scratch_depth;
                    self.emit_expr(&args[0], func, name_to_idx);
                    if d == 0 {
                        self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax (ptr)
                    } else {
                        self.emit(&[0x49, 0x89, 0xC3]); // mov r11, rax (ptr)
                    }
                    self.scratch_depth = d + 1;
                    self.emit_expr(&args[1], func, name_to_idx);
                    self.scratch_depth = d;
                    self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax (len)
                    if d == 0 {
                        self.emit(&[0x4C, 0x89, 0xD0]); // mov rax, r10 (ptr)
                    } else {
                        self.emit(&[0x4C, 0x89, 0xD8]); // mov rax, r11 (ptr)
                    }
                    return;
                }
                self.emit_expr(&args[0], func, name_to_idx);
                self.code.push(0x50); // push ptr
                self.emit_expr(&args[1], func, name_to_idx);
                self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax (len)
                self.code.push(0x58); // pop rax (ptr)
            }
            StdFn::MulHi64 | StdFn::UMulHi64 => {
                let is_unsigned = matches!(sfn, StdFn::UMulHi64);
                if self.scratch_depth == 0 && Self::expr_preserves_r10_r11(&args[1]) {
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.emit(&[0x49, 0x89, 0xC2]); // mov r10, rax
                    self.scratch_depth = 1;
                    self.emit_expr(&args[1], func, name_to_idx);
                    self.scratch_depth = 0;
                    if is_unsigned {
                        self.emit(&[0x49, 0xF7, 0xE2]); // mul r10 (unsigned RDX:RAX = RAX * R10)
                    } else {
                        self.emit(&[0x49, 0xF7, 0xEA]); // imul r10 (signed RDX:RAX = RAX * R10)
                    }
                    self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
                } else {
                    self.emit_expr(&args[0], func, name_to_idx);
                    self.code.push(0x50); // push lhs
                    self.emit_expr(&args[1], func, name_to_idx);
                    self.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (rhs)
                    self.code.push(0x58); // pop rax (lhs)
                    if is_unsigned {
                        self.emit(&[0x48, 0xF7, 0xE1]); // mul rcx
                    } else {
                        self.emit(&[0x48, 0xF7, 0xE9]); // imul rcx
                    }
                    self.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
                }
            }
            StdFn::StrTrim => {
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                let lhead = self.code.len();
                self.emit(&[0x48, 0x85, 0xD2, 0x7E, 0x00]); // test rdx, rdx; jle ldone
                let lp1 = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x08, 0x83, 0xF9, 0x20, 0x77, 0x00]); // movzx ecx, byte [rax]; cmp ecx, 32; ja ldone
                let lp2 = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xC0, 0x48, 0xFF, 0xCA]); // inc rax; dec rdx
                let lback = (lhead as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, lback as u8]);
                let ldone = self.code.len();
                self.code[lp1] = (ldone - (lp1 + 1)) as u8;
                self.code[lp2] = (ldone - (lp2 + 1)) as u8;

                let rhead = self.code.len();
                self.emit(&[0x48, 0x85, 0xD2, 0x7E, 0x00]); // test rdx, rdx; jle rdone
                let rp1 = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x4C, 0x10, 0xFF, 0x83, 0xF9, 0x20, 0x77, 0x00]); // movzx ecx, [rax+rdx-1]; cmp ecx, 32; ja rdone
                let rp2 = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xCA]); // dec rdx
                let rback = (rhead as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, rback as u8]);
                let rdone = self.code.len();
                self.code[rp1] = (rdone - (rp1 + 1)) as u8;
                self.code[rp2] = (rdone - (rp2 + 1)) as u8;
            }
            StdFn::StrEqIgnoreCase => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push ptr1, push len1
                self.emit_expr(&args[1], func, name_to_idx);
                // rdi=ptr2(rax), rcx=len2(rdx), pop rdx(len1), pop rsi(ptr1)
                self.emit(&[0x48, 0x89, 0xC7, 0x48, 0x89, 0xD1, 0x5A, 0x5E]);
                self.emit(&[0x31, 0xC0]); // eax = 0
                self.emit(&[0x48, 0x39, 0xCA, 0x75, 0x00]); // cmp rdx, rcx; jne end
                let p_end = self.code.len() - 1;
                let lp = self.code.len();
                self.emit(&[0x48, 0x85, 0xC9, 0x74, 0x00]); // test rcx, rcx; jz match_ok
                let p_ok = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x16, 0x0F, 0xB6, 0x07]); // movzx edx, [rsi]; movzx eax, [rdi]
                self.emit(&[0x44, 0x8D, 0x42, 0xBF, 0x41, 0x83, 0xF8, 0x1A, 0x73, 0x03, 0x83, 0xCA, 0x20]);
                self.emit(&[0x44, 0x8D, 0x40, 0xBF, 0x41, 0x83, 0xF8, 0x1A, 0x73, 0x03, 0x83, 0xC8, 0x20]);
                self.emit(&[0x39, 0xC2, 0x75, 0x00]); // cmp edx, eax; jne mismatch
                let p_mis = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC7, 0x48, 0xFF, 0xC9]); // inc rsi; inc rdi; dec rcx
                let back = (lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back as u8]);
                let match_ok_pos = self.code.len();
                self.emit(&[0xB8, 1, 0, 0, 0, 0xEB, 0x02]); // mov eax, 1; jmp end
                let mismatch_pos = self.code.len();
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                let end_pos = self.code.len();
                self.code[p_end] = (end_pos - (p_end + 1)) as u8;
                self.code[p_ok] = (match_ok_pos - (p_ok + 1)) as u8;
                self.code[p_mis] = (mismatch_pos - (p_mis + 1)) as u8;
            }
            StdFn::StrHash64 => {
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                self.emit(&[0x48, 0x89, 0xC6, 0x48, 0x89, 0xD1]); // rsi = ptr, rcx = len
                self.emit(&[0x48, 0xB8]);
                self.emit(&0xcbf29ce484222325u64.to_le_bytes()); // rax = FNV offset basis
                self.emit(&[0x49, 0xB8]);
                self.emit(&0x100000001b3u64.to_le_bytes()); // r8 = FNV prime
                let lp = self.code.len();
                self.emit(&[0x48, 0x85, 0xC9, 0x7E, 0x00]); // test rcx, rcx; jle done
                let p_done = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x16, 0x48, 0x31, 0xD0]); // movzx edx, byte [rsi]; xor rax, rdx
                self.emit(&[0x49, 0x0F, 0xAF, 0xC0]); // imul rax, r8
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9]); // inc rsi; dec rcx
                let back = (lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back as u8]);
                let done = self.code.len();
                self.code[p_done] = (done - (p_done + 1)) as u8;
            }
            StdFn::StrStartsWith => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push p1, push l1
                self.emit_expr(&args[1], func, name_to_idx);
                // rcx = l2, rdx = p2, pop rsi (l1), pop rdi (p1)
                self.emit(&[0x48, 0x89, 0xD1, 0x48, 0x89, 0xC2, 0x5E, 0x5F]);
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                self.emit(&[0x48, 0x39, 0xCE, 0x72, 0x00]); // cmp rsi, rcx; jb done
                let p_done = self.code.len() - 1;
                self.emit(&[0x48, 0x89, 0xCE]); // mov rsi, rcx
                self.emit_call_rt("__rt_str_eq");
                let done = self.code.len();
                self.code[p_done] = (done - (p_done + 1)) as u8;
            }
            StdFn::StrEndsWith => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push p1, push l1
                self.emit_expr(&args[1], func, name_to_idx);
                // rcx = l2, rdx = p2, pop rsi (l1), pop rdi (p1)
                self.emit(&[0x48, 0x89, 0xD1, 0x48, 0x89, 0xC2, 0x5E, 0x5F]);
                self.emit(&[0x31, 0xC0]); // xor eax, eax
                self.emit(&[0x48, 0x39, 0xCE, 0x72, 0x00]); // cmp rsi, rcx; jb done
                let p_done = self.code.len() - 1;
                self.emit(&[0x48, 0x29, 0xCE]); // sub rsi, rcx (l1 - l2)
                self.emit(&[0x48, 0x01, 0xF7]); // add rdi, rsi (p1 + l1 - l2)
                self.emit(&[0x48, 0x89, 0xCE]); // mov rsi, rcx (l2)
                self.emit_call_rt("__rt_str_eq");
                let done = self.code.len();
                self.code[p_done] = (done - (p_done + 1)) as u8;
            }
            StdFn::StrFind | StdFn::StrContains => {
                self.emit_expr(&args[0], func, name_to_idx);
                self.emit(&[0x50, 0x52]); // push p1, push l1
                self.emit_expr(&args[1], func, name_to_idx);
                // r10 = p2, r11 = l2, pop r9 (l1), pop r8 (p1)
                self.emit(&[0x49, 0x89, 0xC2, 0x49, 0x89, 0xD3, 0x41, 0x59, 0x41, 0x58]);
                self.emit(&[0x31, 0xC9]); // xor ecx, ecx (i = 0)
                self.emit(&[0x4D, 0x85, 0xDB, 0x74, 0x00]); // test r11, r11; jz found
                let p_empty_needle = self.code.len() - 1;
                self.emit(&[0x4D, 0x39, 0xD9, 0x72, 0x00]); // cmp r9, r11; jb not_found
                let p_short_hay = self.code.len() - 1;
                self.emit(&[0x4D, 0x29, 0xD9]); // sub r9, r11 (max_i = l1 - l2)

                let outer_lp = self.code.len();
                self.emit(&[0x4C, 0x39, 0xC9, 0x77, 0x00]); // cmp rcx, r9; ja not_found
                let p_outer_end = self.code.len() - 1;
                self.emit(&[0x31, 0xD2]); // xor edx, edx (j = 0)
                self.emit(&[0x49, 0x8D, 0x34, 0x08]); // lea rsi, [r8 + rcx]

                let inner_lp = self.code.len();
                self.emit(&[0x4C, 0x39, 0xDA, 0x73, 0x00]); // cmp rdx, r11; jae found
                let p_inner_found = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x04, 0x16]); // movzx eax, byte [rsi + rdx]
                self.emit(&[0x41, 0x0F, 0xB6, 0x3C, 0x12]); // movzx edi, byte [r10 + rdx]
                self.emit(&[0x39, 0xF8, 0x75, 0x00]); // cmp eax, edi; jne next_i
                let p_mismatch = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xC2]); // inc rdx
                let back_inner = (inner_lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back_inner as u8]);

                let next_i_pos = self.code.len();
                self.code[p_mismatch] = (next_i_pos - (p_mismatch + 1)) as u8;
                self.emit(&[0x48, 0xFF, 0xC1]); // inc rcx
                let back_outer = (outer_lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back_outer as u8]);

                let found_pos = self.code.len();
                self.code[p_empty_needle] = (found_pos - (p_empty_needle + 1)) as u8;
                self.code[p_inner_found] = (found_pos - (p_inner_found + 1)) as u8;
                self.emit(&[0x48, 0x89, 0xC8, 0xEB, 0x07]); // mov rax, rcx; jmp finish

                let not_found_pos = self.code.len();
                self.code[p_short_hay] = (not_found_pos - (p_short_hay + 1)) as u8;
                self.code[p_outer_end] = (not_found_pos - (p_outer_end + 1)) as u8;
                self.emit(&[0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF]); // mov rax, -1

                if matches!(sfn, StdFn::StrContains) {
                    self.emit(&[0x48, 0x85, 0xC0, 0x0F, 0x99, 0xC0, 0x0F, 0xB6, 0xC0]); // test rax, rax; setns al; movzx eax, al
                }
            }
            StdFn::StrParseInt => {
                self.emit_expr(&args[0], func, name_to_idx); // rax = ptr, rdx = len
                self.emit(&[0x48, 0x89, 0xC6, 0x48, 0x89, 0xD1]); // rsi = ptr, rcx = len
                self.emit(&[0x31, 0xC0, 0x45, 0x31, 0xC0]); // xor eax, eax; xor r8d, r8d

                let ws_lp = self.code.len();
                self.emit(&[0x48, 0x85, 0xC9, 0x7E, 0x00]); // test rcx, rcx; jle done
                let p_ws_done = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x16, 0x83, 0xFA, 0x20, 0x77, 0x00]); // movzx edx, [rsi]; cmp edx, 32; ja sign_chk
                let p_sign_chk = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9]); // inc rsi; dec rcx
                let back_ws = (ws_lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back_ws as u8]);

                let sign_chk_pos = self.code.len();
                self.code[p_sign_chk] = (sign_chk_pos - (p_sign_chk + 1)) as u8;
                self.emit(&[0x0F, 0xB6, 0x16]); // movzx edx, byte [rsi]
                self.emit(&[0x83, 0xFA, 0x2D, 0x75, 0x00]); // cmp edx, '-'; jne chk_plus
                let p_chk_plus = self.code.len() - 1;
                self.emit(&[0x41, 0xB8, 1, 0, 0, 0]); // mov r8d, 1
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9, 0xEB, 0x00]); // inc rsi; dec rcx; jmp dig_lp
                let p_jmp_dig = self.code.len() - 1;

                let chk_plus_pos = self.code.len();
                self.code[p_chk_plus] = (chk_plus_pos - (p_chk_plus + 1)) as u8;
                self.emit(&[0x83, 0xFA, 0x2B, 0x75, 0x00]); // cmp edx, '+'; jne dig_lp
                let p_no_plus = self.code.len() - 1;
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9]); // inc rsi; dec rcx

                let dig_lp = self.code.len();
                self.code[p_jmp_dig] = (dig_lp - (p_jmp_dig + 1)) as u8;
                self.code[p_no_plus] = (dig_lp - (p_no_plus + 1)) as u8;
                self.emit(&[0x48, 0x85, 0xC9, 0x7E, 0x00]); // test rcx, rcx; jle finish
                let p_dig_end = self.code.len() - 1;
                self.emit(&[0x0F, 0xB6, 0x16, 0x83, 0xEA, 0x30]); // movzx edx, [rsi]; sub edx, '0'
                self.emit(&[0x83, 0xFA, 0x09, 0x77, 0x00]); // cmp edx, 9; ja finish
                let p_non_dig = self.code.len() - 1;
                self.emit(&[0x48, 0x6B, 0xC0, 0x0A, 0x48, 0x01, 0xD0]); // imul rax, rax, 10; add rax, rdx
                self.emit(&[0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC9]); // inc rsi; dec rcx
                let back_dig = (dig_lp as isize - (self.code.len() as isize + 2)) as i8;
                self.emit(&[0xEB, back_dig as u8]);

                let finish_pos = self.code.len();
                self.code[p_dig_end] = (finish_pos - (p_dig_end + 1)) as u8;
                self.code[p_non_dig] = (finish_pos - (p_non_dig + 1)) as u8;
                self.emit(&[0x45, 0x85, 0xC0, 0x74, 0x03]); // test r8d, r8d; jz done
                self.emit(&[0x48, 0xF7, 0xD8]); // neg rax

                let done_pos = self.code.len();
                self.code[p_ws_done] = (done_pos - (p_ws_done + 1)) as u8;
            }
            _ => unreachable!("unsupported runtime intrinsic passed target capability gate"),
        }
    }

    /// AVX2 + scalar horizontal sum of `r8` elements starting at `rsi` with byte width `elem_size` (`1|2|4|8`)!
    fn emit_ptr_len_sum_avx2(&mut self, elem_size: u8, signed: bool) {
        self.emit(&[0x31, 0xC9, 0x31, 0xC0]); // xor ecx, ecx (i = 0); xor eax, eax (sum = 0)
        if self.cpu.avx2 {
            if elem_size == 1 && !signed {
                // 32-byte/iter AVX2 unsigned byte sum via `vpsadbw`!
                self.emit(&[0xC5, 0xFD, 0xEF, 0xC0]); // vpxor ymm0, ymm0, ymm0
                self.emit(&[0xC5, 0xED, 0xEF, 0xD2]); // vpxor ymm2, ymm2, ymm2
                self.emit(&[0x4D, 0x89, 0xC1, 0x49, 0x83, 0xE1, 0xE0]); // mov r9, r8; and r9, -32
                let vhead = self.code.len();
                self.emit(&[0x4C, 0x39, 0xC9, 0x0F, 0x8D]); // cmp rcx, r9; jge vdone
                let jge_vdone = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0xC5, 0xFE, 0x6F, 0x0C, 0x0E]); // vmovdqu ymm1, [rsi + rcx]
                self.emit(&[0xC5, 0xF5, 0xF6, 0xCA]); // vpsadbw ymm1, ymm1, ymm2
                self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                self.emit(&[0x48, 0x83, 0xC1, 0x20]); // add rcx, 32
                let jmp_v = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_v, vhead);
                let vdone = self.code.len();
                self.patch_rel32(jge_vdone, vdone);
                self.emit_hsum_ymm0_to_rax();
            } else if elem_size == 4 {
                // 4-lane/iter AVX2 `u23`/`u32`/`i32` widening sum (`vpmovzxdq` / `vpmovsxdq` + `vpaddq`)!
                self.emit(&[0xC5, 0xFD, 0xEF, 0xC0]); // vpxor ymm0, ymm0, ymm0
                self.emit(&[0x4D, 0x89, 0xC1, 0x49, 0x83, 0xE1, 0xFC]); // mov r9, r8; and r9, -4
                let vhead = self.code.len();
                self.emit(&[0x4C, 0x39, 0xC9, 0x0F, 0x8D]); // cmp rcx, r9; jge vdone
                let jge_vdone = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                let widen_op = if signed { 0x25 } else { 0x35 }; // vpmovsxdq vs vpmovzxdq
                self.emit(&[0xC4, 0xE2, 0x7D, widen_op, 0x0C, 0x8E]); // ymm1, xmmword [rsi + rcx*4]
                self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                self.emit(&[0x48, 0x83, 0xC1, 0x04]); // add rcx, 4
                let jmp_v = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_v, vhead);
                let vdone = self.code.len();
                self.patch_rel32(jge_vdone, vdone);
                self.emit_hsum_ymm0_to_rax();
            } else if elem_size == 8 {
                // 16-lane/iter (128 bytes = 2 cache lines/iter) 4-accumulator AVX2 `vpaddq` kernel!
                self.emit(&[0xC5, 0xFD, 0xEF, 0xC0]); // vpxor ymm0, ymm0, ymm0
                self.emit(&[0xC5, 0xF5, 0xEF, 0xC9]); // vpxor ymm1, ymm1, ymm1
                self.emit(&[0xC5, 0xED, 0xEF, 0xD2]); // vpxor ymm2, ymm2, ymm2
                self.emit(&[0xC5, 0xE5, 0xEF, 0xDB]); // vpxor ymm3, ymm3, ymm3
                self.emit(&[0x4D, 0x89, 0xC1, 0x49, 0x83, 0xE1, 0xF0]); // mov r9, r8; and r9, -16
                self.emit(&[0x4D, 0x85, 0xC9, 0x0F, 0x8E]); // test r9, r9; jle skip16
                let jle_skip16 = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                while (self.code.len() & 15) != 0 {
                    self.code.push(0x90);
                }
                let loop16 = self.code.len();
                self.emit(&[0xC5, 0xFD, 0xD4, 0x04, 0xCE]); // vpaddq ymm0, ymm0, [rsi + rcx*8]
                self.emit(&[0xC5, 0xF5, 0xD4, 0x4C, 0xCE, 0x20]); // vpaddq ymm1, ymm1, [rsi + rcx*8 + 32]
                self.emit(&[0xC5, 0xED, 0xD4, 0x54, 0xCE, 0x40]); // vpaddq ymm2, ymm2, [rsi + rcx*8 + 64]
                self.emit(&[0xC5, 0xE5, 0xD4, 0x5C, 0xCE, 0x60]); // vpaddq ymm3, ymm3, [rsi + rcx*8 + 96]
                self.emit(&[0x48, 0x83, 0xC1, 0x10]); // add rcx, 16
                self.emit(&[0x4C, 0x39, 0xC9, 0x0F, 0x8C]); // cmp rcx, r9; jl loop16
                let jl_back16 = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.patch_rel32(jl_back16, loop16);
                self.emit(&[0xC5, 0xFD, 0xD4, 0xC1]); // vpaddq ymm0, ymm0, ymm1
                self.emit(&[0xC5, 0xED, 0xD4, 0xD3]); // vpaddq ymm2, ymm2, ymm3
                self.emit(&[0xC5, 0xFD, 0xD4, 0xC2]); // vpaddq ymm0, ymm0, ymm2
                let skip16 = self.code.len();
                self.patch_rel32(jle_skip16, skip16);

                // 4-lane cleanup (`r9 = r8 & -4`)
                self.emit(&[0x4D, 0x89, 0xC1, 0x49, 0x83, 0xE1, 0xFC]); // mov r9, r8; and r9, -4
                let vhead = self.code.len();
                self.emit(&[0x4C, 0x39, 0xC9, 0x0F, 0x8D]); // cmp rcx, r9; jge vdone
                let jge_vdone = self.code.len();
                self.emit(&[0, 0, 0, 0]);
                self.emit(&[0xC5, 0xFD, 0xD4, 0x04, 0xCE]); // vpaddq ymm0, ymm0, [rsi + rcx*8]
                self.emit(&[0x48, 0x83, 0xC1, 0x04]); // add rcx, 4
                let jmp_v = self.emit_jmp_placeholder();
                self.patch_rel32(jmp_v, vhead);
                let vdone = self.code.len();
                self.patch_rel32(jge_vdone, vdone);
                self.emit_hsum_ymm0_to_rax();
            }
        }
        // Scalar tail `while rcx < r8` (`rax` holds accumulated sum)
        let shead = self.code.len();
        self.emit(&[0x4C, 0x39, 0xC1, 0x0F, 0x8D]); // cmp rcx, r8; jge sdone
        let jge_sdone = self.code.len();
        self.emit(&[0, 0, 0, 0]);
        self.emit(&[0x48, 0x89, 0xC2]); // mov rdx, rax (save running sum)
        self.emit_load_rax_rsi_rcx_typed(elem_size, signed, false);
        self.emit(&[0x48, 0x01, 0xD0]); // add rax, rdx
        self.emit(&[0x48, 0xFF, 0xC1]); // inc rcx
        let jmp_s = self.emit_jmp_placeholder();
        self.patch_rel32(jmp_s, shead);
        let sdone = self.code.len();
        self.patch_rel32(jge_sdone, sdone);
    }

    fn emit_hsum_ymm0_to_rax(&mut self) {
        self.emit(&[0xC4, 0xE3, 0x7D, 0x39, 0xC1, 0x01]); // vextracti128 xmm1, ymm0, 1
        self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]); // vpaddq xmm0, xmm0, xmm1
        self.emit(&[0xC5, 0xF9, 0x70, 0xC8, 0x4E]); // vpshufd xmm1, xmm0, 0x4E (swap 64-bit halves!)
        self.emit(&[0xC5, 0xF9, 0xD4, 0xC1]); // vpaddq xmm0, xmm0, xmm1
        self.emit(&[0xC4, 0xE1, 0xF9, 0x7E, 0xC0]); // vmovq rax, xmm0
        self.emit(&[0xC5, 0xF8, 0x77]); // vzeroupper
    }
}

#[cfg(test)]
mod function_size_tests {
    use super::CodegenX86_64;
    use crate::ast::TargetOs;
    use crate::cpu::CpuFeatures;
    use crate::frontend::SinglePassCompiler;

    #[test]
    fn single_function_size_matches_full_program_emission() {
        let source = r#"
            fn leaf(x: int) -> int { return x + 1 }
            fn helper(x: int) -> int {
                if x > 0 { return leaf(x) }
                return 0
            }
            fn unrelated(x: int) -> int { return x * 9 }
            fn scalar_branch(x: int) -> int {
                if x > 0 { return x + 1 }
                return x - 1
            }
            fn main() -> int { return helper(4) + unrelated(1) + scalar_branch(3) }
        "#;
        let program = SinglePassCompiler::new(source, TargetOs::LinuxX86_64)
            .compile_unoptimized()
            .unwrap();
        let cpu = CpuFeatures::baseline();
        let (_, _, symbols) =
            CodegenX86_64::compile_code_and_symbols(&program, TargetOs::LinuxX86_64, &cpu);

        for name in ["leaf", "helper", "unrelated", "scalar_branch", "main"] {
            let full_size = symbols
                .iter()
                .find_map(|(symbol, _, size)| (symbol == name).then_some(*size))
                .unwrap_or_else(|| {
                    panic!(
                        "function {name} missing from full emission: {:?}",
                        symbols
                            .iter()
                            .map(|(symbol, _, _)| symbol)
                            .collect::<Vec<_>>()
                    )
                });
            assert_eq!(
                CodegenX86_64::measure_function_code_size(&program, &cpu, name),
                Some(full_size),
                "single-function measurement differs for {name}"
            );
            assert_eq!(
                CodegenX86_64::measure_frontend_function_code_size(&program, &cpu, name),
                Some(full_size),
                "frontend measurement differs for {name}"
            );
        }
    }
}

// Isolated backend ABI test only. Production compilation still requires the
// mandatory fail-closed SIR receipt; this test deliberately calls the private
// emitter on a synthetic program with an integer mapping address so it can
// exercise register marshalling before scoped provenance exists.
#[cfg(all(test,target_os="linux",target_arch="x86_64"))]
mod scoped_word_lowering_tests {
    use super::*;
    use crate::ast::{Interval,LocalSlot,OptTier};
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering},time::{Duration,Instant}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    fn replace_executable(path:&std::path::Path,bytes:&[u8]) {
        // Fault-injection tests deliberately let unresolved forked children
        // outlive their parent. Unlink the old image before writing a new
        // inode, rather than truncating an executable they may still map.
        if let Err(e)=std::fs::remove_file(path) {
            assert_eq!(e.kind(),std::io::ErrorKind::NotFound,"remove fixture: {e}");
        }
        std::fs::write(path,bytes).unwrap();
        std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    fn spawn_fixture(path:&std::path::Path)->std::process::Child {
        // A concurrent test's fork can briefly inherit a writable descriptor
        // before CLOEXEC closes it. Retry only Linux ETXTBSY, with a bound.
        let start=Instant::now();
        loop {match Command::new(path).spawn() {
            Ok(child)=>return child,
            Err(e) if e.raw_os_error()==Some(26) && start.elapsed()<Duration::from_secs(3)=>
                std::thread::sleep(Duration::from_millis(5)),
            Err(e)=>panic!("cannot spawn scoped fixture: {e}"),
        }}
    }
    fn call(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
    fn check(lhs:SirExpr,rhs:i64)->SirStmt {
        let cond=SirExpr::Binary {op:BinOp::Eq,lhs:Box::new(lhs),rhs:Box::new(SirExpr::Int(rhs)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
        SirStmt::Expr(call(StdFn::Assert,vec![cond]))
    }
    #[test]
    fn scoped_fixture_retries_transient_text_busy_and_replaces_live_image() {
        let program=crate::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();
        let binary=CodegenX86_64::emit_binary(&program,TargetOs::LinuxX86_64).unwrap();
        let path=std::env::temp_dir().join(format!("golda-scope-busy-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        replace_executable(&path,&binary);
        let writer=std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let releaser=std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(50));drop(writer);});
        let mut child=spawn_fixture(&path);releaser.join().unwrap();
        assert!(child.wait().unwrap().success());
        // A second executable can be published at the same pathname while an
        // existing process still has the first inode open for writing.
        let writer=std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        replace_executable(&path,&binary);
        let mut child=spawn_fixture(&path);assert!(child.wait().unwrap().success());drop(writer);
        let _=std::fs::remove_file(path);
    }
    #[test]
    fn private_structured_run_relocates_worker_and_joins_before_return() {
        let src="fn worker(p:int, i:int)->int { return p + i } fn main()->int { let base=std.sched.mmap(4096); let status=std.sched.mmap(4096); return worker(std.sched.load(base), std.sched.load(status)) }";
        let mut program=crate::compile_to_sir_with_tier(src,OptTier::O0).unwrap();
        let worker=program.funcs.iter().position(|f|f.name=="worker").unwrap();
        let participant=program.funcs[worker].params[0].2;
        let index=program.funcs[worker].params[1].2;
        let old=program.funcs[worker].locals.len();
        program.funcs[worker].locals.push(LocalSlot {name:"old".into(),ty:Type::int(),qword_count:1});
        let bin=|op,lhs,rhs|SirExpr::Binary {op,lhs:Box::new(lhs),rhs:Box::new(rhs),
            lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
        let bounds=|op,n|SirStmt::If {cond:bin(op,SirExpr::Var(index),SirExpr::Int(n)),
            then_body:vec![SirStmt::Return(Some(SirExpr::Int(1)))],else_body:vec![]};
        // Concurrent CAS loop sets exactly one bit for each callback index.
        // The final mask validates both the worker's SysV index argument and
        // atomic participation, not merely that at least one callback ran.
        let mask=bin(BinOp::Shl,SirExpr::Int(1),SirExpr::Var(index));
        let updated=bin(BinOp::BitOr,SirExpr::Var(old),mask);
        let cas=call(StdFn::ScopedWordCas,vec![SirExpr::Var(participant),SirExpr::Var(old),updated]);
        program.funcs[worker].body=vec![bounds(BinOp::Lt,0),bounds(BinOp::Ge,4),
            SirStmt::Let {slot:old,init:SirExpr::Int(0)},
            SirStmt::While {cond:SirExpr::Bool(true),body:vec![
                SirStmt::Assign {slot:old,val:call(StdFn::ScopedWordLoad,vec![SirExpr::Var(participant)])},
                SirStmt::If {cond:bin(BinOp::Eq,cas,SirExpr::Var(old)),then_body:vec![SirStmt::Break],else_body:vec![]},
            ]},SirStmt::Return(Some(SirExpr::Int(0))),
        ];
        // Symbol goes through the string-pool owner; it is appended, not deduplicated,
        // so the index is the same one a fresh pool entry gets.
        let mut pool=crate::typed_ids::StringPool::from_published(std::mem::take(&mut program.strings));
        let symbol_ref=pool.push_pending("worker".into());
        let symbol=pool.index_of(symbol_ref).expect("fresh handle in its own pool");
        program.strings=pool.into_vec();
        // Place an invalid decoy at the old worker index. The symbolic
        // reference must still bind to worker after the vector is reordered.
        let mut decoy=program.funcs[worker].clone();decoy.name="decoy".into();
        decoy.body=vec![SirStmt::Return(Some(SirExpr::Int(1)))];
        let last=program.funcs.len();program.funcs.push(decoy);program.funcs.swap(worker,last);
        let main=program.funcs.iter_mut().find(|f|f.name=="main").unwrap();
        let slot=main.locals.iter().position(|l|l.name=="base").unwrap();
        let status_slot=main.locals.iter().position(|l|l.name=="status").unwrap();
        main.body.pop();
        let ptr=||SirExpr::Var(slot);
        let status=||SirExpr::Var(status_slot);
        let status_slice=||call(StdFn::FatPtrMake,vec![status(),SirExpr::Int(1)]);
        let run=|n|call(StdFn::ScopedRun {worker:symbol},vec![ptr(),SirExpr::Int(n)]);
        let checks_offset=main.body.len();
        main.body.extend([
            SirStmt::Assign {slot,val:call(StdFn::ScopedWordCreate,vec![SirExpr::Int(0),status_slice()])},
            check(call(StdFn::SchedLoad,vec![status()]),0),
            // Evaluate a structured call under an already-pushed expression
            // operand, exercising the dynamic stack alignment and restore.
            check(SirExpr::Binary {op:BinOp::Add,lhs:Box::new(SirExpr::Int(7)),rhs:Box::new(run(0)),
                lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()},7),
            check(run(65),-22),
            check(run(4),0),
            check(call(StdFn::ScopedWordLoad,vec![ptr()]),15),
            SirStmt::Assign {slot,val:call(StdFn::ScopedWordDrop,vec![ptr(),status_slice()])},
            check(ptr(),0),check(call(StdFn::SchedLoad,vec![status()]),0),
            SirStmt::Return(Some(SirExpr::Int(0))),
        ]);
        assert_eq!(crate::sir_verify::verify_program(&program).unwrap_err().code,"E0901");
        assert_eq!(CodegenX86_64::emit_binary(&program,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
        for diagnostic in [false,true] {
            let (mut cg,entry,_)=CodegenX86_64::compile_code_with_mode(&program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),diagnostic);
            let layout=compute_elf_layout(cg.code.len());cg.apply_relocs_elf(&layout);
            let binary=emit_elf64(&cg.code,entry,&cg.rodata,BSS_TOTAL_SIZE);
            let path=std::env::temp_dir().join(format!("golda-scope-run-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            replace_executable(&path,&binary);
            let mut child=spawn_fixture(&path);let start=Instant::now();
            let status=loop {
                if let Some(status)=child.try_wait().unwrap(){break status;}
                if start.elapsed()>Duration::from_secs(10){let _=child.kill();let _=child.wait();let _=std::fs::remove_file(&path);panic!("structured run ABI fixture timed out");}
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(status.code(),Some(0),"structured run ABI fixture: diagnostic={diagnostic}");
            let fault=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_scope_codegen_join_fault.py")).arg(&path).output().unwrap();
            assert!(fault.status.success(),"structured join fault fixture: {}",String::from_utf8_lossy(&fault.stderr));
            // Compile an equivalent failure-expecting fixture: all prior
            // children must be joined, no callback may run, and the owner
            // can be dropped after the partial start returns EAGAIN.
            let mut partial=program.clone();
            let parent=partial.funcs.iter_mut().find(|f|f.name=="main").unwrap();
            parent.body[checks_offset+4]=check(run(4),-11);
            parent.body[checks_offset+5]=check(call(StdFn::ScopedWordLoad,vec![ptr()]),0);
            let (mut cg,entry,_)=CodegenX86_64::compile_code_with_mode(&partial,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),diagnostic);
            let layout=compute_elf_layout(cg.code.len());cg.apply_relocs_elf(&layout);
            replace_executable(&path,&emit_elf64(&cg.code,entry,&cg.rodata,BSS_TOTAL_SIZE));
            for index in 0..4 {
                let fault=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_scope_codegen_join_fault.py"))
                    .arg(&path).arg("start").arg(index.to_string()).output().unwrap();
                assert!(fault.status.success(),"structured start fault {index}: {}",String::from_utf8_lossy(&fault.stderr));
                if index>0 {
                    let fault=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_scope_codegen_join_fault.py"))
                        .arg(&path).arg("double").arg(index.to_string()).output().unwrap();
                    assert!(fault.status.success(),"structured double fault {index}: {}",String::from_utf8_lossy(&fault.stderr));
                }
            }
            // Exercise the complete private form through actual x86 codegen.
            // No owner or output address occurs in the SIR caller.
            let execute=|initial,count|call(StdFn::ScopedExecute {worker:symbol},vec![SirExpr::Int(initial),SirExpr::Int(count)]);
            let mut complete=program.clone();
            complete.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![
                check(SirExpr::Binary {op:BinOp::Add,lhs:Box::new(SirExpr::Int(7)),rhs:Box::new(execute(0,0)),
                    lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()},7),
                check(execute(0xffff_ffff,0),0xffff_ffff),
                check(execute(0x1_0000_0000,0),-22),check(execute(0,65),-22),
                check(execute(0,4),15),SirStmt::Return(Some(SirExpr::Int(0))),
            ];
            assert_eq!(crate::sir_verify::verify_program(&complete).unwrap_err().code,"E0901");
            assert_eq!(CodegenX86_64::emit_binary(&complete,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
            let (mut cg,entry,_)=CodegenX86_64::compile_code_with_mode(&complete,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),diagnostic);
            let layout=compute_elf_layout(cg.code.len());cg.apply_relocs_elf(&layout);
            replace_executable(&path,&emit_elf64(&cg.code,entry,&cg.rodata,BSS_TOTAL_SIZE));
            let mut child=spawn_fixture(&path);let start=Instant::now();
            let status=loop {
                if let Some(status)=child.try_wait().unwrap(){break status;}
                if start.elapsed()>Duration::from_secs(10){let _=child.kill();let _=child.wait();let _=std::fs::remove_file(&path);panic!("complete scope ABI fixture timed out");}
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(status.code(),Some(0),"complete scope ABI fixture: diagnostic={diagnostic}");
            // Verify the value/error ABI, exact join fail-stop and unmap
            // fail-stop in the generated binary, not only in helper tests.
            for (mode,index,expected) in [("map",None,-12),("start",Some(0),-11),("start",Some(1),-11),
                ("start",Some(2),-11),("start",Some(3),-11),("join",None,15),
                ("double",Some(1),-11),("double",Some(2),-11),("double",Some(3),-11),("unmap",None,15)] {
                let parent=complete.funcs.iter_mut().find(|f|f.name=="main").unwrap();
                parent.body=vec![check(execute(0,4),expected),SirStmt::Return(Some(SirExpr::Int(0)))];
                let (mut cg,entry,_)=CodegenX86_64::compile_code_with_mode(&complete,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),diagnostic);
                let layout=compute_elf_layout(cg.code.len());cg.apply_relocs_elf(&layout);
                replace_executable(&path,&emit_elf64(&cg.code,entry,&cg.rodata,BSS_TOTAL_SIZE));
                let mut cmd=Command::new("python3");
                cmd.arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_scope_codegen_join_fault.py"))
                    .arg(&path).arg(mode);
                if let Some(index)=index {cmd.arg(index.to_string());}
                let fault=cmd.output().unwrap();
                assert!(fault.status.success(),"complete scope {mode} {index:?}: {}",String::from_utf8_lossy(&fault.stderr));
            }
            let _=std::fs::remove_file(path);
        }
    }
    #[test]
    fn internal_word_calls_marshal_and_execute_but_public_emission_rejects_forgery() {
        let src="fn main()->int { let base=std.sched.mmap(4096); let status=std.sched.mmap(4096); return std.sched.load(base) + std.sched.load(status) }";
        let mut program=crate::compile_to_sir_with_tier(src,OptTier::O0).unwrap();
        let main=program.funcs.iter_mut().find(|f|f.name=="main").unwrap();
        let slot=main.locals.iter().position(|l|l.name=="base").unwrap();
        let status_slot=main.locals.iter().position(|l|l.name=="status").unwrap();
        assert!(matches!(main.body.last(),Some(SirStmt::Return(_))));
        main.body.pop();
        let ptr=||SirExpr::Var(slot);
        let status=||SirExpr::Var(status_slot);
        let status_slice=||call(StdFn::FatPtrMake,vec![status(),SirExpr::Int(1)]);
        main.body.extend([
            check(call(StdFn::ScopedWordStore,vec![ptr(),SirExpr::Int(123)]),0),
            check(call(StdFn::ScopedWordLoad,vec![ptr()]),123),
            check(call(StdFn::ScopedWordCas,vec![ptr(),SirExpr::Int(123),SirExpr::Int(456)]),123),
            check(call(StdFn::ScopedWordLoad,vec![ptr()]),456),
            check(call(StdFn::ScopedWordWait,vec![ptr(),SirExpr::Int(7)]),-11),
            check(call(StdFn::ScopedWordWake,vec![ptr(),SirExpr::Int(0)]),0),
            check(call(StdFn::ScopedWordStore,vec![ptr(),SirExpr::Int(0xffff_ffff)]),0),
            check(call(StdFn::ScopedWordCas,vec![ptr(),SirExpr::Int(0xffff_ffff),SirExpr::Int(0xfedc_ba98)]),0xffff_ffff),
            check(call(StdFn::ScopedWordLoad,vec![ptr()]),0xfedc_ba98),
            SirStmt::Assign {slot,val:call(StdFn::ScopedWordCreate,vec![SirExpr::Int(0x8765_4321),status_slice()])},
            check(call(StdFn::SchedLoad,vec![status()]),0),
            check(call(StdFn::ScopedWordLoad,vec![ptr()]),0x8765_4321),
            SirStmt::Assign {slot,val:call(StdFn::ScopedWordDrop,vec![ptr(),status_slice()])},
            check(ptr(),0),
            check(call(StdFn::SchedLoad,vec![status()]),0),
            SirStmt::Return(Some(SirExpr::Int(0))),
        ]);
        assert_eq!(crate::sir_verify::verify_program(&program).unwrap_err().code,"E0901");
        assert_eq!(CodegenX86_64::emit_binary(&program,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
        for diagnostic in [false,true] {
            let (mut cg,entry,_)=CodegenX86_64::compile_code_with_mode(&program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),diagnostic);
            let layout=compute_elf_layout(cg.code.len());cg.apply_relocs_elf(&layout);
            let binary=emit_elf64(&cg.code,entry,&cg.rodata,BSS_TOTAL_SIZE);
            let path=std::env::temp_dir().join(format!("golda-scope-abi-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            replace_executable(&path,&binary);
            let mut child=spawn_fixture(&path);let start=Instant::now();
            let status=loop {
                if let Some(status)=child.try_wait().unwrap(){break status;}
                if start.elapsed()>Duration::from_secs(10){let _=child.kill();let _=child.wait();let _=std::fs::remove_file(&path);panic!("scoped word ABI fixture timed out");}
                std::thread::sleep(Duration::from_millis(5));
            };
            let _=std::fs::remove_file(path);
            assert_eq!(status.code(),Some(0),"internal scoped word marshalling failed: diagnostic={diagnostic}");
        }
    }
}
