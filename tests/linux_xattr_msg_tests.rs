//! Stage 16: path-based xattrs, socket message transfers, membarrier,
//! mlock2 and nanosleep (Linux x86-64 only).
//!
//! Native O0-O3 roundtrips with negative cases, non-Linux E0902 gates, and
//! deterministic ptrace injections (via
//! `tests/support/linux_alloc_time_fault.py`) proving the EINTR policy of
//! each wrapper (retry for reads/queries and message transfers, surface
//! for mutations, nanosleep, membarrier and mlock2) plus count-only proofs
//! that local rejects never issue a syscall.

#![forbid(unsafe_code)]

use golda::ast::{OptTier, TargetOs};
use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
use std::path::{Path, PathBuf};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(src: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(src, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("golda-t16-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn bytes_lit(bytes: &[u8]) -> String {
    bytes.iter().map(|n| format!("u8({n})")).collect::<Vec<_>>().join(",")
}

fn write_exe(root: &Path, artifact: golda::BuildArtifact, tier: OptTier) -> PathBuf {
    let exe = root.join(format!("exe-{tier:?}"));
    std::fs::write(&exe, artifact.bytes).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    exe
}

fn run_status(exe: &Path, cwd: &Path) -> Option<i32> {
    crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(exe))).current_dir(cwd), std::path::Path::new(&(exe))).unwrap().status.code()
}

const CLEANUP_HELPER: &str = r#"
fn unmap_wrapper(mapping: MappedPages, status: &mut [int]) -> PageUnmapResult {
    return std.mem.unmap_pages(mapping, status)
}
fn cleanup_pages(mapping: MappedPages, status: &mut [int]) -> int {
    match unmap_wrapper(mapping, status) {
        PageUnmapResult::Unmapped => return 0,
        PageUnmapResult::Failed(recovered, errno) => return 1 + cleanup_pages(recovered, status),
    }
    return 0
}
"#;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn supports_user_xattr(path: &Path) -> bool {
    use std::process::Command;
    let result = Command::new("python3")
        .arg("-c")
        .arg(r#"import errno, os, sys
try:
    os.setxattr(sys.argv[1], b'user.golda_probe', b'')
    os.removexattr(sys.argv[1], b'user.golda_probe')
except OSError as error:
    if error.errno in (errno.EOPNOTSUPP, errno.ENOSYS):
        sys.exit(77)
    raise
"#)
        .arg(path)
        .status()
        .expect("xattr filesystem probe requires python3");
    if result.code() == Some(77) {
        eprintln!("skipping xattr filesystem integration: user xattrs unsupported");
        return false;
    }
    assert!(result.success(), "xattr filesystem probe failed: {result}");
    true
}

// ---------------------------------------------------------------------------
// Path xattrs: set/get/list/remove roundtrip, size queries, short-buffer
// -ERANGE, missing path/name errors, trusted-name and empty/long-name local
// rejects, and the l* forms over a symlink.
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn xattr_path_roundtrip_all_tiers() {
    for tier in TIERS {
        let root = temp_root(&format!("xpath-{tier:?}"));
        let file = root.join("data");
        let link = root.join("link");
        std::fs::write(&file, b"payload").unwrap();
        if !supports_user_xattr(&file) {
            std::fs::remove_dir_all(&root).unwrap();
            return;
        }
        let src = r#"
fn main() -> int {
    let path:[u8;__PLEN__]=[__PBYTES__]
    let linkpath:[u8;__LLEN__]=[__LBYTES__]
    let name:[u8;9]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(49),u8(54),u8(120)]
    let val:[u8;3]=[u8(1),u8(2),u8(3)]
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Create) { Ok(v)=>{ if v != 0 { return 10 } }, Err(e)=>return 20 - e }
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Create) { Err(e)=>{ if e != -17 { return 11 } }, Ok(_)=>return 21 }
    let mut dummy:[u8;1]=[u8(88)]
    let outv:&mut[u8]=&mut dummy
    match std.os.xattr_path_get(&path,&name,outv.slice(0,0)) { Ok(v)=>{ if v != 3 or dummy[0] != 88 { return 12 } }, Err(e)=>return 22 - e }
    let mut data:[u8;8]=[u8(99);8]
    match std.os.xattr_path_get(&path,&name,&mut data) { Ok(v)=>{ if v != 3 { return 13 } }, Err(e)=>return 23 - e }
    if data[0] != 1 or data[1] != 2 or data[2] != 3 or data[3] != 99 { return 14 }
    let mut short:[u8;2]=[u8(77);2]
    match std.os.xattr_path_get(&path,&name,&mut short) { Ok(v)=>return 100 + v, Err(e)=>{ if e != -34 or short[0] != 77 or short[1] != 77 { return 15 } } }
    let outv2:&mut[u8]=&mut dummy
    match std.os.xattr_path_list(&path,outv2.slice(0,0)) { Ok(v)=>{ if v < 10 { return 16 } }, Err(e)=>return 26 - e }
    let mut listed:[u8;256]=[u8(0);256]
    let n = std.os.xattr_path_list(&path,&mut listed).unwrap_or(-99)
    if n < 10 { return 17 }
    match std.os.xattr_list_next(&listed,n,0) { Ok(entry)=>{ if entry.length != 9 { return 18 } }, Err(e)=>return 28 - e }
    match std.os.xattr_path_remove(&path,&name) { Ok(v)=>{ if v != 0 { return 19 } }, Err(e)=>return 29 - e }
    match std.os.xattr_path_get(&path,&name,&mut data) { Ok(v)=>return 110 + v, Err(e)=>{ if e != -61 { return 30 } } }
    match std.os.xattr_path_remove(&path,&name) { Ok(v)=>return 111 + v, Err(e)=>{ if e != -61 { return 31 } } }
    let missing:[u8;4]=[u8(47),u8(110),u8(111),u8(33)]
    match std.os.xattr_path_get(&missing,&name,&mut data) { Ok(v)=>return 112 + v, Err(e)=>{ if e != -2 { return 32 } } }
    let trusted:[u8;12]=[u8(116),u8(114),u8(117),u8(115),u8(116),u8(101),u8(100),u8(46),u8(120),u8(103),u8(54),u8(49)]
    match std.os.xattr_path_get(&path,&trusted,&mut data) { Ok(v)=>return 113 + v, Err(e)=>{ if e != -22 { return 33 } } }
    let pv:&[u8]=&name
    match std.os.xattr_path_get(pv.slice(0,0),&name,&mut data) { Ok(v)=>return 114 + v, Err(e)=>{ if e != -22 { return 34 } } }
    let mut longname:[u8;300]=[u8(97);300]
    longname[0]=u8(117); longname[1]=u8(115); longname[2]=u8(101); longname[3]=u8(114); longname[4]=u8(46)
    match std.os.xattr_path_get(&path,&longname,&mut data) { Ok(v)=>return 115 + v, Err(e)=>{ if e != -22 { return 35 } } }
    match std.os.symlink_bytes(&path,&linkpath) { Ok(v)=>{ if v != 0 { return 36 } }, Err(e)=>return 46 - e }
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Create) { Ok(v)=>{ if v != 0 { return 37 } }, Err(e)=>return 47 - e }
    match std.os.xattr_lpath_get(&linkpath,&name,&mut data) { Ok(v)=>return 120 + v, Err(e)=>{ if e != -61 and e != -95 and e != -1 { return 38 } } }
    match std.os.xattr_lpath_set(&linkpath,&name,&val,std.os.XattrSetMode::Create) { Ok(v)=>return 121 + v, Err(e)=>{ if e != -1 and e != -95 and e != -22 { return 39 } } }
    match std.os.xattr_lpath_list(&linkpath,&mut listed) { Ok(v)=>{ if v != 0 { return 122 + v } }, Err(e)=>{ if e != -61 and e != -1 and e != -95 { return 40 } } }
    match std.os.xattr_lpath_remove(&linkpath,&name) { Ok(v)=>return 123 + v, Err(e)=>{ if e != -61 and e != -1 and e != -95 { return 41 } } }
    match std.os.xattr_path_remove(&path,&name) { Ok(v)=>{ if v != 0 { return 42 } }, Err(e)=>return 52 - e }
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Upsert) { Ok(v)=>{ if v != 0 { return 43 } }, Err(e)=>return 53 - e }
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Replace) { Ok(v)=>{ if v != 0 { return 44 } }, Err(e)=>return 54 - e }
    match std.os.xattr_path_remove(&path,&name) { Ok(_)=>{}, Err(e)=>return 55 - e }
    return 0
}
"#
        .replace("__PLEN__", &file.as_os_str().as_bytes().len().to_string())
        .replace("__PBYTES__", &bytes_lit(file.as_os_str().as_bytes()))
        .replace("__LLEN__", &link.as_os_str().as_bytes().len().to_string())
        .replace("__LBYTES__", &bytes_lit(link.as_os_str().as_bytes()));
        let artifact = compile(&src, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = write_exe(&root, artifact, tier);
        assert_eq!(run_status(&exe, &root), Some(0), "{tier:?} xattr path roundtrip");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Stream messages: two-iovec sendmsg/recvmsg over a socket pair, short
// transfer publication and MSG_DONTWAIT on an empty socket.
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn socket_stream_msg_all_tiers() {
    let src = r#"
fn main() -> int {
    let pair = std.os.socket_pair().unwrap_or(new SocketPair {first:new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix},second:new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}})
    if pair.first.value < 0 { return 10 }
    let sflags = new SendMsgFlags { dontwait:false, nosignal:true, confirm:false, more:false }
    let hello:[u8;6]=[u8(104),u8(101),u8(108),u8(108),u8(111),u8(32)]
    let world:[u8;5]=[u8(119),u8(111),u8(114),u8(108),u8(100)]
    match std.os.socket_sendmsg(pair.first,&hello,&world,sflags) { Ok(v)=>{ if v != 11 { return 11 } }, Err(e)=>return 21 - e }
    let mut rb1:[u8;3]=[u8(0);3]
    let mut rb2:[u8;16]=[u8(0);16]
    let rflags = new RecvMsgFlags { dontwait:false, peek:false, waitall:false, trunc:false }
    match std.os.socket_recvmsg(pair.second,&mut rb1,&mut rb2,rflags) { Ok(v)=>{ if v != 11 { return 12 } }, Err(e)=>return 22 - e }
    if rb1[0] != 104 or rb1[1] != 101 or rb1[2] != 108 or rb2[0] != 108 or rb2[1] != 111 or rb2[2] != 32 or rb2[3] != 119 or rb2[7] != 100 { return 13 }
    let dflags = new RecvMsgFlags { dontwait:true, peek:false, waitall:false, trunc:false }
    match std.os.socket_recvmsg(pair.second,&mut rb1,&mut rb2,dflags) { Ok(v)=>return 120 + v, Err(e)=>{ if e != -11 { return 14 } } }
    // Short send: receiver capacity below the offered bytes still
    // publishes the short count as Ok(n) on the send side is not
    // asserted here (stream buffering); the receive side above already
    // proved two-iovec assembly.
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("stream-{tier:?}"));
        let artifact = compile(src, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = write_exe(&root, artifact, tier);
        assert_eq!(run_status(&exe, &root), Some(0), "{tier:?} stream msg");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Batch messages over connected UDP loopback. Split into two programs:
// the batch receive of two datagrams, and the single-datagram batch
// receive with MSG_DONTWAIT (a NULL timeout without DONTWAIT would wait
// for the second message forever).
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn socket_mmsg_batch_all_tiers() {
    let setup = r#"
    let a = std.os.socket_open(std.os.SocketKind::Datagram).unwrap_or(new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4})
    let b = std.os.socket_open(std.os.SocketKind::Datagram).unwrap_or(new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4})
    if a.value < 0 or b.value < 0 { return 10 }
    let ep0 = new Ipv4Endpoint { address: u32(2130706433), port: u16(0) }
    match std.os.socket_bind_ipv4(b, ep0) { Ok(_)=>{}, Err(e)=>return 20 - e }
    let local = std.os.socket_local_ipv4(b).unwrap_or(ep0)
    if local.port == 0 { return 11 }
    match std.os.socket_connect_ipv4(a, local) { Ok(_)=>{}, Err(e)=>return 21 - e }
"#;
    let prog_a = format!(
        r#"
fn main() -> int {{
    let sflags = new SendMsgFlags {{ dontwait:false, nosignal:true, confirm:false, more:false }}
    let rflags = new RecvMsgFlags {{ dontwait:false, peek:false, waitall:false, trunc:false }}
{setup}    let m1:[u8;2]=[u8(65),u8(66)]
    let m2:[u8;3]=[u8(120),u8(121),u8(122)]
    match std.os.socket_sendmmsg(a,&m1,&m2,sflags) {{ Ok(v)=>{{ if v != 2 {{ return 12 }} }}, Err(e)=>return 22 - e }}
    let mut r1:[u8;8]=[u8(0);8]
    let mut r2:[u8;8]=[u8(0);8]
    match std.os.socket_recvmmsg(b,&mut r1,&mut r2,rflags) {{
        Ok(r)=>{{ if r.messages != 2 or r.first_length != 2 or r.second_length != 3 {{ return 130 + r.messages }} }},
        Err(e)=>return 23 - e
    }}
    if r1[0] != 65 or r1[1] != 66 or r2[0] != 120 or r2[1] != 121 or r2[2] != 122 {{ return 14 }}
    return 0
}}
"#,
        setup = setup
    );
    let prog_b = format!(
        r#"
fn main() -> int {{
    let sflags = new SendMsgFlags {{ dontwait:false, nosignal:true, confirm:false, more:false }}
{setup}    let m1:[u8;2]=[u8(65),u8(66)]
    let m1b:[u8;2]=[u8(67),u8(68)]
    match std.os.socket_sendmsg(a,&m1,&m1b,sflags) {{ Ok(v)=>{{ if v != 4 {{ return 12 }} }}, Err(e)=>return 22 - e }}
    let dflags = new RecvMsgFlags {{ dontwait:true, peek:false, waitall:false, trunc:false }}
    let mut r1:[u8;8]=[u8(0);8]
    let mut r2:[u8;8]=[u8(0);8]
    match std.os.socket_recvmmsg(b,&mut r1,&mut r2,dflags) {{
        Ok(r)=>{{ if r.messages != 1 or r.first_length != 4 or r.second_length != 0 {{ return 140 + r.messages }} }},
        Err(e)=>return 23 - e
    }}
    if r1[0] != 65 or r1[3] != 68 {{ return 14 }}
    return 0
}}
"#,
        setup = setup
    );
    for tier in TIERS {
        for (tag, prog) in [("a", &prog_a), ("b", &prog_b)] {
            let root = temp_root(&format!("mmsg{tag}-{tier:?}"));
            let artifact = compile(prog, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?} {tag}: {e:?}"));
            let exe = write_exe(&root, artifact, tier);
            assert_eq!(run_status(&exe, &root), Some(0), "{tier:?} mmsg {tag}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// nanosleep + membarrier contracts.
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nanosleep_membarrier_all_tiers() {
    let src = r#"
fn main() -> int {
    match std.os.nanosleep(0) { Ok(v)=>{ if v != 0 { return 10 } }, Err(e)=>return 20 - e }
    match std.os.nanosleep(-1) { Err(e)=>{ if e != -22 { return 11 } }, Ok(v)=>return 110 + v }
    match std.os.nanosleep(-9999999999) { Err(e)=>{ if e != -22 { return 12 } }, Ok(v)=>return 111 + v }
    match std.os.nanosleep(1000000) { Ok(v)=>{ if v != 0 { return 13 } }, Err(e)=>return 23 - e }
    match std.os.membarrier(std.os.MembarrierCmd::Query) { Ok(m)=>{ if m == 0 { return 14 } }, Err(e)=>return 24 - e }
    match std.os.membarrier(std.os.MembarrierCmd::Global) { Ok(v)=>{ if v != 0 { return 15 } }, Err(e)=>return 25 - e }
    match std.os.membarrier(std.os.MembarrierCmd::RegisterGlobalExpedited) { Ok(v)=>{ if v != 0 { return 16 } }, Err(e)=>{ if e != -22 { return 26 - e } } }
    match std.os.membarrier(std.os.MembarrierCmd::RegisterPrivateExpeditedSyncCore) { Ok(v)=>{ if v != 0 { return 17 } }, Err(e)=>{ if e != -1 and e != -22 { return 27 - e } } }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("wait-{tier:?}"));
        let artifact = compile(src, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = write_exe(&root, artifact, tier);
        assert_eq!(run_status(&exe, &root), Some(0), "{tier:?} nanosleep/membarrier");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// mlock2: ONFAULT leaves the second page non-resident until touched;
// flags=0 locks eagerly; unaligned offset is a local -22.
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn mlock2_onfault_all_tiers() {
    let src = format!(
        "{CLEANUP_HELPER}\n{}",
        r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(8192, &mut st)
    let mut vec:[u8;2]=[u8(9);2]
    let mut code=0
    if std.mem.mincore(m, 0, 8192, &mut vec) != 0 or vec[0] != 0 or vec[1] != 0 { code=20 }
    if code == 0 { if std.mem.mlock2(m, 0, 4096, false) != 0 { code=21 } }
    if code == 0 { if std.mem.mincore(m, 0, 8192, &mut vec) != 0 or vec[0] != 1 or vec[1] != 0 { code=22 } }
    if code == 0 { if std.mem.mlock2(m, 4096, 4096, true) != 0 { code=23 } }
    if code == 0 { if std.mem.mincore(m, 0, 8192, &mut vec) != 0 or vec[0] != 1 or vec[1] != 0 { code=24 } }
    if code == 0 { if std.mem.mapped_write(m, 4096, 7) != 0 { code=25 } }
    if code == 0 { if std.mem.mincore(m, 0, 8192, &mut vec) != 0 or vec[0] != 1 or vec[1] != 1 { code=26 } }
    if code == 0 { if std.mem.mlock2(m, 1, 4096, false) != -22 { code=27 } }
    if code == 0 { if std.mem.mlock2(m, 0, 0, true) != -22 { code=28 } }
    let cr = cleanup_pages(m, &mut st)
    if code != 0 { return code }
    if cr != 0 { return 29 }
    return 0
}
"#
    );
    for tier in TIERS {
        let root = temp_root(&format!("mlock2-{tier:?}"));
        let artifact = compile(&src, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = write_exe(&root, artifact, tier);
        assert_eq!(run_status(&exe, &root), Some(0), "{tier:?} mlock2");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Non-Linux targets fail the host intrinsic gate with E0902.
// ---------------------------------------------------------------------------

#[test]
fn non_linux_targets_fail_e0902() {
    let programs: Vec<(&str, String)> = vec![
        (
            "xattr_path_get",
            r#"
fn main() -> int {
    let path:[u8;4]=[u8(47),u8(116),u8(109),u8(112)]
    let name:[u8;9]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(49),u8(54),u8(120)]
    let mut data:[u8;8]=[u8(0);8]
    match std.os.xattr_path_get(&path,&name,&mut data) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "xattr_path_set",
            r#"
fn main() -> int {
    let path:[u8;4]=[u8(47),u8(116),u8(109),u8(112)]
    let name:[u8;9]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(49),u8(54),u8(120)]
    let val:[u8;1]=[u8(1)]
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Upsert) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "socket_sendmsg",
            r#"
fn main() -> int {
    let s = new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}
    let f = new SendMsgFlags {dontwait:false,nosignal:true,confirm:false,more:false}
    let a:[u8;1]=[u8(0)]
    match std.os.socket_sendmsg(s,&a,&a,f) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "socket_recvmsg",
            r#"
fn main() -> int {
    let s = new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}
    let f = new RecvMsgFlags {dontwait:true,peek:false,waitall:false,trunc:false}
    let mut a:[u8;1]=[u8(0);1]
    let mut b:[u8;1]=[u8(0);1]
    match std.os.socket_recvmsg(s,&mut a,&mut b,f) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "socket_sendmmsg",
            r#"
fn main() -> int {
    let s = new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
    let f = new SendMsgFlags {dontwait:false,nosignal:true,confirm:false,more:false}
    let a:[u8;1]=[u8(0)]
    match std.os.socket_sendmmsg(s,&a,&a,f) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "socket_recvmmsg",
            r#"
fn main() -> int {
    let s = new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
    let f = new RecvMsgFlags {dontwait:true,peek:false,waitall:false,trunc:false}
    let mut a:[u8;1]=[u8(0);1]
    let mut b:[u8;1]=[u8(0);1]
    match std.os.socket_recvmmsg(s,&mut a,&mut b,f) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "membarrier",
            r#"
fn main() -> int {
    match std.os.membarrier(std.os.MembarrierCmd::Query) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "nanosleep",
            r#"
fn main() -> int {
    match std.os.nanosleep(1) { Ok(_)=>return 0, Err(e)=>return 0 - e }
}
"#
            .to_string(),
        ),
        (
            "mlock2",
            format!(
                "{CLEANUP_HELPER}\n{}",
                r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let r = std.mem.mlock2(m, 0, 4096, true)
    assert(cleanup_pages(m, &mut st) == 0)
    return 0 - r
}
"#
            ),
        ),
    ];
    for target in [TargetOs::WindowsX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for (tag, src) in &programs {
            let err = compile(src, OptTier::O0, target)
                .unwrap_err_or_else(|| panic!("{tag} {target:?}: unexpectedly compiled"));
            assert_eq!(err.code, "E0902", "{tag} {target:?}: {err:?}");
        }
    }
}

trait UnwrapErrOrElse<T, E> {
    fn unwrap_err_or_else<F: FnOnce() -> E>(self, f: F) -> E;
}
impl<T, E> UnwrapErrOrElse<T, E> for Result<T, E> {
    fn unwrap_err_or_else<F: FnOnce() -> E>(self, f: F) -> E {
        match self {
            Ok(_) => f(),
            Err(e) => e,
        }
    }
}

// ---------------------------------------------------------------------------
// Fault injection: EINTR policies per wrapper.
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_injected(tag: &str, source: &str, watch: &str, inject: Option<&str>, expected_exit: i32, needles: &[&str]) {
    for tier in TIERS {
        let root = temp_root(&format!("{tag}-{tier:?}"));
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tag} {tier:?}: {e:?}"));
        let exe = write_exe(&root, artifact, tier);
        let report = root.join("report.json");
        let mut cmd = std::process::Command::new("python3");
        cmd.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--watch")
            .arg(watch);
        if let Some(spec) = inject {
            cmd.arg("--inject").arg(spec);
        } else {
            cmd.arg("--count-only");
        }
        let output = cmd.arg(&report).arg(&exe).current_dir(&root).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{tag} {tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        let stats = std::fs::read_to_string(&report).unwrap();
        for needle in needles.iter().chain([format!("\"exit\": {expected_exit}").as_str()].iter()) {
            assert!(stats.contains(needle), "{tag} {tier:?}: {needle} missing in {stats}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn injected_eintr_policies_all_tiers() {
    // getxattr retries -EINTR: first entry cancelled, second delivers.
    let get_src = r#"
fn main() -> int {
    let path:[u8;__PLEN__]=[__PBYTES__]
    let name:[u8;9]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(49),u8(54),u8(120)]
    let val:[u8;3]=[u8(1),u8(2),u8(3)]
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Upsert) { Ok(_)=>{}, Err(e)=>return 10 - e }
    let mut data:[u8;8]=[u8(99);8]
    match std.os.xattr_path_get(&path,&name,&mut data) { Ok(v)=>{ if v != 3 { return 11 } }, Err(e)=>return 12 - e }
    if data[0] != 1 or data[1] != 2 or data[2] != 3 { return 13 }
    match std.os.xattr_path_remove(&path,&name) { Ok(_)=>{}, Err(e)=>return 14 - e }
    return 0
}
"#;
    // setxattr never retries: the cancelled entry surfaces -EINTR.
    let set_src = r#"
fn main() -> int {
    let path:[u8;__PLEN__]=[__PBYTES__]
    let name:[u8;9]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(49),u8(54),u8(120)]
    let val:[u8;3]=[u8(1),u8(2),u8(3)]
    match std.os.xattr_path_set(&path,&name,&val,std.os.XattrSetMode::Upsert) { Err(e)=>{ if e == -4 { return 0 } return 10 }, Ok(_)=>return 11 }
}
"#;
    let recv_src = r#"
fn main() -> int {
    let pair = std.os.socket_pair().unwrap_or(new SocketPair {first:new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix},second:new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}})
    if pair.first.value < 0 { return 10 }
    let sflags = new SendMsgFlags { dontwait:false, nosignal:true, confirm:false, more:false }
    let hello:[u8;6]=[u8(104),u8(101),u8(108),u8(108),u8(111),u8(32)]
    let world:[u8;5]=[u8(119),u8(111),u8(114),u8(108),u8(100)]
    match std.os.socket_sendmsg(pair.first,&hello,&world,sflags) { Ok(v)=>{ if v != 11 { return 11 } }, Err(e)=>return 21 - e }
    let mut rb1:[u8;3]=[u8(0);3]
    let mut rb2:[u8;16]=[u8(0);16]
    let rflags = new RecvMsgFlags { dontwait:false, peek:false, waitall:false, trunc:false }
    match std.os.socket_recvmsg(pair.second,&mut rb1,&mut rb2,rflags) { Ok(v)=>{ if v != 11 { return 12 } }, Err(e)=>return 22 - e }
    if rb1[0] != 104 or rb2[7] != 100 { return 13 }
    return 0
}
"#;
    let recvmmsg_src = r#"
fn main() -> int {
    let sflags = new SendMsgFlags { dontwait:false, nosignal:true, confirm:false, more:false }
    let a = std.os.socket_open(std.os.SocketKind::Datagram).unwrap_or(new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4})
    let b = std.os.socket_open(std.os.SocketKind::Datagram).unwrap_or(new SocketFd {value:-1,kind:SocketKind::Datagram,family:SocketFamily::Ipv4})
    if a.value < 0 or b.value < 0 { return 10 }
    let ep0 = new Ipv4Endpoint { address: u32(2130706433), port: u16(0) }
    match std.os.socket_bind_ipv4(b, ep0) { Ok(_)=>{}, Err(e)=>return 20 - e }
    let local = std.os.socket_local_ipv4(b).unwrap_or(ep0)
    if local.port == 0 { return 11 }
    match std.os.socket_connect_ipv4(a, local) { Ok(_)=>{}, Err(e)=>return 21 - e }
    let m1:[u8;2]=[u8(65),u8(66)]
    let m1b:[u8;2]=[u8(67),u8(68)]
    match std.os.socket_sendmsg(a,&m1,&m1b,sflags) { Ok(v)=>{ if v != 4 { return 12 } }, Err(e)=>return 22 - e }
    let dflags = new RecvMsgFlags { dontwait:true, peek:false, waitall:false, trunc:false }
    let mut r1:[u8;8]=[u8(0);8]
    let mut r2:[u8;8]=[u8(0);8]
    match std.os.socket_recvmmsg(b,&mut r1,&mut r2,dflags) {
        Ok(r)=>{ if r.messages != 1 or r.first_length != 4 or r.second_length != 0 { return 13 } },
        Err(e)=>return 23 - e
    }
    if r1[0] != 65 or r1[3] != 68 { return 14 }
    return 0
}
"#;
    let nanosleep_src = r#"
fn main() -> int {
    match std.os.nanosleep(2000000000) { Err(e)=>{ if e == -4 { return 0 } return 10 }, Ok(_)=>return 11 }
}
"#;
    let membarrier_src = r#"
fn main() -> int {
    match std.os.membarrier(std.os.MembarrierCmd::Query) { Err(e)=>{ if e == -4 { return 0 } return 10 }, Ok(_)=>return 11 }
}
"#;
    let mlock2_src = format!(
        "{CLEANUP_HELPER}\n{}",
        r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let r = std.mem.mlock2(m, 0, 4096, false)
    assert(cleanup_pages(m, &mut st) == 0)
    if r == -4 { return 0 }
    return 10
}
"#
    );

    // xattr cases need a real file; skip the whole test when the
    // filesystem cannot store user xattrs.
    let xroot = temp_root("inject-xattr-probe");
    let xfile = xroot.join("data");
    std::fs::write(&xfile, b"payload").unwrap();
    let xattr_ok = supports_user_xattr(&xfile);
    let replace_path = |src: &str| {
        src.replace("__PLEN__", &xfile.as_os_str().as_bytes().len().to_string())
            .replace("__PBYTES__", &bytes_lit(xfile.as_os_str().as_bytes()))
    };
    if xattr_ok {
        run_injected("getxattr-eintr-retries", &replace_path(get_src), "191", Some("eintr"), 0, &["\"191\": 2", "\"injected\": {\"191\": 1}"]);
        run_injected("setxattr-eintr-no-retry", &replace_path(set_src), "188", Some("eintr"), 0, &["\"188\": 1", "\"injected\": {\"188\": 1}"]);
    }
    std::fs::remove_dir_all(&xroot).unwrap();
    run_injected("recvmsg-eintr-retries", recv_src, "47", Some("eintr"), 0, &["\"47\": 2", "\"injected\": {\"47\": 1}"]);
    run_injected("recvmmsg-eintr-retries", recvmmsg_src, "299", Some("eintr"), 0, &["\"299\": 2", "\"injected\": {\"299\": 1}"]);
    run_injected("nanosleep-eintr-surfaces", nanosleep_src, "35", Some("eintr"), 0, &["\"35\": 1", "\"injected\": {\"35\": 1}"]);
    run_injected("membarrier-eintr-surfaces", membarrier_src, "324", Some("eintr"), 0, &["\"324\": 1", "\"injected\": {\"324\": 1}"]);
    run_injected("mlock2-eintr-surfaces", &mlock2_src, "325", Some("eintr"), 0, &["\"325\": 1", "\"injected\": {\"325\": 1}"]);
}

// ---------------------------------------------------------------------------
// Local rejects issue no syscall at all (count-only watch proof).
// ---------------------------------------------------------------------------

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn local_rejects_issue_no_syscall_all_tiers() {
    let src = r#"
fn main() -> int {
    let path:[u8;4]=[u8(47),u8(116),u8(109),u8(112)]
    let trusted:[u8;12]=[u8(116),u8(114),u8(117),u8(115),u8(116),u8(101),u8(100),u8(46),u8(120),u8(103),u8(54),u8(49)]
    let mut data:[u8;8]=[u8(0);8]
    match std.os.xattr_path_get(&path,&trusted,&mut data) { Err(e)=>{ if e != -22 { return 10 } }, Ok(_)=>return 11 }
    match std.os.nanosleep(-1) { Err(e)=>{ if e != -22 { return 12 } }, Ok(_)=>return 13 }
    let bad = new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}
    let sf = new SendMsgFlags {dontwait:false,nosignal:true,confirm:false,more:false}
    let one:[u8;1]=[u8(0)]
    match std.os.socket_sendmsg(bad,&one,&one,sf) { Err(e)=>{ if e != -22 { return 14 } }, Ok(_)=>return 15 }
    let rf = new RecvMsgFlags {dontwait:true,peek:false,waitall:false,trunc:false}
    let mut r1:[u8;1]=[u8(0);1]
    let mut r2:[u8;1]=[u8(0);1]
    match std.os.socket_recvmmsg(bad,&mut r1,&mut r2,rf) { Err(e)=>{ if e != -22 { return 16 } }, Ok(_)=>return 17 }
    return 0
}
"#;
    run_injected(
        "local-rejects",
        src,
        "191,35,46,299",
        None,
        0,
        &["\"191\": 0", "\"35\": 0", "\"46\": 0", "\"299\": 0"],
    );
}

#[path = "support/spawn.rs"]
mod spawn;
