/// Direct in-memory Windows x86_64 PE32+ (`.exe`) executable emitter.
/// Zero external `link.exe` or `mingw-w64` required — builds DOS + COFF + Optional Header PE32+
/// + `KERNEL32.dll` Import Table & IAT directly in microseconds!

#[derive(Debug, Clone, Copy)]
pub enum WinImport {
    GetStdHandle = 0,
    WriteFile = 1,
    ReadFile = 2,
    ExitProcess = 3,
    QueryPerformanceCounter = 4,
    CreateFileA = 5,
    CloseHandle = 6,
    VirtualAlloc = 7,
    VirtualFree = 8,
    GetLastError = 9,
    MultiByteToWideChar = 10,
    CreateFileW = 11,
    GetCommandLineW = 12,
    GetEnvironmentStringsW = 13,
    FreeEnvironmentStringsW = 14,
    WideCharToMultiByte = 15,
    GetFileType = 16,
    GetFileInformationByHandle = 17,
    SetFilePointerEx = 18,
    SetFileInformationByHandle = 19,
    CreateDirectoryW = 20,
    DeleteFileW = 21,
    RemoveDirectoryW = 22,
    MoveFileExW = 23,
    GetFileInformationByHandleEx = 24,
    WaitForSingleObject = 25,
    GetExitCodeProcess = 26,
    CreateProcessW = 27,
    WaitForMultipleObjects = 28,
    FindFirstFileW = 29,
    FindNextFileW = 30,
    FindClose = 31,
    DuplicateHandle = 32,
    lstrcmpiW = 33,
}

pub struct PeLayout {
    pub image_base: u64,
    pub text_rva: u32,
    pub rdata_rva: u32,
    pub rodata_payload_rva: u32,
    pub data_rva: u32,
}

#[inline]
const fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

const IMPORT_COUNT: usize = 34;
const IAT_SIZE: usize = (IMPORT_COUNT + 1) * 8;
const IDT_OFFSET: usize = IAT_SIZE;
const ILT_OFFSET: usize = align_up(IDT_OFFSET + 40, 8);
const DLL_OFFSET: usize = ILT_OFFSET + IAT_SIZE;
const HINT_OFFSET: usize = align_up(DLL_OFFSET + b"KERNEL32.dll\0".len(), 2);
const IMPORT_BLOCK_SIZE: usize = 0x800; // Import tables and names, disjoint from payload.

impl PeLayout {
    pub fn iat_entry_rva(&self, imp: WinImport) -> u32 {
        self.rdata_rva + (imp as u32) * 8
    }
}

pub fn compute_pe_layout(code_len: usize, rodata_len: usize) -> PeLayout {
    let image_base = 0x0000_0001_4000_0000u64;
    let text_rva = 0x1000u32;
    let text_vsize = align_up(code_len.max(1), 0x1000) as u32;
    let rdata_rva = text_rva + text_vsize;
    let rodata_payload_rva = rdata_rva + IMPORT_BLOCK_SIZE as u32;
    let rdata_vsize = align_up(IMPORT_BLOCK_SIZE + rodata_len, 0x1000) as u32;
    let data_rva = rdata_rva + rdata_vsize;
    PeLayout {
        image_base,
        text_rva,
        rdata_rva,
        rodata_payload_rva,
        data_rva,
    }
}

fn build_import_block(rdata_rva: u32) -> [u8; IMPORT_BLOCK_SIZE] {
    let mut buf = [0u8; IMPORT_BLOCK_SIZE];
    let names: [&[u8]; IMPORT_COUNT] = [
        b"GetStdHandle\0",
        b"WriteFile\0",
        b"ReadFile\0",
        b"ExitProcess\0",
        b"QueryPerformanceCounter\0",
        b"CreateFileA\0",
        b"CloseHandle\0",
        b"VirtualAlloc\0",
        b"VirtualFree\0",
        b"GetLastError\0",
        b"MultiByteToWideChar\0",
        b"CreateFileW\0",
        b"GetCommandLineW\0",
        b"GetEnvironmentStringsW\0",
        b"FreeEnvironmentStringsW\0",
        b"WideCharToMultiByte\0",
        b"GetFileType\0",
        b"GetFileInformationByHandle\0",
        b"SetFilePointerEx\0",
        b"SetFileInformationByHandle\0",
        b"CreateDirectoryW\0",
        b"DeleteFileW\0",
        b"RemoveDirectoryW\0",
        b"MoveFileExW\0",
        b"GetFileInformationByHandleEx\0",
        b"WaitForSingleObject\0",
        b"GetExitCodeProcess\0",
        b"CreateProcessW\0",
        b"WaitForMultipleObjects\0",
        b"FindFirstFileW\0",
        b"FindNextFileW\0",
        b"FindClose\0",
        b"DuplicateHandle\0",
        b"lstrcmpiW\0",
    ];

    // IAT/IDT/ILT/name positions derive from the import count. Appending an
    // import cannot silently overlap the descriptor or string payload.
    let dll_name_off = DLL_OFFSET;
    let dll_bytes = b"KERNEL32.dll\0";
    buf[dll_name_off..dll_name_off + dll_bytes.len()].copy_from_slice(dll_bytes);

    let mut hn_off = HINT_OFFSET;
    let mut hn_rvas = [0u64; IMPORT_COUNT];
    for (i, name) in names.iter().enumerate() {
        if hn_off & 1 == 1 {
            hn_off += 1;
        }
        assert!(hn_off + 2 + name.len() <= IMPORT_BLOCK_SIZE, "PE import name extent");
        hn_rvas[i] = (rdata_rva + hn_off as u32) as u64;
        buf[hn_off..hn_off + 2].copy_from_slice(&0u16.to_le_bytes()); // Hint = 0
        hn_off += 2;
        buf[hn_off..hn_off + name.len()].copy_from_slice(name);
        hn_off += name.len();
    }

    // Populate IAT and ILT; trailing null entries stay zero.
    for (i, &rva) in hn_rvas.iter().enumerate() {
        let iat_pos = i * 8;
        let ilt_pos = ILT_OFFSET + i * 8;
        buf[iat_pos..iat_pos + 8].copy_from_slice(&rva.to_le_bytes());
        buf[ilt_pos..ilt_pos + 8].copy_from_slice(&rva.to_le_bytes());
    }

    // Populate Import Descriptor 0 (20 bytes), followed by a zero descriptor.
    let idt = IDT_OFFSET;
    let ilt_rva = rdata_rva + ILT_OFFSET as u32;
    let dll_rva = rdata_rva + dll_name_off as u32;
    let iat_rva = rdata_rva;
    buf[idt..idt + 4].copy_from_slice(&ilt_rva.to_le_bytes()); // OriginalFirstThunk
    buf[idt + 4..idt + 8].copy_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf[idt + 8..idt + 12].copy_from_slice(&0u32.to_le_bytes()); // ForwarderChain
    buf[idt + 12..idt + 16].copy_from_slice(&dll_rva.to_le_bytes()); // Name RVA
    buf[idt + 16..idt + 20].copy_from_slice(&iat_rva.to_le_bytes()); // FirstThunk (IAT RVA)

    buf
}

pub fn emit_pe64(
    code: &[u8],
    entry_offset_in_code: usize,
    rodata: &[u8],
    data_size: usize,
) -> Vec<u8> {
    let layout = compute_pe_layout(code.len(), rodata.len());
    let headers_size = 0x400usize; // 1024 bytes, multiple of FileAlignment (0x200)

    let text_raw_size = align_up(code.len().max(1), 0x200);
    let rdata_unaligned = IMPORT_BLOCK_SIZE + rodata.len();
    let rdata_raw_size = align_up(rdata_unaligned, 0x200);
    let data_raw_size = 0x200usize; // Minimal file slice; virtual size holds full `data_size`!
    let data_vsize = data_size.max(0x1000);

    let text_file_ptr = headers_size;
    let rdata_file_ptr = text_file_ptr + text_raw_size;
    let data_file_ptr = rdata_file_ptr + rdata_raw_size;
    let total_file_size = data_file_ptr + data_raw_size;

    let size_of_image = layout.data_rva + align_up(data_vsize, 0x1000) as u32;
    let entry_rva = layout.text_rva + entry_offset_in_code as u32;

    let mut out = vec![0u8; total_file_size];

    // ==================== 1. DOS HEADER (0x00..0x80) ====================
    out[0..2].copy_from_slice(b"MZ");
    out[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes()); // e_lfanew = 0x80

    // ==================== 2. PE SIGNATURE + COFF HEADER (0x80..0x98) ====================
    out[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84usize;
    out[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
    out[coff + 2..coff + 4].copy_from_slice(&3u16.to_le_bytes()); // NumberOfSections = 3
    out[coff + 4..coff + 8].copy_from_slice(&0u32.to_le_bytes()); // Deterministic TimeDateStamp = 0
    out[coff + 8..coff + 12].copy_from_slice(&0u32.to_le_bytes()); // PointerToSymbolTable
    out[coff + 12..coff + 16].copy_from_slice(&0u32.to_le_bytes()); // NumberOfSymbols
    out[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes()); // SizeOfOptionalHeader = 240
    out[coff + 18..coff + 20].copy_from_slice(&0x0022u16.to_le_bytes()); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE

    // ==================== 3. OPTIONAL HEADER PE32+ (0x98..0x188) ====================
    let opt = 0x98usize;
    out[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+ Magic
    out[opt + 2] = 1; // MajorLinkerVersion
    out[opt + 3] = 0; // MinorLinkerVersion
    out[opt + 4..opt + 8].copy_from_slice(&(text_raw_size as u32).to_le_bytes()); // SizeOfCode
    out[opt + 8..opt + 12]
        .copy_from_slice(&((rdata_raw_size + data_raw_size) as u32).to_le_bytes()); // SizeOfInitializedData
    out[opt + 12..opt + 16].copy_from_slice(&0u32.to_le_bytes()); // SizeOfUninitializedData
    out[opt + 16..opt + 20].copy_from_slice(&entry_rva.to_le_bytes()); // AddressOfEntryPoint
    out[opt + 20..opt + 24].copy_from_slice(&layout.text_rva.to_le_bytes()); // BaseOfCode
    out[opt + 24..opt + 32].copy_from_slice(&layout.image_base.to_le_bytes()); // ImageBase
    out[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // SectionAlignment
    out[opt + 36..opt + 40].copy_from_slice(&0x0200u32.to_le_bytes()); // FileAlignment
    out[opt + 40..opt + 42].copy_from_slice(&6u16.to_le_bytes()); // MajorOSVersion
    out[opt + 42..opt + 44].copy_from_slice(&0u16.to_le_bytes()); // MinorOSVersion
    out[opt + 48..opt + 50].copy_from_slice(&6u16.to_le_bytes()); // MajorSubsystemVersion
    out[opt + 50..opt + 52].copy_from_slice(&0u16.to_le_bytes()); // MinorSubsystemVersion
    out[opt + 56..opt + 60].copy_from_slice(&size_of_image.to_le_bytes()); // SizeOfImage
    out[opt + 60..opt + 64].copy_from_slice(&(headers_size as u32).to_le_bytes()); // SizeOfHeaders
    out[opt + 64..opt + 68].copy_from_slice(&0u32.to_le_bytes()); // CheckSum
    out[opt + 68..opt + 70].copy_from_slice(&3u16.to_le_bytes()); // Subsystem = WINDOWS_CUI
    out[opt + 70..opt + 72].copy_from_slice(&0x8100u16.to_le_bytes()); // NX_COMPAT | TERMINAL_SERVER_AWARE
    // Golda enters a frame with a single `sub rsp, imm` and emits no stack probe /
    // __chkstk sequence, so a function may only touch pages the loader has already
    // committed. Striding more than one guard page below the commit limit is
    // STATUS_ACCESS_VIOLATION, not a recoverable overflow, and the faulting program
    // loses its buffered stdout with it. The committed half therefore equals the
    // reserved half: 2 MiB of real stack, no growth needed. Large locals (the R1
    // parity corpus keeps 70000-byte buffers in one frame) stay inside it.
    out[opt + 72..opt + 80].copy_from_slice(&0x0020_0000u64.to_le_bytes()); // SizeOfStackReserve
    out[opt + 80..opt + 88].copy_from_slice(&0x0020_0000u64.to_le_bytes()); // SizeOfStackCommit
    out[opt + 88..opt + 96].copy_from_slice(&0x0010_0000u64.to_le_bytes()); // SizeOfHeapReserve
    out[opt + 96..opt + 104].copy_from_slice(&0x0001_0000u64.to_le_bytes()); // SizeOfHeapCommit
    out[opt + 104..opt + 108].copy_from_slice(&0u32.to_le_bytes()); // LoaderFlags
    out[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes = 16

    let dd = opt + 112;
    // Data Directory [1]: Import Table (offset +8)
    let idt_rva = layout.rdata_rva + IDT_OFFSET as u32;
    out[dd + 8..dd + 12].copy_from_slice(&idt_rva.to_le_bytes());
    out[dd + 12..dd + 16].copy_from_slice(&40u32.to_le_bytes());
    // Data Directory [12]: IAT (offset +96)
    out[dd + 96..dd + 100].copy_from_slice(&layout.rdata_rva.to_le_bytes());
    out[dd + 100..dd + 104].copy_from_slice(&(IAT_SIZE as u32).to_le_bytes());

    // ==================== 4. SECTION HEADERS (0x188..0x200) ====================
    let sh0 = 0x188usize;
    write_section_header(
        &mut out[sh0..sh0 + 40],
        b".text\0\0\0",
        code.len().max(1) as u32,
        layout.text_rva,
        text_raw_size as u32,
        text_file_ptr as u32,
        0x6000_0020, // CODE | EXECUTE | READ
    );
    let sh1 = sh0 + 40;
    write_section_header(
        &mut out[sh1..sh1 + 40],
        b".rdata\0\0",
        rdata_unaligned as u32,
        layout.rdata_rva,
        rdata_raw_size as u32,
        rdata_file_ptr as u32,
        0x4000_0040, // INITIALIZED_DATA | READ
    );
    let sh2 = sh1 + 40;
    write_section_header(
        &mut out[sh2..sh2 + 40],
        b".data\0\0\0",
        data_vsize as u32,
        layout.data_rva,
        data_raw_size as u32,
        data_file_ptr as u32,
        0xC000_0040, // INITIALIZED_DATA | READ | WRITE
    );

    // ==================== 5. SECTION PAYLOADS ====================
    out[text_file_ptr..text_file_ptr + code.len()].copy_from_slice(code);

    let imp_block = build_import_block(layout.rdata_rva);
    out[rdata_file_ptr..rdata_file_ptr + IMPORT_BLOCK_SIZE].copy_from_slice(&imp_block);
    out[rdata_file_ptr + IMPORT_BLOCK_SIZE..rdata_file_ptr + IMPORT_BLOCK_SIZE + rodata.len()]
        .copy_from_slice(rodata);

    out
}

fn write_section_header(
    dst: &mut [u8],
    name: &[u8; 8],
    vsize: u32,
    rva: u32,
    raw_size: u32,
    raw_ptr: u32,
    chars: u32,
) {
    dst[0..8].copy_from_slice(name);
    dst[8..12].copy_from_slice(&vsize.to_le_bytes());
    dst[12..16].copy_from_slice(&rva.to_le_bytes());
    dst[16..20].copy_from_slice(&raw_size.to_le_bytes());
    dst[20..24].copy_from_slice(&raw_ptr.to_le_bytes());
    dst[36..40].copy_from_slice(&chars.to_le_bytes());
}
