#![allow(dead_code)]
//! Temporary independent PE parser / instruction-level fault instrumentation.
// The fixed KERNEL32 table includes WaitForMultipleObjects, the three Find* APIs and
// lstrcmpiW (used by __rt_host_rename_new to refuse a self-rename before mutating).
pub const KERNEL32_IMPORT_COUNT: usize = 34;

pub fn u16_at(b: &[u8], p: usize) -> usize { u16::from_le_bytes(b[p..p+2].try_into().unwrap()) as usize }
pub fn u32_at(b: &[u8], p: usize) -> usize { u32::from_le_bytes(b[p..p+4].try_into().unwrap()) as usize }
pub fn u64_at(b: &[u8], p: usize) -> u64 { u64::from_le_bytes(b[p..p+8].try_into().unwrap()) }
pub fn section(b: &[u8], name: &[u8]) -> (usize, usize, usize) {
    let coff = u32_at(b, 0x3c) + 4;
    let sections = coff + 20 + u16_at(b, coff + 16);
    for i in 0..u16_at(b, coff + 2) {
        let at = sections + i * 40;
        if b[at..at+8].starts_with(name) { return (u32_at(b, at+12), u32_at(b, at+20), u32_at(b, at+16)); }
    }
    panic!("missing PE section")
}
pub fn rva(b: &[u8], address: usize) -> usize {
    for name in [b".text".as_slice(), b".rdata", b".data"] {
        let (base, at, size) = section(b, name);
        if address >= base && address - base < size { return at + address - base; }
    }
    panic!("unmapped PE RVA {address:x}")
}
pub fn cstr(b: &[u8], at: usize) -> &[u8] { let n=b[at..].iter().position(|&x|x==0).unwrap(); &b[at..at+n] }
pub fn imports(b: &[u8]) -> Vec<(String, usize)> {
    let opt = u32_at(b,0x3c) + 24;
    let desc = rva(b, u32_at(b, opt+120));
    assert_eq!(u32_at(b,opt+124),40);
    assert_eq!(cstr(b,rva(b,u32_at(b,desc+12))),b"KERNEL32.dll");
    assert!(b[desc+20..desc+40].iter().all(|&x|x==0));
    let ilt = rva(b,u32_at(b,desc));
    let iat_rva = u32_at(b,desc+16);
    let iat = rva(b,iat_rva);
    assert_eq!(iat_rva,u32_at(b,opt+208));
    let terminator = KERNEL32_IMPORT_COUNT * 8;
    let table_size = terminator + 8;
    assert_eq!(u32_at(b,opt+212),table_size);
    assert!(iat+table_size<=desc && desc+40<=ilt && ilt+table_size<=rva(b,u32_at(b,desc+12)));
    let mut out = Vec::new();
    for i in 0..KERNEL32_IMPORT_COUNT {
        let name_rva=u64_at(b,ilt+i*8) as usize;
        assert_eq!(u64_at(b,iat+i*8) as usize,name_rva);
        let name=rva(b,name_rva);
        assert_eq!(u16_at(b,name),0);
        out.push((String::from_utf8(cstr(b,name+2).to_vec()).unwrap(),iat_rva+i*8));
    }
    assert_eq!(u64_at(b,ilt+terminator),0);
    assert_eq!(u64_at(b,iat+terminator),0);
    out
}
// The optional-header stack pair. Golda frames are entered without a probe sequence,
// so SizeOfStackCommit has to cover the whole reservation a deep frame can reach.
pub fn stack_sizes(b: &[u8]) -> (usize, usize) {
    let opt = u32_at(b, 0x3c) + 24;
    (u64_at(b, opt + 72) as usize, u64_at(b, opt + 80) as usize)
}
// Instrument only emitted call sites in TEST images. No DLL/production helper
// replacement: xor eax,eax+nops emulates a FALSE/NULL WinAPI return at that call.
pub fn refuse_calls(b: &mut [u8], name: &str, selected: &[usize]) {
    let slot=imports(b).into_iter().find(|(n,_)|n==name).unwrap().1;
    let (text_rva,text_at,size)=section(b,b".text");
    let mut sites=Vec::new();
    for at in text_at..text_at+size-6 {
        if b[at..at+2]==[0xff,0x15] {
            let disp=i32::from_le_bytes(b[at+2..at+6].try_into().unwrap()) as i64;
            if text_rva as i64+(at-text_at+6) as i64+disp==slot as i64 { sites.push(at); }
        }
    }
    assert!(!sites.is_empty());
    for &i in selected { let at=sites[i]; b[at..at+6].copy_from_slice(&[0x31,0xc0,0x90,0x90,0x90,0x90]); }
}

// Fault injection must target the owning-buffer helper, not the first IAT call
// in the image: unrelated Windows runtime helpers also use VirtualAlloc/Free.
// Match the complete fixed argument-setup sequence and require exactly one
// occurrence, so a codegen change fails the test instead of silently patching
// the wrong call site. These bytes are test instrumentation, not runtime code.
pub fn refuse_owned_call(b: &mut [u8], call: &str) {
    let (import, prefix): (&str, &[u8]) = match call {
        "allocate" => ("VirtualAlloc", &[0x31,0xc9,0x4a,0x8d,0x14,0xed,8,0,0,0,0x41,0xb8,0,0x30,0,0,0x41,0xb9,4,0,0,0]),
        "free" => ("VirtualFree", &[0x48,0x89,0xf9,0x31,0xd2,0x41,0xb8,0,0x80,0,0]),
        "resize_old" => ("VirtualFree", &[0x4c,0x89,0xe1,0x31,0xd2,0x41,0xb8,0,0x80,0,0]),
        "resize_rollback" => ("VirtualFree", &[0x4c,0x89,0xf9,0x31,0xd2,0x41,0xb8,0,0x80,0,0]),
        _ => panic!("unknown owned-buffer fault site"),
    };
    let slot=imports(b).into_iter().find(|(n,_)|n==import).unwrap().1;
    let (text_rva,text_at,size)=section(b,b".text");
    let mut sites=Vec::new();
    for at in text_at+prefix.len()..text_at+size-5 {
        if &b[at-prefix.len()..at]!=prefix || b[at..at+2]!=[0xff,0x15] {continue;}
        let disp=i32::from_le_bytes(b[at+2..at+6].try_into().unwrap()) as i64;
        if text_rva as i64+(at-text_at+6) as i64+disp==slot as i64 {sites.push(at);}
    }
    assert_eq!(sites.len(),1,"expected exactly one owned-buffer {call} call site, got {sites:?}");
    b[sites[0]..sites[0]+6].copy_from_slice(&[0x31,0xc0,0x90,0x90,0x90,0x90]);
}
