use golda::cpu::CpuFeatures;
use golda::ast::{OptTier, TargetOs};

#[test]
fn emit_debug_exes() {
    let programs: &[(&str, &str)] = &[
        ("utime", r#"
fn main() -> int {
    let p:[u8;8]=[u8(117),u8(116),u8(46),u8(100),u8(97),u8(116),u8(49),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utime(&p, 1000000000, 1100000000) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    return 0
}
"#),
        ("futex", r#"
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
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let w = std.mem.futex_wake(m, 0, 1)
    let mismatch = std.mem.futex_waitv(m, 0, 1, -1)
    let timed = std.mem.futex_waitv(m, 0, 0, 30)
    let bad_off = std.mem.futex_waitv(m, 4096, 0, 0)
    let bad_align = std.mem.futex_waitv(m, 2, 0, 0)
    let bad_val = std.mem.futex_waitv(m, 0, 4294967296, 0)
    let bad_count = std.mem.futex_wake(m, 0, -1)
    let big_count = std.mem.futex_wake(m, 0, 2147483648)
    assert(cleanup_pages(m, &mut st) == 0)
    if w != 0 { return 10 }
    if mismatch != -11 { return 0 - mismatch }
    if timed != -110 { return 50 + (0 - timed) }
    if bad_off != -22 { return 60 + (0 - bad_off) }
    if bad_align != -22 { return 70 + (0 - bad_align) }
    if bad_val != -22 { return 80 + (0 - bad_val) }
    if bad_count != -22 { return 90 + (0 - bad_count) }
    if big_count != -22 { return 95 + (0 - big_count) }
    return 0
}
"#),
        ("runat", r#"
fn main() -> int {
    let path:[u8;9]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101)]
    let argv:[u8;2]=[u8(116),u8(0)]
    match std.os.run_at(-100, &path, &argv, 0, 1, 2) {
        Err(e)=>return 0 - e,
        Ok(st)=>{ match st { ProcessStatus::Exited(c)=>{ if c == 0 { return 0 } return 11 }, ProcessStatus::Signaled(_)=>return 12 } }
    }
}
"#),
        ("o2", r#"
fn main() -> int {
    let p:[u8;7]=[u8(111),u8(50),u8(46),u8(100),u8(97),u8(116),u8(56)]
    let fd = std.os.openat2(-100, &p, 65, 384, 0).unwrap_or(-1)
    if fd < 0 { return 10 }
    match std.os.close(fd) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.openat2(-100, &p, 18, 0, 0) { Err(e)=>{ if e == -22 { return 0 } return 1 }, Ok(_)=>return 2 }
}
"#),
        ("utms", r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off]) | (i64(b[off + 1]) << 8) | (i64(b[off + 2]) << 16) | (i64(b[off + 3]) << 24) | (i64(b[off + 4]) << 32) | (i64(b[off + 5]) << 40) | (i64(b[off + 6]) << 48) | (i64(b[off + 7]) << 56)
}
fn main() -> int {
    let p:[u8;11]=[u8(117),u8(116),u8(46),u8(100),u8(97),u8(116),u8(51),u8(48),u8(48),u8(48),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.utimensat(-100, &p, 1000000000, 500, 1100000000, 600, 0) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    match std.os.utimensat(-100, &p, 0, -1, 0, -2, 0) { Err(e)=>{ if e != -22 { return 40+(0-e) } }, Ok(v)=>{ if v != 0 { return 39 } } }
    match std.os.utimensat(-100, &p, 0, 0, 0, 0, 4) { Err(e)=>{ if e == -22 { return 0 } return 14 }, Ok(_)=>return 15 }
}
"#),
        ("rlim", r#"
fn main() -> int {
    match std.os.getrlimit(RlimitKind::Nofile) {
        Err(e)=>{ return 10 },
        Ok(cur)=>{ match std.os.setrlimit(RlimitKind::Nofile, cur.cur, cur.max) { Err(e)=>{ return 1 }, Ok(_)=>{} } }
    }
    match std.os.setrlimit(RlimitKind::Nofile, 1000000, 1024) { Err(e)=>{ if e == -22 { return 0 } return 2 }, Ok(_)=>{ return 3 } }
}
"#),
        ("futs", r#"
fn main() -> int {
    let p:[u8;9]=[u8(102),u8(116),u8(46),u8(100),u8(97),u8(116),u8(57),u8(48),u8(48)]
    let f = std.os.create_new_bytes(&p).unwrap_or(-1)
    if f < 0 { return 10 }
    match std.os.close(f) { Err(e)=>return 11, Ok(_)=>{} }
    match std.os.futimesat(-100, &p, 1000000000, 1, 1100000000, 2) { Err(e)=>return 12, Ok(v)=>{ if v != 0 { return 13 } } }
    match std.os.futimesat(-101, &p, 0, 0, 0, 0) { Err(e)=>{ if e == -22 { return 0 } return 14 }, Ok(_)=>return 15 }
}
"#),
    ];
    for (tag, src) in programs {
        let artifact = golda::compile_source_with_options(
            src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None)
            .unwrap_or_else(|e| panic!("{tag}: {e:?}"));
        let exe = std::env::temp_dir().join(format!("golda_dbg_{tag}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        println!("wrote {exe:?}");
    }
}

#[test]
fn o2_le_word_probe() {
    use golda::cpu::CpuFeatures;
    let variants: &[(&str, &str)] = &[
        ("baseline", r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off]) | (i64(b[off + 1]) << 8) | (i64(b[off + 2]) << 16) | (i64(b[off + 3]) << 24) | (i64(b[off + 4]) << 32) | (i64(b[off + 5]) << 40) | (i64(b[off + 6]) << 48) | (i64(b[off + 7]) << 56)
}
fn main() -> int {
    let mut rec:[u8;144]=[u8(0);144]
    rec[0] = u8(7)
    return le_word(&rec, 0)
}
"#),
        ("no-shifts", r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off])
}
fn main() -> int {
    let mut rec:[u8;144]=[u8(0);144]
    rec[0] = u8(7)
    return le_word(&rec, 0)
}
"#),
        ("small-shifts", r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off]) | (i64(b[off + 1]) << 8) | (i64(b[off + 2]) << 16) | (i64(b[off + 3]) << 24)
}
fn main() -> int {
    let mut rec:[u8;144]=[u8(0);144]
    rec[0] = u8(7)
    return le_word(&rec, 0)
}
"#),
        ("no-helper", r#"
fn main() -> int {
    let mut rec:[u8;144]=[u8(0);144]
    rec[0] = u8(7)
    return i64(rec[0]) | (i64(rec[1]) << 8)
}
"#),
        ("helper-imm-array", r#"
fn le_word(b: &[u8], off: int) -> int {
    return i64(b[off]) | (i64(b[off + 1]) << 8) | (i64(b[off + 2]) << 16) | (i64(b[off + 3]) << 24) | (i64(b[off + 4]) << 32) | (i64(b[off + 5]) << 40) | (i64(b[off + 6]) << 48) | (i64(b[off + 7]) << 56)
}
fn main() -> int {
    let rec:[u8;8]=[u8(1),u8(2),u8(3),u8(4),u8(5),u8(6),u8(7),u8(8)]
    return le_word(&rec, 0)
}
"#),
        ("while-index", r#"
fn le_word(b: &[u8], off: int) -> int {
    let mut acc = 0
    let mut k = 0
    while k < 8 {
        acc = acc | (i64(b[off + k]) << (k * 8))
        k = k + 1
    }
    return acc
}
fn main() -> int {
    let mut rec:[u8;144]=[u8(0);144]
    rec[0] = u8(7)
    return le_word(&rec, 0)
}
"#),
    ];
    for (tag, src) in variants {
        let res = golda::compile_source_with_options(
            src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O2, None);
        match res {
            Ok(_) => println!("PROBE {tag}: OK"),
            Err(e) => println!("PROBE {tag}: ERR {} {}", e.code, e.title),
        }
    }
}

#[test]
fn o2_utime_exact_probe() {
    use golda::cpu::CpuFeatures;
    // The exact-repro source is a machine-local scratch file; skip the probe
    // on hosts that do not have it (include_str! would not even compile).
    let src = match std::fs::read_to_string("/tmp/utime_exact.src") {
        Ok(s) => s,
        Err(_) => {
            println!("EXACT: skipped (/tmp/utime_exact.src absent)");
            return;
        }
    };
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let res = golda::compile_source_with_options(
            &src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None);
        match res {
            Ok(_) => println!("EXACT {tier:?}: OK"),
            Err(e) => println!("EXACT {tier:?}: ERR {} {} span={:?} title={}", e.code, tier as u8, e.span, e.title),
        }
    }
}

#[test]
fn o2_bisect_probe() {
    use golda::cpu::CpuFeatures;
    let mut files: Vec<_> = match std::fs::read_dir("/tmp/probes") {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => {
            println!("BISECT: skipped (/tmp/probes absent)");
            return;
        }
    };
    files.sort();
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let tag = path.file_stem().unwrap().to_str().unwrap().to_string();
        let res = golda::compile_source_with_options(
            &src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O2, None);
        match res {
            Ok(_) => println!("BISECT {tag}: OK"),
            Err(e) => println!("BISECT {tag}: ERR {} {}", e.code, e.title),
        }
    }
}

#[test]
fn o2_suite_bodies_probe() {
    use golda::cpu::CpuFeatures;
    let dir = std::env::var("PROBE_DIR").unwrap_or("/tmp/probe_bodies".into());
    let mut files: Vec<_> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => {
            println!("BODY: skipped ({dir} absent)");
            return;
        }
    };
    files.sort();
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let tag = path.file_stem().unwrap().to_str().unwrap().to_string();
        for tier in [OptTier::O2, OptTier::O3] {
            let res = golda::compile_source_with_options(
                &src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None);
            match res {
                Ok(_) => println!("BODY {tag} {tier:?}: OK"),
                Err(e) => {
                    let span = e.span;
                    let s0 = span.start as usize;
                    let s1 = (span.end as usize).max(s0 + 12);
                    let snippet: String = src.chars().skip(s0).take(s1 - s0).collect();
                    println!("BODY {tag} {tier:?}: ERR {} {} span={:?} snippet={:?}", e.code, e.title, span, snippet);
                }
            }
        }
    }
}
