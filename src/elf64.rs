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

/// Emits a full ELF64 executable with standard `.text`, `.rodata`, `.bss`, `.symtab`, `.strtab`,
/// and `.shstrtab` section headers (`-g` / `--symbols`) so `objdump -d`, `nm`, `gdb`, `readelf -s`,
/// and Linux `perf` resolve every Golda function and runtime helper with zero runtime RSS overhead!
pub fn emit_elf64_with_symbols(
    code: &[u8],
    entry_offset_in_code: usize,
    rodata: &[u8],
    bss_size: usize,
    symbols: &[(String, usize, usize)], // (name, code_offset, byte_size)
) -> Vec<u8> {
    let layout = compute_elf_layout(code.len());
    let text_file_off = 0x100usize;
    let rodata_file_off = align_up(text_file_off + code.len(), 16);
    let load_end = rodata_file_off + rodata.len();

    let mut out = emit_elf64(code, entry_offset_in_code, rodata, bss_size);

    // Build `.strtab` and `Elf64_Sym` (24 bytes each; index 0 = STN_UNDEF)
    let mut strtab = vec![0u8];
    let mut symtab = vec![0u8; 24]; // Entry 0: STN_UNDEF (local)
    for (name, off, sz) in symbols {
        let name_off = strtab.len() as u32;
        strtab.extend_from_slice(name.as_bytes());
        strtab.push(0);

        let mut sym = [0u8; 24];
        sym[0..4].copy_from_slice(&name_off.to_le_bytes());
        sym[4] = (1 << 4) | 2; // STB_GLOBAL (1) | STT_FUNC (2)
        sym[5] = 0; // STV_DEFAULT
        sym[6..8].copy_from_slice(&1u16.to_le_bytes()); // st_shndx = 1 (.text)
        let vaddr = layout.text_vaddr + (*off as u64);
        sym[8..16].copy_from_slice(&vaddr.to_le_bytes());
        sym[16..24].copy_from_slice(&(*sz as u64).to_le_bytes());
        symtab.extend_from_slice(&sym);
    }

    // Build `.shstrtab`
    let shstrtab = b"\0.text\0.rodata\0.bss\0.symtab\0.strtab\0.shstrtab\0";
    // Exact offsets in shstrtab:
    // 0: ""
    // 1: ".text"
    // 7: ".rodata"
    // 15: ".bss"
    // 20: ".symtab"
    // 28: ".strtab"
    // 36: ".shstrtab"

    while out.len() & 7 != 0 {
        out.push(0);
    }
    let symtab_off = out.len();
    out.extend_from_slice(&symtab);

    let strtab_off = out.len();
    out.extend_from_slice(&strtab);

    let shstrtab_off = out.len();
    out.extend_from_slice(shstrtab);

    while out.len() & 7 != 0 {
        out.push(0);
    }
    let shoff = out.len();

    #[allow(clippy::too_many_arguments)]
    fn push_shdr(
        buf: &mut Vec<u8>,
        sh_name: u32,
        sh_type: u32,
        sh_flags: u64,
        sh_addr: u64,
        sh_offset: u64,
        sh_size: u64,
        sh_link: u32,
        sh_info: u32,
        sh_addralign: u64,
        sh_entsize: u64,
    ) {
        let mut s = [0u8; 64];
        s[0..4].copy_from_slice(&sh_name.to_le_bytes());
        s[4..8].copy_from_slice(&sh_type.to_le_bytes());
        s[8..16].copy_from_slice(&sh_flags.to_le_bytes());
        s[16..24].copy_from_slice(&sh_addr.to_le_bytes());
        s[24..32].copy_from_slice(&sh_offset.to_le_bytes());
        s[32..40].copy_from_slice(&sh_size.to_le_bytes());
        s[40..44].copy_from_slice(&sh_link.to_le_bytes());
        s[44..48].copy_from_slice(&sh_info.to_le_bytes());
        s[48..56].copy_from_slice(&sh_addralign.to_le_bytes());
        s[56..64].copy_from_slice(&sh_entsize.to_le_bytes());
        buf.extend_from_slice(&s);
    }

    // 0: SHT_NULL
    push_shdr(&mut out, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    // 1: .text (SHT_PROGBITS=1, SHF_ALLOC|SHF_EXECINSTR=6)
    push_shdr(
        &mut out,
        1,
        1,
        6,
        layout.text_vaddr,
        text_file_off as u64,
        code.len() as u64,
        0,
        0,
        16,
        0,
    );
    // 2: .rodata (SHT_PROGBITS=1, SHF_ALLOC=2)
    push_shdr(
        &mut out,
        7,
        1,
        2,
        layout.rodata_vaddr,
        rodata_file_off as u64,
        rodata.len() as u64,
        0,
        0,
        8,
        0,
    );
    // 3: .bss (SHT_NOBITS=8, SHF_ALLOC|SHF_WRITE=3)
    push_shdr(
        &mut out,
        15,
        8,
        3,
        layout.bss_vaddr,
        load_end as u64,
        bss_size as u64,
        0,
        0,
        4096,
        0,
    );
    // 4: .symtab (SHT_SYMTAB=2, sh_link=5 (.strtab), sh_info=1 (first global))
    push_shdr(
        &mut out,
        20,
        2,
        0,
        0,
        symtab_off as u64,
        symtab.len() as u64,
        5,
        1,
        8,
        24,
    );
    // 5: .strtab (SHT_STRTAB=3)
    push_shdr(
        &mut out,
        28,
        3,
        0,
        0,
        strtab_off as u64,
        strtab.len() as u64,
        0,
        0,
        1,
        0,
    );
    // 6: .shstrtab (SHT_STRTAB=3)
    push_shdr(
        &mut out,
        36,
        3,
        0,
        0,
        shstrtab_off as u64,
        shstrtab.len() as u64,
        0,
        0,
        1,
        0,
    );

    // Patch ELF64 header section-table pointers
    out[40..48].copy_from_slice(&(shoff as u64).to_le_bytes()); // e_shoff
    out[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    out[60..62].copy_from_slice(&7u16.to_le_bytes()); // e_shnum = 7
    out[62..64].copy_from_slice(&6u16.to_le_bytes()); // e_shstrndx = 6

    out
}
