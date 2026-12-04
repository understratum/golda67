//! Temporary B0 Windows x86-64 OwnedBuf lowering; no linked CRT/helper library.
//! Golda ABI at entry, Win64 shadow-space/aligned IAT calls at the OS boundary.
//! Port to runtime/host/windows_native.gld at R7; native Windows acceptance pending.
use crate::pe64::WinImport;
use std::collections::HashMap;

#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    labels: HashMap<&'static str, usize>,
    branches: Vec<(usize, &'static str)>,
    imports: Vec<(usize, WinImport)>,
}
impl Code {
    fn b(&mut self, bytes: &[u8]) { self.bytes.extend_from_slice(bytes); }
    fn label(&mut self, name: &'static str) { assert!(self.labels.insert(name, self.bytes.len()).is_none()); }
    fn branch(&mut self, op: &[u8], label: &'static str) {
        self.b(op); self.branches.push((self.bytes.len(), label)); self.b(&[0; 4]);
    }
    fn win(&mut self, import: WinImport) {
        self.b(&[0xff, 0x15]); self.imports.push((self.bytes.len(), import)); self.b(&[0; 4]);
    }
    fn frame(&mut self) {
        // Save all Win64/Golda nonvolatile GPRs used here. RDI/RSI are saved by
        // Golda call-site wrappers; API calls preserve them. Save volatile XMM0..5
        // as well: Golda scalar FP temporaries must survive the foreign call.
        self.b(&[0x55,0x48,0x89,0xe5,0x53,0x41,0x54,0x41,0x55,0x41,0x56,0x41,0x57]);
        self.b(&[0x48,0x83,0xe4,0xf0,0x48,0x81,0xec,128,0,0,0]);
        for i in 0..6 { self.b(&[0xf3,0x0f,0x7f,0x44 | (i << 3),0x24,32+i*16]); }
    }
    fn ret(&mut self) {
        for i in 0..6 { self.b(&[0xf3,0x0f,0x6f,0x44 | (i << 3),0x24,32+i*16]); }
        self.b(&[0x48,0x8d,0x65,0xd8,0x41,0x5f,0x41,0x5e,0x41,0x5d,0x41,0x5c,0x5b,0x5d,0xc3]);
    }
    fn allocate(&mut self) {
        // R13=words. VirtualAlloc(NULL, words*8+8, RESERVE|COMMIT, READWRITE).
        self.b(&[0x31,0xc9,0x4a,0x8d,0x14,0xed,8,0,0,0]);
        self.b(&[0x41,0xb8,0,0x30,0,0,0x41,0xb9,4,0,0,0]);
        self.win(WinImport::VirtualAlloc);
    }
    fn release(&mut self) {
        // RCX=base. VirtualFree(base, 0, MEM_RELEASE).
        self.b(&[0x31,0xd2,0x41,0xb8,0,0x80,0,0]); self.win(WinImport::VirtualFree);
    }
    fn bound(&mut self, invalid: &'static str, overflow: &'static str) {
        self.b(&[0x4d,0x85,0xed]); self.branch(&[0x0f,0x8e],invalid);
        self.b(&[0x48,0xb8]); self.b(&0x0fff_ffff_ffff_fffeu64.to_le_bytes());
        self.b(&[0x49,0x39,0xc5]); self.branch(&[0x0f,0x87],overflow);
    }
    fn fatal(&mut self, label: &'static str, status: u32) {
        self.label(label); self.b(&[0x48,0x83,0xe4,0xf0,0x48,0x83,0xec,32,0xb9]);
        self.b(&status.to_le_bytes()); self.win(WinImport::ExitProcess); self.b(&[0x0f,0x0b]);
    }
    fn end(mut self) -> (Vec<u8>, Vec<(usize, WinImport)>) {
        for (at, label) in self.branches {
            let displacement = i32::try_from(self.labels[label] as i64 - at as i64 - 4).expect("Windows memory branch extent");
            self.bytes[at..at+4].copy_from_slice(&displacement.to_le_bytes());
        }
        (self.bytes, self.imports)
    }
}

pub(crate) fn helper(name: &str) -> (Vec<u8>, Vec<(usize, WinImport)>) {
    let mut c = Code::default();
    match name {
        "__rt_owned_alloc" => {
            // RDI=count; validate even raw verified SIR before allocation.
            c.frame(); c.b(&[0x49,0x89,0xfd]); c.bound("fatal", "fatal");
            c.allocate(); c.b(&[0x48,0x85,0xc0]); c.branch(&[0x0f,0x84],"fatal");
            c.b(&[0x4c,0x89,0x28]); c.ret(); c.fatal("fatal",103);
        }
        "__rt_owned_free" => {
            // Zero-length static empty representation owns no OS mapping.
            c.b(&[0x48,0x83,0x3f,0,0x75,1,0xc3]); c.frame();
            c.b(&[0x48,0x89,0xf9]); c.release(); c.b(&[0x85,0xc0]);
            c.branch(&[0x0f,0x84],"fatal"); c.ret(); c.fatal("fatal",103);
        }
        "__rt_owned_try_resize" => {
            // RDI=old, RSI=words, RDX=status pointer, RCX=status length.
            c.b(&[0x48,0x83,0xf9,1]); c.branch(&[0x0f,0x82],"bad_status");
            c.frame(); c.b(&[0x49,0x89,0xfc,0x49,0x89,0xf5,0x49,0x89,0xd6]);
            c.bound("invalid","overflow"); c.allocate();
            c.b(&[0x48,0x85,0xc0]); c.branch(&[0x0f,0x84],"refused");
            c.b(&[0x49,0x89,0xc7,0x4c,0x89,0x28]); // R15=new; new header=words
            c.b(&[0x49,0x8b,0x0c,0x24,0x4c,0x39,0xe9]); // RCX=old words; cmp old,new
            c.branch(&[0x0f,0x86],"copy"); c.b(&[0x4c,0x89,0xe9]);
            c.label("copy"); c.b(&[0x49,0x8d,0x7f,8,0x49,0x8d,0x74,0x24,8,0xfc,0xf3,0x48,0xa5]);
            c.b(&[0x49,0x83,0x3c,0x24,0]); c.branch(&[0x0f,0x84],"success");
            c.b(&[0x4c,0x89,0xe1]); c.release(); c.b(&[0x85,0xc0]);
            c.branch(&[0x0f,0x85],"success");
            // Old release refused: dispose of new mapping, keep old unchanged.
            c.b(&[0x4c,0x89,0xf9]); c.release(); c.b(&[0x85,0xc0]);
            c.branch(&[0x0f,0x84],"fatal");
            c.b(&[0x48,0xc7,0xc0,0xfb,0xff,0xff,0xff]); c.branch(&[0xe9],"failure"); // -5
            c.label("success"); c.b(&[0x49,0xc7,0x06,0,0,0,0,0x4c,0x89,0xf8]); c.ret();
            c.label("invalid"); c.b(&[0x48,0xc7,0xc0,0xea,0xff,0xff,0xff]); c.branch(&[0xe9],"failure");
            c.label("overflow"); c.b(&[0x48,0xc7,0xc0,0xb5,0xff,0xff,0xff]); c.branch(&[0xe9],"failure");
            c.label("refused"); c.b(&[0x48,0xc7,0xc0,0xf4,0xff,0xff,0xff]);
            c.label("failure"); c.b(&[0x49,0x89,0x06,0x4c,0x89,0xe0]); c.ret();
            c.fatal("bad_status",102); c.fatal("fatal",103);
        }
        _ => unreachable!("Windows host helper without target support: {name}"),
    }
    c.end()
}
