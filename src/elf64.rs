/// Direct in-memory Linux x86_64 ELF64 executable builder.
/// Zero external `as` or `ld` subprocesses — emits a complete W^X hardened standalone ELF64 binary in microseconds!

pub struct ElfLayout {
    pub text_vaddr: u64,
    pub rodata_vaddr: u64,
    pub bss_vaddr: u64,
}

#[inline]
const fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

pub fn compute_elf_layout(code_len: usize) -> ElfLayout {
    // ELF64 Header (64 bytes) + 2 Program Headers (2 * 56 = 112 bytes) = 176 (0xB0) bytes, pad to 0x100
    let text_file_off = 0x100usize;
    let text_vaddr = 0x400000u64 + text_file_off as u64;
    let rodata_file_off = align_up(text_file_off + code_len, 16);
    let rodata_vaddr = 0x400000u64 + rodata_file_off as u64;
    let bss_vaddr = 0x800000u64; // Distinct 2MB-aligned R|W segment (strict W^X!)
    ElfLayout {
        text_vaddr,
        rodata_vaddr,
        bss_vaddr,
    }
}

pub fn emit_elf64(code: &[u8], entry_offset_in_code: usize, rodata: &[u8], bss_size: usize) -> Vec<u8> {
    let layout = compute_elf_layout(code.len());
    let text_file_off = 0x100usize;
    let rodata_file_off = align_up(text_file_off + code.len(), 16);
    let total_file_size = rodata_file_off + rodata.len();
    let entry_vaddr = layout.text_vaddr + entry_offset_in_code as u64;

    let mut out = vec![0u8; total_file_size];

    // ==================== ELF64 HEADER (64 bytes) ====================
    out[0..4].copy_from_slice(b"\x7FELF");
    out[4] = 2; // EI_CLASS = ELFCLASS64
    out[5] = 1; // EI_DATA = ELFDATA2LSB (little-endian)
    out[6] = 1; // EI_VERSION = EV_CURRENT
    out[7] = 0; // EI_OSABI = System V

    out[16..18].copy_from_slice(&2u16.to_le_bytes()); // e_type = ET_EXEC
    out[18..20].copy_from_slice(&62u16.to_le_bytes()); // e_machine = EM_X86_64
    out[20..24].copy_from_slice(&1u32.to_le_bytes()); // e_version = 1
    out[24..32].copy_from_slice(&entry_vaddr.to_le_bytes()); // e_entry
    out[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff = 64
    out[40..48].copy_from_slice(&0u64.to_le_bytes()); // e_shoff = 0 (minimal fast executable)
    out[48..52].copy_from_slice(&0u32.to_le_bytes()); // e_flags
    out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
    out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum = 2 (RX + RW)
    out[58..60].copy_from_slice(&0u16.to_le_bytes()); // e_shentsize
    out[60..62].copy_from_slice(&0u16.to_le_bytes()); // e_shnum
    out[62..64].copy_from_slice(&0u16.to_le_bytes()); // e_shstrndx

    // ==================== PROGRAM HEADER 0: PT_LOAD (R | X) ====================
    let ph0 = 64usize;
    out[ph0..ph0 + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    out[ph0 + 4..ph0 + 8].copy_from_slice(&5u32.to_le_bytes()); // PF_R (4) | PF_X (1) — W^X compliant!
    out[ph0 + 8..ph0 + 16].copy_from_slice(&0u64.to_le_bytes()); // p_offset = 0
    out[ph0 + 16..ph0 + 24].copy_from_slice(&0x400000u64.to_le_bytes()); // p_vaddr
    out[ph0 + 24..ph0 + 32].copy_from_slice(&0x400000u64.to_le_bytes()); // p_paddr
    out[ph0 + 32..ph0 + 40].copy_from_slice(&(total_file_size as u64).to_le_bytes()); // p_filesz
    out[ph0 + 40..ph0 + 48].copy_from_slice(&(total_file_size as u64).to_le_bytes()); // p_memsz
    out[ph0 + 48..ph0 + 56].copy_from_slice(&0x1000u64.to_le_bytes()); // p_align

    // ==================== PROGRAM HEADER 1: PT_LOAD (R | W, BSS) ====================
    let ph1 = 64 + 56;
    out[ph1..ph1 + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    out[ph1 + 4..ph1 + 8].copy_from_slice(&6u32.to_le_bytes()); // PF_R (4) | PF_W (2) — non-executable!
    out[ph1 + 8..ph1 + 16].copy_from_slice(&(total_file_size as u64).to_le_bytes()); // p_offset
    out[ph1 + 16..ph1 + 24].copy_from_slice(&layout.bss_vaddr.to_le_bytes()); // p_vaddr
    out[ph1 + 24..ph1 + 32].copy_from_slice(&layout.bss_vaddr.to_le_bytes()); // p_paddr
    out[ph1 + 32..ph1 + 40].copy_from_slice(&0u64.to_le_bytes()); // p_filesz = 0 (zero-initialized by kernel!)
    out[ph1 + 40..ph1 + 48].copy_from_slice(&(bss_size as u64).to_le_bytes()); // p_memsz
    out[ph1 + 48..ph1 + 56].copy_from_slice(&0x1000u64.to_le_bytes()); // p_align

    // Copy `.text` and `.rodata`
    out[text_file_off..text_file_off + code.len()].copy_from_slice(code);
    out[rodata_file_off..rodata_file_off + rodata.len()].copy_from_slice(rodata);

    out
}

/// Compact Zero-Relocation Single-`PT_LOAD` Multi-Architecture ELF64 Builder (Items #24 & #27):
/// Emits standalone Linux ELF64 binaries for `EM_AARCH64` (`183`), `EM_RISCV` (`243`), or
/// BSS-free ultra-compact `EM_X86_64` (`62`) with zero dynamic relocations and instant `execve` startup!
pub fn build_elf64_for_machine(
    code: &[u8],
    rodata: &[u8],
    base_vaddr: u64,
    e_machine: u16,
    e_flags: u32,
) -> Vec<u8> {
    // 64B ELF header + 1 * 56B Program Header = 120B, aligned to 128B (`0x80`)
    let text_file_off = 0x80usize;
    let rodata_file_off = align_up(text_file_off + code.len(), 16);
    let total_file_size = rodata_file_off + rodata.len();
    let entry_vaddr = base_vaddr + text_file_off as u64;

    let mut out = vec![0u8; total_file_size];
    out[0..4].copy_from_slice(b"\x7FELF");
    out[4] = 2; // ELFCLASS64
    out[5] = 1; // ELFDATA2LSB
    out[6] = 1; // EV_CURRENT
    out[7] = 0; // ELFOSABI_SYSV

    out[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    out[18..20].copy_from_slice(&e_machine.to_le_bytes());
    out[20..24].copy_from_slice(&1u32.to_le_bytes());
    out[24..32].copy_from_slice(&entry_vaddr.to_le_bytes());
    out[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    out[48..52].copy_from_slice(&e_flags.to_le_bytes());
    out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
    out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    out[56..58].copy_from_slice(&1u16.to_le_bytes()); // Single PT_LOAD!

    let ph0 = 64usize;
    out[ph0..ph0 + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    out[ph0 + 4..ph0 + 8].copy_from_slice(&5u32.to_le_bytes()); // PF_R | PF_X
    out[ph0 + 8..ph0 + 16].copy_from_slice(&0u64.to_le_bytes());
    out[ph0 + 16..ph0 + 24].copy_from_slice(&base_vaddr.to_le_bytes());
    out[ph0 + 24..ph0 + 32].copy_from_slice(&base_vaddr.to_le_bytes());
    out[ph0 + 32..ph0 + 40].copy_from_slice(&(total_file_size as u64).to_le_bytes());
    out[ph0 + 40..ph0 + 48].copy_from_slice(&(total_file_size as u64).to_le_bytes());
    out[ph0 + 48..ph0 + 56].copy_from_slice(&0x1000u64.to_le_bytes());

    out[text_file_off..text_file_off + code.len()].copy_from_slice(code);
    out[rodata_file_off..rodata_file_off + rodata.len()].copy_from_slice(rodata);
    out
}
