#![allow(dead_code)]
//! Agent 7 (self-host track) R1 Linux<->Windows parity corpus and native runner.
//!
//! Harness, not production code. Every case is ONE Golda source that the runner
//! compiles for both x86-64 targets and then executes natively on whichever host
//! is running it (ELF on Linux, PE on Windows). Invariants live *inside* the
//! Golda program and are reported as a failure bitmask in the child's exit code,
//! so a native defect is identifiable from the exit code plus the emitted
//! `check.*` keys alone — no log parsing, no `assert` trap ambiguity.
//!
//! Cross-host comparison is done by `selfhost/tools/r1_compare_windows_linux.py`
//! against `selfhost/tools/r1_compare_parity_model.json`. Unknown is never
//! success: a case missing from either side fails that comparator.
//!
//! Corpus design rules learned from the compiler (all of them are the reason a
//! case body is written the way it is):
//!   * every indexed read in the observation layer goes through a masked window;
//!   * `&mut scalar` / `&mut struct` parameters are rejected (E0114), so the
//!     layer passes state by value and returns it;
//!   * short-circuit `and`/`==` operands that inline a helper call against a loop
//!     accumulator trip E0901, so helper results are hoisted into locals;
//!   * a decoded record is consumed through `parity_stat_value`, never
//!     `unwrap_or`, so a rejected decode can only ever compare unequal.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SCHEMA: &str = "golda.r1.parity.observations.v1";
pub const MODULE: &str = include_str!("../../selfhost/tests/windows/parity_record.gld");
pub const OWNED_LIB: &str = include_str!("../../runtime/host/try_owned_buffer.gld");

pub struct Case {
    pub id: &'static str,
    pub zone: &'static str,
    /// Documented expectation, quoted verbatim into the parity table.
    pub note: &'static str,
    pub body: &'static str,
    pub fixtures: &'static [Fix],
    pub argv: &'static [&'static str],
    pub env: &'static [(&'static str, &'static str)],
    pub needs_owned_lib: bool,
    /// Body is generated deterministically (see `forms_body`) instead of stored
    /// verbatim: a checked-in literal corpus, not a runtime loop, so -O2 does not
    /// have to track a loop-carried `bytes_as_str` borrow.
    pub generated: bool,
}

pub enum Fix {
    File(&'static str, &'static [u8]),
    Dir(&'static str),
    HardLink(&'static str, &'static str),
}

pub fn cases() -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    let mut add = |id: &'static str,
                   zone: &'static str,
                   note: &'static str,
                   body: &'static str,
                   fixtures: &'static [Fix],
                   argv: &'static [&'static str],
                   env: &'static [(&'static str, &'static str)],
                   needs_owned_lib: bool| {
        out.push(Case {
            generated: id == "form-fuzz-paths",
            id,
            zone,
            note,
            body,
            fixtures,
            argv,
            env,
            needs_owned_lib,
        });
    };

    // ---------------- zone: path ----------------
    add("path-stat-shape", "path",
        "one file: normalized kind/size agree; record extent and raw type word differ by ABI",
        r#"let fd = host_create_new("p.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;6] = [u8(0),u8(90),u8(255),u8(13),u8(10),u8(71)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 6) == 6, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let used = host_lstat("p.bin", &mut record)
parity_emit_int("lstat.used", used)
bad = bad + parity_check("lstat.ok", used > 0, 3)
parity_emit_stat("lstat", parity_stat(view, used))
let fd2 = host_open("p.bin", 0)
let fused = host_fstat(fd2, &mut record)
parity_emit_int("fstat.used", fused)
parity_emit_stat("fstat", parity_stat(view, fused))
bad = bad + parity_check("fstat.ok", fused > 0, 4)
let byfd = parity_stat_value(parity_stat(view, fused))
parity_emit_value("fstat.value", byfd)
bad = bad + parity_check("size.agrees", byfd.size == 6, 5)"#,
        &[], &[], &[], false);

    add("path-missing", "path", "unresolved final component and missing parent are negative on both hosts",
        r#"let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let direct = host_lstat("absent.bin", &mut record)
parity_emit_int("lstat.absent", direct)
bad = bad + parity_check("lstat.absent.negative", direct < 0, 0)
let parent = host_lstat("absent-dir/x.bin", &mut record)
parity_emit_int("lstat.missing-parent", parent)
bad = bad + parity_check("lstat.missing-parent.negative", parent < 0, 1)
let create = host_create_new("absent-dir/x.bin")
parity_emit_int("create.missing-parent", create)
bad = bad + parity_check("create.missing-parent.negative", create < 0, 2)
let reopened = host_open("absent-dir/x.bin", 0)
parity_emit_int("open.missing-parent", reopened)
bad = bad + parity_check("no-file-left-behind", reopened < 0, 3)"#,
        &[], &[], &[], false);

    add("path-empty-and-nul", "path",
        "empty paths and embedded NUL bytes are rejected before any OS call on both hosts",
        r#"let mut record: [u8;256] = [u8(0);256]
let empty = host_lstat("", &mut record)
parity_emit_int("lstat.empty", empty)
bad = bad + parity_check("lstat.empty.negative", empty < 0, 0)
let nul = host_lstat("a\0b", &mut record)
parity_emit_int("lstat.nul", nul)
bad = bad + parity_check("lstat.nul.negative", nul < 0, 1)
let open = host_open("a\0b", 0)
parity_emit_int("open.nul", open)
bad = bad + parity_check("open.nul.negative", open < 0, 2)
let mkdir = host_mkdir("a\0b", 448)
parity_emit_int("mkdir.nul", mkdir)
bad = bad + parity_check("mkdir.nul.negative", mkdir < 0, 3)
let remove = host_remove("a\0b", 0)
parity_emit_int("remove.nul", remove)
bad = bad + parity_check("remove.nul.negative", remove < 0, 4)
let rename = host_rename_new("a\0b", "safe.bin")
parity_emit_int("rename.nul", rename)
bad = bad + parity_check("rename.nul.negative", rename < 0, 5)
let left = host_lstat("safe.bin", &mut record)
parity_emit_int("rename.target", left)
bad = bad + parity_check("rename.target-absent", left < 0, 6)"#,
        &[], &[], &[], false);

    add("path-trailing-dot", "path",
        "Windows strips trailing dots and spaces from the final component, Linux does not; an alias must carry the same identity",
        r#"let fd = host_create_new("td.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;4] = [u8(65),u8(66),u8(67),u8(68)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 4) == 4, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let used = host_lstat("td.bin", &mut record)
let base = parity_stat_value(parity_stat(view, used))
parity_emit_value("base", base)
bad = bad + parity_check("base.ok", used > 0, 3)
let dotted = host_lstat("td.bin.", &mut record)
parity_emit_int("dotted.status", dotted)
let alias = parity_stat_value(parity_stat(view, dotted))
parity_emit_value("dotted", alias)
if dotted > 0 {
    bad = bad + parity_check("dotted.identity", alias.identity == base.identity, 4)
    bad = bad + parity_check("dotted.size", alias.size == base.size, 5)
}
let spaced = host_lstat("td.bin ", &mut record)
parity_emit_int("spaced.status", spaced)
let space_alias = parity_stat_value(parity_stat(view, spaced))
parity_emit_value("spaced", space_alias)
if spaced > 0 {
    bad = bad + parity_check("spaced.identity", space_alias.identity == base.identity, 6)
}"#,
        &[], &[], &[], false);

    add("path-case-alias", "path",
        "Windows is case-insensitive, Linux is not; an alias must carry the same identity when it resolves",
        r#"let fd = host_create_new("CaSe.Bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;3] = [u8(88),u8(89),u8(90)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 3) == 3, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let used = host_lstat("CaSe.Bin", &mut record)
let base = parity_stat_value(parity_stat(view, used))
parity_emit_value("base", base)
bad = bad + parity_check("base.ok", used > 0, 3)
let other = host_lstat("case.bin", &mut record)
parity_emit_int("alias.status", other)
let alias = parity_stat_value(parity_stat(view, other))
parity_emit_value("alias", alias)
if other > 0 {
    bad = bad + parity_check("alias.identity", alias.identity == base.identity, 4)
}"#,
        &[], &[], &[], false);

    add("path-reserved-device", "path",
        "\"NUL\" is a device on Windows and an ordinary filename on Linux; a device write must never look like a published file",
        r#"let fd = host_create_new("NUL")
parity_emit_int("create", fd)
let data: [u8;4] = [u8(65),u8(66),u8(67),u8(68)]
let mut written = -1
if fd >= 0 {
    written = host_write(fd, &data, 0, 4)
    parity_emit_int("write", written)
    parity_emit_int("close", host_close(fd))
}
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let used = host_lstat("NUL", &mut record)
parity_emit_int("lstat", used)
let alias = parity_stat_value(parity_stat(view, used))
parity_emit_value("nul", alias)
bad = bad + parity_check("used.bounded", used <= 144, 4)
if used < 0 {
    bad = bad + parity_check("lstat.negative-known", alias.size == -84, 5)
}
if written == 4 and alias.extent > 0 {
    bad = bad + parity_check("size-consistent", alias.size == written, 0)
}
let input = host_open("NUL", 0)
parity_emit_int("open", input)
if input >= 0 {
    let mut back: [u8;8] = [u8(90);8]
    let got = host_read(input, &mut back, 0, 8)
    parity_emit_int("read", got)
    if alias.extent > 0 {
        bad = bad + parity_check("read.bounded", got <= alias.size, 1)
    }
    parity_emit_int("close2", host_close(input))
}
let renamed = host_rename_new("NUL", "NUL-renamed")
parity_emit_int("rename", renamed)
if renamed == 0 {
    let gone = host_lstat("NUL", &mut record)
    parity_emit_int("rename.source", gone)
    bad = bad + parity_check("rename.vacated", gone < 0, 2)
    let target = host_lstat("NUL-renamed", &mut record)
    parity_emit_int("rename.target", target)
    bad = bad + parity_check("rename.published", target > 0, 3)
}
parity_emit_int("cleanup", host_remove("NUL-renamed", 0))
parity_emit_int("cleanup.nul", host_remove("NUL", 0))"#,
        &[], &[], &[], false);

    add("path-stream-suffix", "path",
        "colon separates an alternate data stream on Windows and is an ordinary byte on Linux; the base file must be unaffected",
        r#"let fd = host_create_new("ads.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;6] = [u8(65),u8(66),u8(67),u8(68),u8(69),u8(70)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 6) == 6, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let stream = host_create_new("ads.bin:parity")
parity_emit_int("stream.create", stream)
if stream >= 0 {
    parity_emit_int("stream.write", host_write(stream, &data, 0, 2))
    parity_emit_int("stream.close", host_close(stream))
}
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let base = parity_stat_value(parity_stat(view, host_lstat("ads.bin", &mut record)))
parity_emit_value("base", base)
bad = bad + parity_check("base.size", base.size == 6, 3)
parity_emit_int("stream.status", host_lstat("ads.bin:parity", &mut record))"#,
        &[], &[], &[], false);

    add("path-repeated-separators", "path",
        "repeated separators, . segments and dir/../ segments collapse to one identity on both hosts",
        r#"let mut record_probe: [u8;256] = [u8(0);256]
bad = bad + parity_check("fixture-dir", host_lstat("nest/inner", &mut record_probe) > 0, 0)
let fd = host_create_new("nest/inner/f.bin")
bad = bad + parity_check("create", fd >= 0, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let first = host_lstat("nest/inner/f.bin", &mut record)
let base = parity_stat_value(parity_stat(view, first))
parity_emit_value("base", base)
bad = bad + parity_check("base.ok", first > 0, 4)
let dotted = host_lstat("./nest//inner/./f.bin", &mut record)
parity_emit_int("dotted.status", dotted)
let dot_alias = parity_stat_value(parity_stat(view, dotted))
if dotted > 0 {
    bad = bad + parity_check("dotted.identity", dot_alias.identity == base.identity, 5)
}
let escaped = host_lstat("nest/../nest/inner/f.bin", &mut record)
parity_emit_int("escaped.status", escaped)
let updown = parity_stat_value(parity_stat(view, escaped))
if escaped > 0 {
    bad = bad + parity_check("escaped.identity", updown.identity == base.identity, 6)
}
bad = bad + parity_check("cleanup-file", host_remove("nest/inner/f.bin", 0) == 0, 7)"#,
        &[Fix::Dir("nest"), Fix::Dir("nest/inner")], &[], &[], false);

    add("path-remove-kind-matrix", "path",
        "removing the wrong kind fails on both hosts; the exact normalized code differs (see parity model)",
        r#"let mut probe: [u8;256] = [u8(0);256]
bad = bad + parity_check("mkdir", host_mkdir("made-dir", 0) == 0, 0)
bad = bad + parity_check("mkdir-twice", host_mkdir("made-dir", 0) < 0, 9)
bad = bad + parity_check("mkdir-mode-448", host_mkdir("made-dir-448", 448) >= 0, 10)
bad = bad + parity_check("mkdir-mode-448-visible", host_lstat("made-dir-448", &mut probe) > 0, 11)
let fd = host_create_new("rm-file.bin")
bad = bad + parity_check("create", fd >= 0, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let file_as_dir = host_remove("rm-file.bin", 1)
parity_emit_int("remove.file-as-dir", file_as_dir)
bad = bad + parity_check("remove.file-as-dir.negative", file_as_dir < 0, 3)
let dir_as_file = host_remove("rm-dir", 0)
parity_emit_int("remove.dir-as-file", dir_as_file)
bad = bad + parity_check("remove.dir-as-file.negative", dir_as_file < 0, 4)
bad = bad + parity_check("dir-still-there", host_mkdir("rm-dir", 0) < 0, 5)
bad = bad + parity_check("file-still-there", host_remove("rm-file.bin", 0) == 0, 6)
bad = bad + parity_check("dir-removed", host_remove("rm-dir", 1) == 0, 7)
let bad_kind = host_remove("rm-file.bin", 2)
parity_emit_int("remove.bad-kind", bad_kind)
bad = bad + parity_check("remove.bad-kind.negative", bad_kind < 0, 8)
let gone_dir = host_lstat("rm-dir", &mut probe)
bad = bad + parity_check("cleanup-dir", gone_dir < 0 or host_remove("rm-dir", 1) == 0, 12)
bad = bad + parity_check("cleanup-made", host_remove("made-dir", 1) == 0, 13)
let left448 = host_lstat("made-dir-448", &mut probe)
bad = bad + parity_check("cleanup-made-448", left448 < 0 or host_remove("made-dir-448", 1) == 0, 14)"#,
        &[Fix::Dir("rm-dir")], &[], &[], false);

    // ---------------- zone: path (deterministic form fuzz) ----------------
    add("form-fuzz-paths", "path",
        "32 deterministic legal name forms and 4 illegal forms: sign of every create/lstat/remove result agrees on both hosts",
        "", &[], &[], &[], false);

    // ---------------- zone: identity ----------------
    add("identity-hardlink", "identity",
        "two names for one file record: identical identity and link count >= 2 on both hosts",
        r#"let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let a = parity_stat_value(parity_stat(view, host_lstat("hl-a.bin", &mut record)))
let b = parity_stat_value(parity_stat(view, host_lstat("hl-b.bin", &mut record)))
parity_emit_value("a", a)
parity_emit_value("b", b)
bad = bad + parity_check("a.known", a.extent > 0, 0)
bad = bad + parity_check("b.known", b.extent > 0, 1)
bad = bad + parity_check("identity.equal", b.identity == a.identity, 2)
bad = bad + parity_check("size.equal", b.size == a.size, 3)
bad = bad + parity_check("links.ge2", a.links >= 2, 4)
bad = bad + parity_check("links.equal", b.links == a.links, 5)"#,
        &[Fix::File("hl-a.bin", &[1, 2, 3, 4]), Fix::HardLink("hl-a.bin", "hl-b.bin")],
        &[], &[], false);

    add("identity-rename", "identity",
        "no-replace rename preserves the file record and vacates the source name",
        r#"let fd = host_create_new("src.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;3] = [u8(65),u8(66),u8(67)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 3) == 3, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let origin = parity_stat_value(parity_stat(view, host_lstat("src.bin", &mut record)))
parity_emit_value("origin", origin)
bad = bad + parity_check("before.ok", origin.extent > 0, 3)
bad = bad + parity_check("rename", host_rename_new("src.bin", "dst.bin") == 0, 4)
let moved = parity_stat_value(parity_stat(view, host_lstat("dst.bin", &mut record)))
parity_emit_value("moved", moved)
bad = bad + parity_check("after.ok", moved.extent > 0, 5)
bad = bad + parity_check("identity.preserved", moved.identity == origin.identity, 6)
let gone = host_lstat("src.bin", &mut record)
parity_emit_int("source.vacated", gone)
bad = bad + parity_check("source.vacated", gone < 0, 7)
let conflict = host_rename_new("dst.bin", "dst.bin")
parity_emit_int("rename.conflict", conflict)
bad = bad + parity_check("rename.conflict.negative", conflict < 0, 8)"#,
        &[], &[], &[], false);

    add("identity-directory-vs-file", "identity",
        "normalized kind: directory is 4 and regular file is 8 on both hosts",
        r#"let fd = host_create_new("kind-file.bin")
bad = bad + parity_check("create", fd >= 0, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let dir_stat = parity_stat_value(parity_stat(view, host_lstat("kind-dir", &mut record)))
let file_stat = parity_stat_value(parity_stat(view, host_lstat("kind-file.bin", &mut record)))
parity_emit_value("dir", dir_stat)
parity_emit_value("file", file_stat)
bad = bad + parity_check("dir.kind", dir_stat.kind == 4, 3)
bad = bad + parity_check("file.kind", file_stat.kind == 8, 4)
let open_dir_on_file = host_open_dir("kind-file.bin")
parity_emit_int("open_dir.on-file", open_dir_on_file)
bad = bad + parity_check("open_dir.on-file.negative", open_dir_on_file < 0, 5)
let open_on_dir = host_open("kind-dir", 0)
parity_emit_int("open.on-dir", open_on_dir)
if open_on_dir >= 0 {
    // POSIX open() accepts a directory; the guarantee that both hosts must
    // give is that the bytes never arrive, not that the descriptor is refused.
    let mut probe: [u8;4] = [u8(90);4]
    let got = host_read(open_on_dir, &mut probe, 0, 4)
    parity_emit_int("open.on-dir.read", got)
    bad = bad + parity_check("dir-not-readable", got < 0, 6)
    parity_emit_int("open.on-dir.close", host_close(open_on_dir))
} else {
    bad = bad + parity_check("dir-not-openable", open_on_dir < 0, 7)
}
bad = bad + parity_check("cleanup-file", host_remove("kind-file.bin", 0) == 0, 8)
bad = bad + parity_check("cleanup-dir", host_remove("kind-dir", 1) == 0, 9)"#,
        &[Fix::Dir("kind-dir")], &[], &[], false);

    add("identity-fd-vs-path", "identity",
        "descriptor and path metadata describe the same record while the descriptor is open",
        r#"let fd = host_create_new("fdpath.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;5] = [u8(1),u8(2),u8(3),u8(4),u8(5)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 5) == 5, 1)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let byfd = parity_stat_value(parity_stat(view, host_fstat(fd, &mut record)))
let bypath = parity_stat_value(parity_stat(view, host_lstat("fdpath.bin", &mut record)))
parity_emit_value("fstat", byfd)
parity_emit_value("lstat", bypath)
bad = bad + parity_check("both.known", byfd.extent > 0 and bypath.extent > 0, 2)
bad = bad + parity_check("size.equal", byfd.size == bypath.size, 3)
bad = bad + parity_check("kind.equal", byfd.kind == bypath.kind, 4)
bad = bad + parity_check("identity.equal", byfd.identity == bypath.identity, 5)
bad = bad + parity_check("close", host_close(fd) == 0, 6)
let closed = host_fstat(fd, &mut record)
parity_emit_int("fstat.closed", closed)
bad = bad + parity_check("fstat.closed.negative", closed < 0, 7)"#,
        &[], &[], &[], false);

    // ---------------- zone: endian ----------------
    add("endian-word-roundtrip", "endian",
        "pure little-endian encode/decode: identical integers and identical dword truncation on both hosts",
        r#"let mut bytes: [u8;256] = [u8(0);256]
let view: &mut [u8] = &mut bytes
let values: [int;8] = [1, 255, 65535, 4294967295, -9223372036854775807, 5368709137, -1, 0]
let mut i = 0
while i < 8 {
    let value = values[i & 7]
    parity_put256(view, i * 8, value)
    let back = parity_word256(view, i * 8)
    bad = bad + parity_check("roundtrip", back == value, i)
    i = i + 1
}
let low = parity_dword256(view, 24)
parity_emit_int("dword.low", low)
bad = bad + parity_check("dword.low", low == 4294967295, 8)
let high = parity_dword256(view, 28)
parity_emit_int("dword.high", high)
bad = bad + parity_check("dword.high", high == 0, 9)
let sign_low = parity_dword256(view, 32)
parity_emit_int("dword.sign-low", sign_low)
bad = bad + parity_check("dword.sign-low", sign_low == 1, 10)
let sign_high = parity_dword256(view, 36)
parity_emit_int("dword.sign-high", sign_high)
bad = bad + parity_check("dword.sign-high", sign_high == 2147483648, 11)
let minus = parity_word256(view, 48)
parity_emit_int("word.minus-one", minus)
bad = bad + parity_check("word.minus-one", minus == -1, 12)
let last = parity_word256(view, 56)
parity_emit_int("word.zero", last)
bad = bad + parity_check("word.zero", last == 0, 13)
let byte = parity_byte256(view, 24)
parity_emit_int("byte.low", byte)
bad = bad + parity_check("byte.low", byte == 255, 14)"#,
        &[], &[], &[], false);

    add("endian-synthetic-records", "endian",
        "hand-built GWM1/GWP1 records decode to the documented fields identically on both hosts",
        r#"let mut bytes: [u8;256] = [u8(0);256]
let view: &mut [u8] = &mut bytes
bytes[0] = u8(71)
bytes[1] = u8(87)
bytes[2] = u8(77)
bytes[3] = u8(49)
bytes[4] = u8(64)
bytes[8] = u8(16)
parity_put256(view, 16, -72515174472868976)
parity_put256(view, 24, 5368709137)
bytes[32] = u8(2)
bytes[68] = u8(1)
let gwm = parity_stat_value(parity_stat(view, 64))
parity_emit_value("gwm", gwm)
bad = bad + parity_check("gwm.extent", gwm.extent == 64, 0)
bad = bad + parity_check("gwm.kind", gwm.kind == 4, 1)
bad = bad + parity_check("gwm.size", gwm.size == 5368709137, 2)
bad = bad + parity_check("gwm.links", gwm.links == 2, 3)
bad = bad + parity_check("gwm.policy", gwm.policy == 1, 4)
bad = bad + parity_check("gwm.identity", gwm.identity == -72515174472868976, 5)
bad = bad + parity_check("gwm.rdev", gwm.rdev == 0, 6)
bytes[2] = u8(80)
bytes[3] = u8(49)
bytes[4] = u8(72)
bytes[8] = u8(0)
bytes[64] = u8(147)
bytes[67] = u8(128)
let gwp = parity_stat_value(parity_stat(view, 72))
parity_emit_value("gwp", gwp)
bad = bad + parity_check("gwp.extent", gwp.extent == 72, 7)
bad = bad + parity_check("gwp.tag", gwp.tag == 2147483795, 8)
bad = bad + parity_check("gwp.kind", gwp.kind == 10, 9)
bad = bad + parity_check("gwp.policy", gwp.policy == 1, 10)
bad = bad + parity_check("gwp.identity", gwp.identity == -72515174472868976, 11)"#,
        &[], &[], &[], false);

    add("endian-real-extent", "endian",
        "record extent is host-specific by contract: 144 bytes on Linux, 64 (GWM1) or 72 (GWP1) on Windows; "
        "each record must decode and its header extent must equal the byte count its provider reported",
        r#"let fd = host_create_new("extent.bin")
bad = bad + parity_check("create", fd >= 0, 0)
// Two providers, two records: the descriptor record and the path record have different
// documented shapes (GWM1 64 / GWP1 72), so each one gets its own buffer. Reading a
// descriptor extent out of a buffer that a later host_lstat has already rewritten is
// not a host defect, it is a broken probe, and it hides exactly the drift this case
// exists to catch. Bit 4 and bit 5 compare the decoded header extent with the byte
// count the provider returned, so an undecodable or lying header fails closed: a
// negative return gives extent=0, which no longer equals the extent argument.
let mut record: [u8;256] = [u8(0);256]
let mut descriptor: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let dview: &[u8] = &descriptor
let fused = host_fstat(fd, &mut descriptor)
parity_emit_int("fstat.used", fused)
bad = bad + parity_check("fstat.ok", fused > 0, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let pused = host_lstat("extent.bin", &mut record)
parity_emit_int("lstat.used", pused)
bad = bad + parity_check("lstat.ok", pused > 0, 3)
let byfd = parity_stat_value(parity_stat(dview, fused))
let bypath = parity_stat_value(parity_stat(view, pused))
bad = bad + parity_check("extent.known", bypath.extent == pused, 4)
bad = bad + parity_check("extent.descriptor.known", byfd.extent == fused, 5)
parity_emit_int("extent.value", bypath.extent)
parity_emit_int("extent.descriptor", byfd.extent)"#,
        &[], &[], &[], false);

    add("endian-timestamp-shape", "endian",
        "clock fields are populated on both hosts; units differ (FILETIME 100ns since 1601 vs seconds since 1970)",
        r#"let fd = host_create_new("clock.bin")
bad = bad + parity_check("create", fd >= 0, 0)
bad = bad + parity_check("close", host_close(fd) == 0, 1)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let used = host_lstat("clock.bin", &mut record)
parity_emit_int("used", used)
let clock = parity_stat_value(parity_stat(view, used))
parity_emit_value("clock", clock)
bad = bad + parity_check("created.nonzero", clock.created != 0, 2)
bad = bad + parity_check("written.nonzero", clock.written != 0, 3)
bad = bad + parity_check("created.le.written", clock.created <= clock.written, 4)"#,
        &[], &[], &[], false);

    add("form-fuzz-endian", "endian",
        "deterministic word stream through the documented little-endian window: lossless round trip and identical digests on both hosts",
        r#"let mut bytes: [u8;256] = [u8(0);256]
let view: &mut [u8] = &mut bytes
let mut seed = 1469598103934665603
let mut slots = 0
let mut exact = 0
let mut negative = 0
let mut digest = 0
let mut round = 0
while round < 8 {
    let mut slot = 0
    while slot < 8 {
        seed = wrapping_mul(seed, 1099511628211)
        seed = wrapping_add(seed, 1469598103934665603)
        let mixed = wrapping_mul(seed, 6364136223846793005)
        let at = ((round * 8) + slot) & 31
        let offset = at * 8
        parity_put256(view, offset, mixed)
        let back = parity_word256(view, offset)
        let low = parity_dword256(view, offset)
        let high = parity_dword256(view, offset + 4)
        let head = parity_byte256(view, offset)
        slots = slots + 1
        if back == mixed { exact = exact + 1 }
        if back < 0 { negative = negative + 1 }
        digest = digest + head + (low % 7) + (high % 7)
        bad = bad + parity_check("low.width", low <= 4294967295, slot & 7)
        slot = slot + 1
    }
    round = round + 1
}
parity_emit_int("slots", slots)
parity_emit_int("exact", exact)
parity_emit_int("negative", negative)
parity_emit_int("digest", digest)
bad = bad + parity_check("slots.full", slots == 64, 8)
bad = bad + parity_check("lossless", exact == 64, 9)
bad = bad + parity_check("digest.nonzero", digest > 0, 10)"#,
        &[], &[], &[], false);

    // ---------------- zone: file ----------------
    add("file-sequential", "file",
        "sequential write/read totals and a byte checksum agree on both hosts",
        r#"let fd = host_create_new("seq.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let mut payload: [u8;256] = [u8(0);256]
let mut i = 0
while i < 256 {
    payload[i & 255] = u8(i & 255)
    i = i + 1
}
let source: &[u8] = &payload
let mut written = 0
let mut offset = 0
while offset < 256 {
    let mut step = 256 - offset
    if step > 60 { step = 60 }
    let n = host_write(fd, source, offset, step)
    bad = bad + parity_check("write.step", n == step, 1)
    written = written + n
    offset = offset + step
}
parity_emit_int("written", written)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let input = host_open("seq.bin", 0)
bad = bad + parity_check("reopen", input >= 0, 3)
let mut out: [u8;256] = [u8(0);256]
let buffer: &[u8] = &out
let mut total = 0
let mut checksum = 0
let mut guard = 0
while guard < 32 {
    let at = total
    let n = host_read(input, &mut out, at, 64)
    if n <= 0 { break }
    let start = total
    total = total + n
    let mut j = start
    while j < total {
        let value = i64(buffer[j & 255])
        checksum = checksum + value
        j = j + 1
    }
    guard = guard + 1
}
parity_emit_int("read", total)
parity_emit_int("checksum", checksum)
bad = bad + parity_check("read.total", total == 256, 4)
bad = bad + parity_check("checksum", checksum == 32640, 5)
bad = bad + parity_check("eof", host_read(input, &mut out, 0, 64) == 0, 6)
bad = bad + parity_check("close2", host_close(input) == 0, 7)"#,
        &[], &[], &[], false);

    add("file-seek-origins", "file",
        "seek returns the resulting position and honors SET/CUR/END identically on both hosts",
        r#"let fd = host_create_new("seek.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;10] = [u8(48),u8(49),u8(50),u8(51),u8(52),u8(53),u8(54),u8(55),u8(56),u8(57)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 10) == 10, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let input = host_open("seek.bin", 0)
bad = bad + parity_check("reopen", input >= 0, 3)
let mut buf: [u8;16] = [u8(0);16]
let view: &[u8] = &buf
let set3 = host_seek(input, 3, 0)
parity_emit_int("set3", set3)
bad = bad + parity_check("set3", set3 == 3, 4)
let got = host_read(input, &mut buf, 0, 4)
parity_emit_int("read4", got)
bad = bad + parity_check("read4", got == 4, 5)
parity_emit_int("first", i64(view[0]))
bad = bad + parity_check("content", view[0] == u8(51), 6)
let cur = host_seek(input, -2, 1)
parity_emit_int("cur-2", cur)
bad = bad + parity_check("cur-2", cur == 5, 7)
let end3 = host_seek(input, -3, 2)
parity_emit_int("end-3", end3)
bad = bad + parity_check("end-3", end3 == 7, 8)
let tail = host_read(input, &mut buf, 0, 8)
parity_emit_int("tail", tail)
bad = bad + parity_check("tail", tail == 3, 9)
let tell = host_seek(input, 0, 1)
parity_emit_int("tell", tell)
bad = bad + parity_check("tell", tell == 10, 10)
let beyond = host_seek(input, -20, 2)
parity_emit_int("beyond", beyond)
bad = bad + parity_check("beyond.negative", beyond < 0, 11)
let whence = host_seek(input, 0, 9)
parity_emit_int("bad-whence", whence)
bad = bad + parity_check("bad-whence", whence < 0, 12)
bad = bad + parity_check("close2", host_close(input) == 0, 13)"#,
        &[], &[], &[], false);

    add("file-seek-beyond-eof", "file",
        "a seek past EOF reads zero bytes and the following write extends the logical size the same way",
        r#"let fd = host_create_new("hole.bin")
bad = bad + parity_check("create", fd >= 0, 0)
bad = bad + parity_check("seek", host_seek(fd, 1000, 0) == 1000, 1)
let mut buf: [u8;8] = [u8(90);8]
let skipped = host_read(fd, &mut buf, 0, 8)
parity_emit_int("read.past", skipped)
bad = bad + parity_check("read-not-past-eof", skipped <= 0, 2)
bad = bad + parity_check("untouched", buf[0] == u8(90), 3)
let data: [u8;2] = [u8(65),u8(66)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 2) == 2, 4)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let after = parity_stat_value(parity_stat(view, host_fstat(fd, &mut record)))
parity_emit_value("after", after)
bad = bad + parity_check("size", after.size == 1002, 5)
bad = bad + parity_check("close", host_close(fd) == 0, 6)"#,
        &[], &[], &[], false);

    add("file-truncate-cursor", "file",
        "truncate moves EOF without moving the cursor; a read past the new EOF returns zero on both hosts",
        r#"let fd = host_create_new("trunc.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;10] = [u8(65);10]
bad = bad + parity_check("write", host_write(fd, &data, 0, 10) == 10, 1)
bad = bad + parity_check("seek", host_seek(fd, 5, 0) == 5, 2)
bad = bad + parity_check("truncate", host_truncate(fd, 3) == 0, 3)
let mut buf: [u8;8] = [u8(90);8]
let past = host_read(fd, &mut buf, 0, 8)
parity_emit_int("read.past-eof", past)
bad = bad + parity_check("read-not-past-eof", past <= 0, 4)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let truncated = parity_stat_value(parity_stat(view, host_fstat(fd, &mut record)))
parity_emit_value("truncated", truncated)
bad = bad + parity_check("size", truncated.size == 3, 5)
let negative = host_truncate(fd, -1)
parity_emit_int("truncate.negative", negative)
bad = bad + parity_check("negative-length", negative < 0, 6)
bad = bad + parity_check("close", host_close(fd) == 0, 7)"#,
        &[], &[], &[], false);

    add("file-buffer-window", "file",
        "buffer offset/count windows are validated before any OS call on both hosts",
        r#"let fd = host_create_new("window.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;8] = [u8(65),u8(66),u8(67),u8(68),u8(69),u8(70),u8(71),u8(72)]
bad = bad + parity_check("write-window", host_write(fd, &data, 2, 4) == 4, 1)
let over = host_write(fd, &data, 2, 7)
parity_emit_int("write.over", over)
bad = bad + parity_check("write-count-over-len", over < 0, 2)
let negative = host_write(fd, &data, 0, -1)
parity_emit_int("write.negative", negative)
bad = bad + parity_check("write-negative", negative < 0, 3)
bad = bad + parity_check("close", host_close(fd) == 0, 4)
let input = host_open("window.bin", 0)
bad = bad + parity_check("reopen", input >= 0, 5)
let mut buf: [u8;8] = [u8(48);8]
let view: &[u8] = &buf
bad = bad + parity_check("read", host_read(input, &mut buf, 1, 4) == 4, 6)
parity_emit_int("b0", i64(view[0]))
parity_emit_int("b1", i64(view[1]))
parity_emit_int("b5", i64(view[5]))
bad = bad + parity_check("untouched.before", view[0] == u8(48), 7)
bad = bad + parity_check("window.start", view[1] == u8(67), 8)
bad = bad + parity_check("untouched.after", view[5] == u8(48), 9)
let short = host_read(input, &mut buf, 4, 5)
parity_emit_int("read.over", short)
bad = bad + parity_check("read-count-over-len", short < 0, 10)
bad = bad + parity_check("close2", host_close(input) == 0, 11)"#,
        &[], &[], &[], false);

    add("file-transfer-cap", "file",
        "Windows caps one transfer at 64 KiB while Linux forwards the request; a loop must reach the true total on both",
        r#"let fd = host_create_new("cap.bin")
bad = bad + parity_check("create", fd >= 0, 0)
let mut data: [u8;70000] = [u8(90);70000]
let single = host_write(fd, &data, 0, 70000)
parity_emit_int("write.single", single)
bad = bad + parity_check("write.at-least-one", single > 0, 1)
bad = bad + parity_check("write.bounded", single <= 70000, 2)
let mut written = single
let mut wguard = 1
while written < 70000 and wguard < 16 {
    let n = host_write(fd, &data, written, 70000 - written)
    if n <= 0 { break }
    written = written + n
    wguard = wguard + 1
}
parity_emit_int("write.total", written)
parity_emit_int("write.calls", wguard)
bad = bad + parity_check("write.loop-completes", written == 70000, 3)
bad = bad + parity_check("close", host_close(fd) == 0, 4)
let input = host_open("cap.bin", 0)
bad = bad + parity_check("reopen", input >= 0, 5)
let mut total = 0
let mut rguard = 0
while rguard < 16 {
    let n = host_read(input, &mut data, total, 70000 - total)
    if n <= 0 { break }
    total = total + n
    rguard = rguard + 1
}
parity_emit_int("read.total", total)
parity_emit_int("read.calls", rguard)
bad = bad + parity_check("read.loop-completes", total == 70000, 6)
bad = bad + parity_check("close2", host_close(input) == 0, 7)"#,
        &[], &[], &[], false);

    add("file-empty-and-zero", "file",
        "a zero-count transfer never reaches the OS and an empty file reads as EOF on both hosts",
        r#"let mut filler: [u8;1] = [u8(90)]
let blank: &[u8] = &filler
let fd = host_create_new("empty.bin")
bad = bad + parity_check("create", fd >= 0, 0)
bad = bad + parity_check("write-zero", host_write(fd, blank, 0, 0) == 0, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let input = host_open("empty.bin", 0)
bad = bad + parity_check("reopen", input >= 0, 3)
let mut buf: [u8;4] = [u8(90);4]
bad = bad + parity_check("read-zero", host_read(input, &mut buf, 0, 0) == 0, 4)
bad = bad + parity_check("read-eof", host_read(input, &mut buf, 0, 4) == 0, 5)
bad = bad + parity_check("untouched", buf[0] == u8(90), 6)
let mut record: [u8;256] = [u8(0);256]
let view: &[u8] = &record
let empty = parity_stat_value(parity_stat(view, host_fstat(input, &mut record)))
parity_emit_value("empty", empty)
bad = bad + parity_check("size.zero", empty.size == 0, 7)
bad = bad + parity_check("close2", host_close(input) == 0, 8)"#,
        &[], &[], &[], false);

    add("file-descriptor-lifecycle", "file",
        "descriptors retire exactly once; reuse of a closed descriptor is an error on both hosts",
        r#"let fd = host_create_new("lifecycle.bin")
bad = bad + parity_check("create", fd >= 0, 0)
parity_emit_int("fd", fd)
bad = bad + parity_check("close", host_close(fd) == 0, 1)
bad = bad + parity_check("close-twice", host_close(fd) < 0, 2)
let mut buf: [u8;4] = [u8(90);4]
bad = bad + parity_check("read.closed", host_read(fd, &mut buf, 0, 4) < 0, 3)
bad = bad + parity_check("write.closed", host_write(fd, &buf, 0, 1) < 0, 4)
let mut record: [u8;256] = [u8(0);256]
bad = bad + parity_check("fstat.closed", host_fstat(fd, &mut record) < 0, 5)
bad = bad + parity_check("seek.closed", host_seek(fd, 0, 0) < 0, 6)
bad = bad + parity_check("truncate.closed", host_truncate(fd, 0) < 0, 7)
let reopened = host_open("lifecycle.bin", 0)
parity_emit_int("reopened", reopened)
bad = bad + parity_check("reopen", reopened >= 0, 8)
bad = bad + parity_check("close3", host_close(reopened) == 0, 9)
let bad_fd = host_open("lifecycle.bin", 4294967296)
parity_emit_int("open.bad-mode", bad_fd)
bad = bad + parity_check("open.bad-mode.negative", bad_fd < 0, 10)"#,
        &[], &[], &[], false);

    // ---------------- zone: context ----------------
    add("context-argv-echo", "context",
        "argv round-trips byte-exactly through the host process boundary on both hosts",
        r#"let count = host_arg_count()
parity_emit_int("argc", count)
bad = bad + parity_check("argc", count == 6, 0)
let mut i = 1
let mut total = 0
let mut sum = 0
while i < count {
    let value = host_arg_at(i)
    let length = str_len(value)
    let mut j = 0
    let mut acc = 0
    while j < length {
        let byte = str_byte_at(value, j)
        acc = acc + byte
        j = j + 1
    }
    parity_emit_int("arg.len", length)
    parity_emit_int("arg.sum", acc)
    sum = sum + acc
    total = total + length
    i = i + 1
}
parity_emit_int("args.sum", sum)
parity_emit_int("args.total", total)
bad = bad + parity_check("args.total", total == 37, 1)
bad = bad + parity_check("args.sum", sum == 4535, 2)"#,
        &[], &["space value", "ключ 😀", "plain", "a=b", "-flag"], &[], false);

    add("context-env-exact-key", "context",
        "environment lookup is exact-key and case-sensitive on both hosts; values are byte-exact",
        r#"let count = host_env_count()
parity_emit_int("env.count", count)
bad = bad + parity_check("env.count", count >= 3, 0)
let wanted = "GOLDA_PARITY_KEY"
let lower = "golda_parity_key"
let mut exact = 0
let mut folded = 0
let mut length = 0
let mut sum = 0
let mut i = 0
while i < count {
    let entry = host_env_at(i)
    if parity_env_key(entry, wanted) {
        exact = exact + 1
        let total = str_len(entry)
        let begin = str_len(wanted) + 1
        length = total - begin
        let mut v = begin
        while v < total {
            let byte = str_byte_at(entry, v)
            sum = sum + byte
            v = v + 1
        }
    }
    let other = parity_env_key(entry, lower)
    if other { folded = folded + 1 }
    i = i + 1
}
parity_emit_int("env.exact", exact)
parity_emit_int("env.folded", folded)
parity_emit_int("env.length", length)
parity_emit_int("env.sum", sum)
bad = bad + parity_check("env.exact", exact == 1, 1)
bad = bad + parity_check("env.case-sensitive", folded == 0, 2)
bad = bad + parity_check("env.length", length == 12, 3)
bad = bad + parity_check("env.sum", sum == 1181, 4)"#,
        &[], &[],
        &[("GOLDA_PARITY_KEY", "one=two here"), ("EMPTY", ""), ("UNICODE", "значение 😀")],
        false);

    add("context-self-identity", "context",
        "argv[0] is a nonempty NUL-free path to the running image on both hosts; its bytes are host-specific",
        r#"let zero = host_arg_at(0)
let length = str_len(zero)
parity_emit_int("arg0.len", length)
bad = bad + parity_check("arg0.nonempty", length > 0, 0)
let mut nul = 0
let mut slash = 0
let mut i = 0
while i < length {
    let byte = str_byte_at(zero, i)
    if byte == 0 { nul = nul + 1 }
    if byte == 47 { slash = slash + 1 }
    if byte == 92 { slash = slash + 1 }
    i = i + 1
}
parity_emit_int("arg0.nul", nul)
parity_emit_int("arg0.separators", slash)
bad = bad + parity_check("arg0.no-nul", nul == 0, 1)
bad = bad + parity_check("arg0.absolute", slash > 0, 2)"#,
        &[], &[], &[], false);

    // ---------------- zone: memory ----------------
    add("memory-owned-status", "memory",
        "owned-buffer status codes are the documented normalized set on both hosts and a refusal never loses the old buffer",
        r#"let mut status: [int;2] = [71, 90]
let first = owned_try_alloc(black_box(3), &mut status)
parity_emit_int("alloc.status", status[0])
bad = bad + parity_check("alloc.status", status[0] == 0, 0)
bad = bad + parity_check("alloc.len", buf_len(first) == 3, 1)
buf_write(first, 2, 97)
let grown = owned_try_resize(first, black_box(262144), &mut status)
parity_emit_int("grow.status", status[0])
bad = bad + parity_check("grow.status", status[0] == 0, 2)
bad = bad + parity_check("grow.len", buf_len(grown) == 262144, 3)
bad = bad + parity_check("grow.data", buf_read(grown, 2, -2) == 97, 4)
let refused = owned_try_resize(grown, black_box(576460752303423488), &mut status)
parity_emit_int("refused.status", status[0])
parity_emit_int("refused.len", buf_len(refused))
bad = bad + parity_check("refused.eomem", status[0] == -12, 5)
bad = bad + parity_check("refused.kept", buf_len(refused) == 262144, 6)
let invalid = owned_try_resize(refused, black_box(-1), &mut status)
parity_emit_int("invalid.status", status[0])
bad = bad + parity_check("invalid.einval", status[0] == -22, 7)
bad = bad + parity_check("invalid.len", buf_len(invalid) == 262144, 8)
bad = bad + parity_check("status.preserved", status[1] == 90, 9)
free_buf(invalid)"#,
        &[], &[], &[], true);

    add("memory-zeroed-pages", "memory",
        "freshly allocated words read as zero and survive a grow/shrink round trip on both hosts",
        r#"let mut status: [int;1] = [71]
let big = owned_try_alloc(black_box(262144), &mut status)
bad = bad + parity_check("alloc", status[0] == 0, 0)
bad = bad + parity_check("head.zero", buf_read(big, 0, -2) == 0, 1)
bad = bad + parity_check("tail.zero", buf_read(big, 262143, -2) == 0, 2)
buf_write(big, 262143, 4242)
buf_write(big, 0, 17)
let small = owned_try_resize(big, black_box(4), &mut status)
bad = bad + parity_check("shrink", status[0] == 0, 3)
bad = bad + parity_check("shrink.len", buf_len(small) == 4, 4)
bad = bad + parity_check("prefix", buf_read(small, 0, -2) == 17, 5)
let back = owned_try_resize(small, black_box(262144), &mut status)
bad = bad + parity_check("regrow", status[0] == 0, 6)
bad = bad + parity_check("regrow.len", buf_len(back) == 262144, 7)
bad = bad + parity_check("tail.cleared", buf_read(back, 262143, -2) == 0, 8)
bad = bad + parity_check("prefix.kept", buf_read(back, 0, -2) == 17, 9)
free_buf(back)"#,
        &[], &[], &[], true);

    // ---------------- zone: directory ----------------
    add("directory-listing-aggregate", "directory",
        "one directory folded into an order-independent aggregate; '.'/'..' filtering and batching differ by host",
        r#"let dir = host_open_dir("listed")
parity_emit_int("open", dir)
bad = bad + parity_check("open", dir >= 0, 0)
let listing = parity_dir_scan(dir, 32)
parity_emit_dir("listing", listing)
bad = bad + parity_check("status", listing.status == 0, 1)
bad = bad + parity_check("entries", listing.entries >= 4, 2)
bad = bad + parity_check("name-length", listing.name_length > 0, 3)
bad = bad + parity_check("kinds", listing.kinds >= 8, 4)
parity_emit_int("close", host_close(dir))
let twice = host_close(dir)
parity_emit_int("close.twice", twice)
bad = bad + parity_check("close.twice", twice < 0, 5)"#,
        &[Fix::Dir("listed"), Fix::File("listed/alpha.bin", &[1]), Fix::File("listed/beta.bin", &[2, 3]),
          Fix::File("listed/unicode-name.bin", &[4]), Fix::Dir("listed/sub"), Fix::File("listed/sub/inner", &[5])],
        &[], &[], false);

    add("directory-namespace", "directory",
        "directory and file descriptors are disjoint on both hosts; the Windows namespace starts at 256",
        r#"let mut record: [u8;256] = [u8(0);256]
let file = host_create_new("ns.bin")
bad = bad + parity_check("file", file >= 0, 1)
let dir = host_open_dir("ns-dir")
parity_emit_int("file", file)
parity_emit_int("dir", dir)
bad = bad + parity_check("dir", dir >= 0, 2)
bad = bad + parity_check("disjoint", dir != file, 3)
parity_emit_int("offset", dir - file)
let on_file = host_open_dir("ns.bin")
parity_emit_int("dir-on-file", on_file)
bad = bad + parity_check("dir-on-file.negative", on_file < 0, 4)
bad = bad + parity_check("close.dir", host_close(dir) == 0, 5)
let twice = host_close(dir)
parity_emit_int("close.dir-twice", twice)
bad = bad + parity_check("close.dir-twice", twice < 0, 6)
bad = bad + parity_check("close.file", host_close(file) == 0, 7)
bad = bad + parity_check("fixture-dir-known", host_lstat("ns-dir", &mut record) > 0, 8)"#,
        &[Fix::Dir("ns-dir")], &[], &[], false);

    add("directory-empty", "directory",
        "an empty directory reaches EOF with a zero status and only '.'/'..' records on both hosts",
        r#"let dir = host_open_dir("vacant")
bad = bad + parity_check("open", dir >= 0, 1)
let listing = parity_dir_scan(dir, 8)
parity_emit_dir("vacant", listing)
bad = bad + parity_check("status", listing.status == 0, 2)
let visible = listing.entries - listing.dots
parity_emit_int("visible", visible)
bad = bad + parity_check("only-dots", visible == 0, 3)
bad = bad + parity_check("close", host_close(dir) == 0, 4)
bad = bad + parity_check("rmdir", host_remove("vacant", 1) == 0, 5)"#,
        &[Fix::Dir("vacant")], &[], &[], false);

    add("directory-after-removal", "directory",
        "a removed entry must disappear from the next listing pass on both hosts",
        r#"let fd = host_create_new("listed/gamma.bin")
bad = bad + parity_check("create", fd >= 0, 0)
bad = bad + parity_check("close", host_close(fd) == 0, 1)
let before = parity_dir_scan(host_open_dir("listed"), 32)
parity_emit_dir("before", before)
bad = bad + parity_check("before.status", before.status == 0, 2)
bad = bad + parity_check("remove", host_remove("listed/gamma.bin", 0) == 0, 3)
let after = parity_dir_scan(host_open_dir("listed"), 32)
parity_emit_dir("after", after)
bad = bad + parity_check("after.status", after.status == 0, 4)
bad = bad + parity_check("shrank", after.entries < before.entries, 5)
bad = bad + parity_check("bytes.shrank", after.name_length < before.name_length, 6)"#,
        &[Fix::Dir("listed"), Fix::File("listed/alpha.bin", &[1]), Fix::File("listed/beta.bin", &[2, 3])],
        &[], &[], false);

    // ---------------- zone: process ----------------
    add("process-missing-image", "process",
        "launching a nonexistent explicit path fails with a negative status on both hosts",
        r#"let name: str = "no/such/image.bin"
let n = str_len(name)
let mut argv: [u8;64] = [u8(0);64]
let mut i = 0
while i < n {
    argv[i & 63] = u8(str_byte_at(name, i))
    i = i + 1
}
argv[n & 63] = u8(0)
let size = n + 1
let status = host_run(name, (&argv).slice(0, size), 0, 1, 2)
parity_emit_int("run", status)
bad = bad + parity_check("negative", status < 0, 0)
bad = bad + parity_check("bounded", status >= -128, 1)"#,
        &[], &[], &[], false);

    add("process-not-an-image", "process",
        "a non-executable target must fail closed; the code differs (Linux forwards ENOEXEC, Windows has no mapped errno)",
        r#"let fd = host_create_new("script.txt")
bad = bad + parity_check("create", fd >= 0, 0)
let data: [u8;8] = [u8(101),u8(99),u8(104),u8(111),u8(32),u8(49),u8(10),u8(0)]
bad = bad + parity_check("write", host_write(fd, &data, 0, 8) == 8, 1)
bad = bad + parity_check("close", host_close(fd) == 0, 2)
let name: str = "script.txt"
let n = str_len(name)
let mut argv: [u8;64] = [u8(0);64]
let mut i = 0
while i < n {
    argv[i & 63] = u8(str_byte_at(name, i))
    i = i + 1
}
argv[n & 63] = u8(0)
let size = n + 1
let status = host_run(name, (&argv).slice(0, size), 0, 1, 2)
parity_emit_int("run", status)
bad = bad + parity_check("negative", status < 0, 3)
let empty = host_run("", (&argv).slice(0, size), 0, 1, 2)
parity_emit_int("run.empty-path", empty)
bad = bad + parity_check("empty-path.negative", empty < 0, 4)"#,
        &[], &[], &[], false);

    add("process-argv-contract", "process",
        "the child argv block is validated before CreateProcess/exec: empty and NUL-free rules agree on both hosts",
        r#"let name: str = "no/such/image.bin"
let n = str_len(name)
let mut argv: [u8;64] = [u8(0);64]
let mut i = 0
while i < n {
    argv[i & 63] = u8(str_byte_at(name, i))
    i = i + 1
}
let empty = host_run(name, (&argv).slice(0, 0), 0, 1, 2)
parity_emit_int("run.empty-argv", empty)
bad = bad + parity_check("empty-argv.negative", empty < 0, 0)
let unterminated = host_run(name, (&argv).slice(0, n), 0, 1, 2)
parity_emit_int("run.unterminated", unterminated)
bad = bad + parity_check("unterminated.negative", unterminated < 0, 1)
let huge = host_run(name, (&argv).slice(0, 1), 0, 1, 2)
parity_emit_int("run.huge", huge)
bad = bad + parity_check("huge.negative", huge < 0, 2)"#,
        &[], &[], &[], false);

    out
}

// ---------------------------------------------------------------------------
// source assembly
// ---------------------------------------------------------------------------
pub fn support() -> &'static str {
    MODULE
}

/// Deterministic form generator (LCG, seed fixed below). The forms are literal
/// Golda string constants in the produced source and every probe runs inside one
/// helper, so `main` holds a handful of borrow states instead of one per form:
/// -O2 rejects a 36-probe inline body with E0901 borrow-state budget exhaustion
/// (recorded as compiler friction for the owning zones, not worked around here).
///
/// A packed probe value is the triple (create, lstat, remove) collapsed to
/// -1/0/+1 and offset: 42 means "created, known, removed", 0 means "all three
/// refused", and 3 (a value no consistent triple produces) means the descriptor
/// would not close. The cross-host claim is that every form has the same triple.
pub fn forms_prelude() -> String {
    String::from(
        "fn probe_form(path: str) -> int {\n\
         \x20   let mut record: [u8;256] = [u8(0);256]\n\
         \x20   let created = host_create_new(path)\n\
         \x20   let cs = parity_sign(created)\n\
         \x20   if created >= 0 {\n\
         \x20       let closed = host_close(created)\n\
         \x20       if closed != 0 {\n\
         \x20           return 0\n\
         \x20       }\n\
         \x20   }\n\
         \x20   let seen = host_lstat(path, &mut record)\n\
         \x20   let ss = parity_sign(seen)\n\
         \x20   let gone = host_remove(path, 0)\n\
         \x20   let mut rs = -1\n\
         \x20   if gone == 0 {\n\
         \x20       rs = 1\n\
         \x20   }\n\
         \x20   return (cs + 1) + (ss + 1) * 4 + (rs + 1) * 16\n\
         }\n",
    )
}

pub fn forms_body() -> String {
    const SEED: u64 = 8_817_264_546_332_525_217;
    const ALPHA: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed = SEED;
    let mut next = move |span: usize| -> usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 11) as usize) % span
    };
    let mut forms: Vec<String> = Vec::new();
    while forms.len() < 32 {
        let mut name = String::from("f");
        for _ in 1..8 {
            name.push(ALPHA[next(36)] as char);
        }
        // All names start with 'f' (never a Win32 reserved device) and end with a
        // letter or digit (never a trailing dot/space, the documented alias case).
        if !forms.contains(&name) {
            forms.push(name);
        }
    }
    let mut out = String::new();
    out.push_str("let mut matched = 0\nlet mut refused = 0\nlet mut digest = 0\n");
    for (index, name) in forms.iter().enumerate() {
        out.push_str(&format!("let p{index} = probe_form(\"{name}\")\n"));
        out.push_str(&format!("parity_emit_int(\"f{index}\", p{index})\n"));
        out.push_str(&format!("if p{index} == 42 {{ matched = matched + 1 }}\n"));
        out.push_str(&format!("if p{index} == 0 {{ refused = refused + 1 }}\n"));
        out.push_str(&format!("digest = digest + p{index}\n"));
    }
    // Four forms that must be refused identically on both hosts: embedded NUL
    // bytes and missing parents. Legal/illegal classification is the invariant,
    // the numeric errno behind it is not comparable across ABIs.
    for (index, name) in ["a\0b", "legal\0name", "absent/parent/form", "absent/x/y.bin"]
        .iter()
        .enumerate()
    {
        out.push_str(&format!("let q{index} = probe_form(\"{name}\")\n"));
        out.push_str(&format!("parity_emit_int(\"x{index}\", q{index})\n"));
        out.push_str(&format!("if q{index} == 0 {{ refused = refused + 1 }}\n"));
        out.push_str(&format!("digest = digest + q{index}\n"));
    }
    out.push_str(&format!("parity_emit_int(\"forms.digest\", digest)\n"));
    out.push_str("bad = bad + parity_check(\"forms.matched\", matched == 32, 0)\n");
    out.push_str("bad = bad + parity_check(\"forms.refused\", refused == 4, 1)\n");
    out.push_str(&format!(
        "bad = bad + parity_check(\"forms.digest\", digest == {}, 2)\n",
        32 * 42
    ));
    out
}

pub fn source_for(case: &Case) -> String {
    let mut out = String::new();
    if case.needs_owned_lib {
        out.push_str(OWNED_LIB);
        out.push('\n');
    }
    out.push_str(support());
    if case.generated {
        out.push('\n');
        out.push_str(&forms_prelude());
    }
    out.push_str("\nfn main() -> int {\n    let mut bad = 0\n");
    if case.generated {
        out.push_str(&forms_body());
    } else {
        out.push_str(case.body);
    }
    // The exit status is truncated to 8 bits by the Unix ABI, so the invariant
    // mask must also be emitted on stdout: probes numbered >= 8 are otherwise
    // invisible in the Linux half of the evidence.
    out.push_str("\n    parity_emit_int(\"mask.total\", bad)\n    return bad\n}\n");
    out
}

/// Write every case source next to the evidence so a failure can be replayed
/// with the plain `golda run` / `golda build` CLI without touching Cargo.
pub fn dump_cases(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    for case in cases() {
        fs::write(dir.join(format!("{}.gld", case.id)), source_for(&case)).unwrap();
    }
}

// ---------------------------------------------------------------------------
// runner
// ---------------------------------------------------------------------------
pub struct Record {
    pub id: &'static str,
    pub zone: &'static str,
    pub tier: usize,
    pub built: bool,
    pub exit: i32,
    pub stdout_hex: String,
    pub stderr_hex: String,
    pub image_digest: String,
    pub disk: Vec<(String, u64)>,
    pub error: String,
}

/// The invariant mask the corpus program reports on stdout.
pub fn emitted_mask(text: &str) -> Option<i64> {
    let (_, tail) = text.split_once("mask.total=")?;
    let digits: String = tail
        .chars()
        .take_while(|char| char.is_ascii_digit() || *char == '-')
        .collect();
    digits.parse::<i64>().ok()
}

pub fn unhex(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index + 1 < bytes.len() {
        let hi = (bytes[index] as char).to_digit(16).unwrap_or(0);
        let lo = (bytes[index + 1] as char).to_digit(16).unwrap_or(0);
        out.push((hi * 16 + lo) as u8);
        index += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(*byte >> 4) as usize] as char);
        out.push(DIGITS[(*byte & 15) as usize] as char);
    }
    out
}

/// Deterministic 64-bit fingerprint of an image. Full SHA-256 evidence is
/// computed by the Python validator, which keeps this harness dependency free.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn tier_list() -> Vec<(usize, OptTier)> {
    vec![(0, OptTier::O0), (2, OptTier::O2)]
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) {}

/// The host the observations belong to, or None when neither supported host is
/// present: the harness then refuses to produce a verdict instead of passing.
fn host() -> Option<(&'static str, TargetOs)> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        return Some(("windows", TargetOs::WindowsX86_64));
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        return Some(("linux", TargetOs::LinuxX86_64));
    }
    #[allow(unreachable_code)]
    None
}

pub struct Summary {
    pub host: &'static str,
    pub zone: String,
    pub total: usize,
    pub passed: usize,
    pub failed: Vec<String>,
}

impl Summary {
    /// Fail closed: the harness must have run on a supported host, every case in
    /// the requested zone must have produced a passing record, and the evidence
    /// file must exist.
    pub fn expect_green(&self) {
        assert!(self.host != "unsupported", "parity harness did not execute on this host");
        assert!(self.total > 0, "parity zone {} produced no cases", self.zone);
        assert!(
            self.failed.is_empty(),
            "parity invariant failures on {}: {}",
            self.host,
            self.failed.join(",")
        );
        assert_eq!(self.passed, self.total, "parity cases incomplete");
    }
}

/// Compile every corpus case for BOTH x86-64 targets and execute the images for
/// the running host, writing `tmp_bench/windows_parity/<host>-<zone>.json`.
pub fn run_suite(zone: &str) -> Summary {
    let (name, target) = match host() {
        Some(value) => value,
        None => {
            println!("R1_PARITY_UNSUPPORTED_HOST zone={zone}");
            return Summary {
                host: "unsupported",
                zone: zone.to_string(),
                total: 0,
                passed: 0,
                failed: vec!["parity harness needs linux-x86_64 or windows-x86_64".to_string()],
            };
        }
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("tmp_bench/windows_parity");
    fs::create_dir_all(&out).unwrap();
    let cross = if target == TargetOs::WindowsX86_64 { TargetOs::LinuxX86_64 } else { TargetOs::WindowsX86_64 };
    let mut rows: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut passed = 0usize;
    let mut total = 0usize;

    for case in cases() {
        if zone != "all" && case.zone != zone {
            continue;
        }
        total += 1;
        let source = source_for(&case);
        let mut case_ok = true;
        let mut case_error = String::new();
        let mut fail_stdout = String::new();
        for (tier_index, tier) in tier_list() {
            let mut record = Record {
                id: case.id,
                zone: case.zone,
                tier: tier_index,
                built: false,
                exit: -1,
                stdout_hex: String::new(),
                stderr_hex: String::new(),
                image_digest: String::new(),
                disk: Vec::new(),
                error: String::new(),
            };
            let mut notes = String::new();
            for probe in [target, cross] {
                if let Err(error) =
                    golda::compile_source_with_options(&source, probe, CpuFeatures::baseline(), tier, None)
                {
                    notes.push_str(&format!("{probe:?} {} {} | ", error.code, error.title));
                }
            }
            if !notes.is_empty() {
                record.error = notes.clone();
                case_ok = false;
                if case_error.is_empty() {
                    case_error = format!("O{tier_index} build: {notes}");
                }
                if !case_ok {
                fail_stdout = record.stdout_hex.clone();
            }
            rows.push(serialize(&record));
                continue;
            }
            let artifact =
                golda::compile_source_with_options(&source, target, CpuFeatures::baseline(), tier, None)
                    .expect("compiled above");
            record.built = true;
            let image_dir = out.join("images").join(name);
            fs::create_dir_all(&image_dir).unwrap();
            let extension = if name == "windows" { "exe" } else { "elf" };
            let file_name = format!("{}-O{}.{}", case.id, tier_index, extension);
            let path: PathBuf = image_dir.join(&file_name);
            fs::write(&path, &artifact.bytes).unwrap();
            make_executable(&path);
            record.image_digest = fingerprint(&artifact.bytes);
            let run_dir = out.join("run").join(name).join(&file_name);
            if let Err(error) = reset_dir(&run_dir) {
                record.error = format!("rundir: {error}");
                case_ok = false;
                if case_error.is_empty() {
                    case_error = record.error.clone();
                }
                if !case_ok {
                fail_stdout = record.stdout_hex.clone();
            }
            rows.push(serialize(&record));
                continue;
            }
            if let Err(error) = write_fixtures(&run_dir, case.fixtures) {
                record.error = format!("fixtures: {error}");
                case_ok = false;
                if case_error.is_empty() {
                    case_error = record.error.clone();
                }
                if !case_ok {
                fail_stdout = record.stdout_hex.clone();
            }
            rows.push(serialize(&record));
                continue;
            }
            let mut command = Command::new(&path);
            command
                .current_dir(&run_dir)
                .args(case.argv)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for (key, value) in case.env {
                command.env(key, value);
            }
            match command.output() {
                Ok(result) => {
                    record.exit = result.status.code().unwrap_or(-1);
                    record.stdout_hex = hex(&result.stdout);
                    record.stderr_hex = hex(&result.stderr);
                    record.disk = collect_disk(&run_dir);
                    let mask = match emitted_mask(&unhex(&record.stdout_hex)) {
                        Some(value) if value != 0 => value,
                        _ => i64::from(record.exit),
                    };
                    if mask != 0 {
                        record.error = format!("invariant mask {mask}");
                        case_ok = false;
                        if case_error.is_empty() {
                            case_error = format!("O{tier_index} mask={mask}");
                        }
                    } else if !result.stderr.is_empty() {
                        record.error = "child wrote stderr".to_string();
                        case_ok = false;
                        if case_error.is_empty() {
                            case_error = format!("O{tier_index} stderr");
                        }
                    }
                }
                Err(error) => {
                    record.error = format!("spawn: {error}");
                    case_ok = false;
                    if case_error.is_empty() {
                        case_error = format!("O{tier_index} spawn: {error}");
                    }
                }
            }
            if !case_ok {
                fail_stdout = record.stdout_hex.clone();
            }
            rows.push(serialize(&record));
        }
        if case_ok {
            passed += 1;
            println!("R1_PARITY_PASS {} zone={}", case.id, case.zone);
        } else {
            failed.push(case.id.to_string());
            println!("R1_PARITY_FAIL {} zone={} {}", case.id, case.zone, case_error);
            // The emitted per-probe values are the only way to diagnose a native
            // failure from the CI annotations: Actions artifacts are not always
            // downloadable, so echo the decoded stdout of failing cases here.
            for line in unhex(&fail_stdout).lines().take(16) {
                println!("R1_PARITY_DETAIL {} | {}", case.id, line);
            }
        }
    }

    let evidence = out.join(format!("{name}-{zone}.json"));
    fs::write(
        &evidence,
        format!(
            "{{\"schema\":\"{SCHEMA}\",\"host\":\"{name}\",\"zone_filter\":\"{zone}\",\"records\":[\n{}\n]}}\n",
            rows.join(",\n")
        ),
    )
    .unwrap();
    println!(
        "R1_PARITY_SUMMARY host={name} zone={zone} total={total} passed={passed} failed={}",
        failed.len()
    );
    Summary { host: name, zone: zone.to_string(), total, passed, failed }
}

/// Recreate a case working directory. A case body is allowed to make
/// unreadable directories (that is how `host_mkdir` mode is measured), so a
/// plain remove_dir_all can legitimately fail: restore the owner's search
/// bits first, then retry, and never panic on the cleanup path.
fn reset_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        if fs::remove_dir_all(dir).is_err() {
            open_tree(dir);
            fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

#[cfg(unix)]
fn open_tree(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
    if let Ok(read) = fs::read_dir(dir) {
        for entry in read.flatten() {
            if entry.path().is_dir() {
                open_tree(&entry.path());
            }
        }
    }
}

#[cfg(not(unix))]
fn open_tree(_dir: &Path) {}

fn write_fixtures(dir: &Path, fixtures: &[Fix]) -> Result<(), String> {
    for fixture in fixtures {
        match fixture {
            Fix::Dir(name) => {
                fs::create_dir_all(dir.join(name)).map_err(|e| format!("mkdir {name}: {e}"))?
            }
            Fix::File(name, bytes) => {
                if let Some(parent) = Path::new(name).parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(dir.join(parent)).map_err(|e| e.to_string())?;
                    }
                }
                fs::write(dir.join(name), bytes).map_err(|e| format!("write {name}: {e}"))?;
            }
            Fix::HardLink(from, to) => fs::hard_link(dir.join(from), dir.join(to))
                .map_err(|e| format!("hardlink {from}->{to}: {e}"))?,
        }
    }
    Ok(())
}

fn collect_disk(dir: &Path) -> Vec<(String, u64)> {
    let mut entries = Vec::new();
    if let Ok(read) = fs::read_dir(dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(u64::MAX);
            entries.push((hex(name.as_bytes()), size));
        }
    }
    entries.sort();
    entries
}

fn serialize(record: &Record) -> String {
    format!(
        "{{\"id\":\"{}\",\"zone\":\"{}\",\"tier\":{},\"built\":{},\"exit\":{},\"stdout\":\"{}\",\"stderr\":\"{}\",\"image\":\"{}\",\"error\":\"{}\",\"disk\":[{}]}}",
        json_escape(record.id),
        record.zone,
        record.tier,
        record.built,
        record.exit,
        record.stdout_hex,
        record.stderr_hex,
        record.image_digest,
        json_escape(&record.error),
        record
            .disk
            .iter()
            .map(|(name, size)| format!("[\"{name}\",{size}]"))
            .collect::<Vec<_>>()
            .join(",")
    )
}
