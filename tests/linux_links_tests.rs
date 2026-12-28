#![forbid(unsafe_code)]
//! Typed filesystem link operations: readlink/symlink/link and their *at
//! forms (`std.os.readlink_bytes`, `readlinkat_bytes`, `symlink_bytes`,
//! `symlinkat_bytes`, `link_bytes`, `linkat_bytes`).
//!
//! Coverage: target gate (Linux x86-64 only), source-level type/arity
//! rejection, raw-SIR intrinsic contracts (arity, types, target, lifetime),
//! native O0-O3 roundtrips on real files (symlinks, hard links, relative
//! targets, dirfd scoping, non-UTF-8 names, buffer boundaries, error codes,
//! cleanup) and injected EINTR policy (readlinkat retries; symlinkat and
//! linkat never retry).

use golda::ast::{OptTier, TargetOs};

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

/// Byte-path literal helper: every fixture name is emitted as `u8(n),...`.
fn literal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("u8({b})")).collect::<Vec<_>>().join(",")
}

#[test]
fn link_operations_are_linux_x86_64_only() {
    // Each wrapper carries both the facade guard and the Linux host intrinsic
    // gate, so every non-Linux-x86-64 target fails with E0902.
    for expression in [
        "std.os.readlink_bytes(&p,&mut out)",
        "std.os.readlinkat_bytes(DirFd::Cwd,&p,&mut out)",
        "std.os.symlink_bytes(&p,&p)",
        "std.os.symlinkat_bytes(&p,DirFd::Cwd,&p)",
        "std.os.link_bytes(&p,&p)",
        "std.os.linkat_bytes(DirFd::Cwd,&p,DirFd::Cwd,&p,LinkFollow::NoFollow)",
    ] {
        let source = format!(
            "fn main()->int {{ let p:[u8;1]=[u8(65)]\nlet mut out:[u8;4]=[u8(0);4]\nlet result={expression}\nreturn 0 }}");
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{expression}: {e:?}"));
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = compile(&source, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted {expression}"));
            assert_eq!(error.code, "E0902", "{target:?} {expression}: {error:?}");
        }
    }
}

#[test]
fn link_wrappers_reject_wrong_source_types_and_arity() {
    // Wrong argument types and wrong arity are rejected by parse_std_call
    // against the gld facade signatures (E0113), before any code is emitted.
    // Type mismatches surface as E0100 while the argument is typed, arity
    // slips as E0113 from parse_std_call, and a bare enum variant is E0012.
    for (expression, needle) in [
        ("std.os.readlink_bytes(p,&mut out)", "E0100"),
        ("std.os.readlink_bytes(&p,out)", "E0100"),
        ("std.os.readlink_bytes(&p)", "E0113"),
        ("std.os.readlinkat_bytes(0,&p,&mut out)", "E0100"),
        ("std.os.readlinkat_bytes(DirFd::Cwd,&p,out)", "E0100"),
        ("std.os.symlink_bytes(&p,&p,&p)", "E0113"),
        ("std.os.symlinkat_bytes(&p,Cwd,&p)", "E0012"),
        ("std.os.link_bytes(&p,&p,&p)", "E0113"),
        ("std.os.linkat_bytes(DirFd::Cwd,&p,DirFd::Cwd,&p)", "E0113"),
        ("std.os.linkat_bytes(DirFd::Cwd,&p,DirFd::Cwd,&p,0)", "E0100"),
    ] {
        let source = format!(
            "fn main()->int {{ let p:[u8;1]=[u8(65)]\nlet mut out:[u8;4]=[u8(0);4]\nlet result={expression}\nreturn 0 }}");
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_link_operations_and_types() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in [
        "readlink_bytes", "readlinkat_bytes", "symlink_bytes",
        "symlinkat_bytes", "link_bytes", "linkat_bytes",
    ] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}");
        // The contract document is regression-tested by
        // tests/linux_safe_wrapper_tests.rs for every exported function.
    }
    for name in ["DirFd", "LinkFollow"] {
        assert!(os.exported_types.contains(&name), "missing std.os type {name}");
    }
    // Link-related UAPI constants stay exported for callers that need the
    // raw values behind the typed enums.
    for name in ["AT_FDCWD", "AT_SYMLINK_FOLLOW", "AT_SYMLINK_NOFOLLOW"] {
        assert!(os.exported_consts.contains(&name), "missing std.os.{name}");
    }
}

/// Raw-SIR negative tests: the intrinsic contracts are enforced by
/// verify_program (E0901) and the target gate by verify_target (E0902).
mod raw_sir {
    use golda::{ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn};

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn e(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
    fn bind(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }
    fn ret() -> SirStmt { SirStmt::Return(Some(i(0))) }
    fn str() -> SirExpr { SirExpr::StrId(0) }
    fn u8_slice() -> Type {
        Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
    }

    fn p(types: Vec<Type>, body: Vec<SirStmt>) -> CompiledProgram {
        let locals = types.into_iter().enumerate().map(|(slot, ty)| {
            let size = ty.byte_size(&[]);
            LocalSlot { name: format!("v{slot}"), ty, qword_count: size.div_ceil(8).max(1) }
        }).collect();
        CompiledProgram {
            funcs: vec![SirFunc {
                name: "main".into(), params: vec![], ret_ty: Type::int(),
                is_pure: false, is_async: false, locals, body, span: Span::new(0, 0),
            }],
            strings: vec!["path".into()], structs: vec![], enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostReadlink, vec![i(0)]),
            (StdFn::HostReadlink, vec![str(), i(0), i(0), i(0)]),
            (StdFn::HostSymlink, vec![str(), str()]),
            (StdFn::HostLinkat, vec![str(), str(), i(0), i(0)]),
            (StdFn::HostLinkat, vec![str(), str(), i(0), i(0), i(0), i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn argument_types_are_checked() {
        // readlink wants (str, &mut [u8], int): an int buffer is rejected.
        let program = p(vec![], vec![e(c(StdFn::HostReadlink, vec![str(), i(0), i(-100)])), ret()]);
        let error = verify_program(&program).expect_err("int buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // symlink wants (str target, str linkpath, int dirfd).
        let program = p(vec![], vec![e(c(StdFn::HostSymlink, vec![i(0), str(), i(-100)])), ret()]);
        let error = verify_program(&program).expect_err("int as str accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        // linkat wants exactly (str, str, int, int, int).
        let program = p(vec![], vec![e(c(StdFn::HostLinkat, vec![str(), str(), str(), i(0), i(0)])), ret()]);
        let error = verify_program(&program).expect_err("str dirfd accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // The slice arrives as a caller parameter, so the verified program is
        // structurally valid and only the target gate can reject it.
        let mut program = p(vec![u8_slice()], vec![
            e(c(StdFn::HostReadlink, vec![str(), v(0), i(-100)])), ret()]);
        program.funcs[0].params.push(("s".into(), u8_slice(), 0));
        verify_program(&program).expect("linux program must verify");
        verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64] {
            let error = verify_target(&program, target).expect_err("non-linux host accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
        // AArch64/RISC-V64 stay experimental: the link intrinsics are
        // Linux x86-64 only and rejected through the same gate.
        for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = verify_target(&program, target).expect_err("experimental abi accepted");
            assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
        }
    }

    #[test]
    fn writing_through_a_freed_owner_is_a_lifetime_error() {
        fn slice() -> Type {
            Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable: true }
        }
        fn view(slot: usize) -> SirExpr { c(StdFn::SliceFromBuf, vec![v(slot), i(8)]) }
        fn alloc() -> SirExpr { c(StdFn::AllocBuf, vec![i(8)]) }
        fn free(slot: usize) -> SirStmt { e(c(StdFn::FreeBuf, vec![v(slot)])) }
        let mut program = p(vec![Type::OwnedBuf, slice()], vec![
            bind(0, alloc()),
            bind(1, view(0)),
            free(0),
            e(c(StdFn::HostReadlink, vec![str(), v(1), i(-100)])),
            ret(),
        ]);
        let error = verify_program(&program).expect_err("freed buffer accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
        assert!(error.title.contains("lifetime") || error.title.contains("ownership"), "{error:?}");
        // The same owner feeds symlink's str slot: the call must not verify.
        program.funcs[0].body[3] = e(c(StdFn::HostSymlink, vec![v(1), str(), i(-100)]));
        let error = verify_program(&program).expect_err("freed path accepted");
        assert_eq!(error.code, "E0901", "{error:?}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::{compile, literal, TIERS};
    use golda::ast::{OptTier, TargetOs};
    use std::{
        ffi::OsStr,
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "golda-links-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        root
    }

    fn run(source: &str, tier: OptTier, root: &std::path::Path) {
        let artifact = compile(source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
        assert_eq!(
            output.status.code(), Some(0),
            "{tier:?}: exit={:?} stdout={:?} stderr={:?}",
            output.status.code(), output.stdout, output.stderr);
    }

    /// symlink + readlink roundtrip: exact reads, readlink error codes,
    /// path validation (NUL/overlong/empty), read-through, cleanup.
    #[test]
    fn symlink_and_readlink_roundtrip_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("slink-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let tgt: [u8;4] = [{file}]
    let missing: [u8;7] = [{missing}]
    let bad1: [u8;4] = [{bad1}]
    let mut out: [u8;64] = [u8(0);64]
    // 1. symlink with a relative target + exact readlink
    match std.os.symlink_bytes(&tgt, &link) {{ Err(e) => return 10 + (-e), Ok(_) => {{}} }}
    match std.os.readlink_bytes(&link, &mut out) {{
        Err(e) => return 20 + (-e),
        Ok(n) => {{ if n != 4 {{ return 21 }} }},
    }}
    for i in 0..4 {{ if out[i] != tgt[i] {{ return 22 }} }}
    // 2. readlink on a regular file and a missing path
    match std.os.readlink_bytes(&file, &mut out) {{ Err(e) => {{ if e != -22 {{ return 23 }} }}, Ok(_) => return 24 }}
    match std.os.readlink_bytes(&missing, &mut out) {{ Err(e) => {{ if e != -2 {{ return 25 }} }}, Ok(_) => return 26 }}
    // 3. interior NUL and empty paths are rejected before/without effect
    let invalid: [u8;3] = [u8(65), u8(0), u8(66)]
    match std.os.readlink_bytes(&invalid, &mut out) {{ Err(e) => {{ if e != -22 {{ return 30 }} }}, Ok(_) => return 31 }}
    match std.os.symlink_bytes(&invalid, &bad1) {{ Err(e) => {{ if e != -22 {{ return 32 }} }}, Ok(_) => return 33 }}
    let base: [u8;4] = [u8(65), u8(65), u8(65), u8(65)]
    let view: &[u8] = &base
    let empt: &[u8] = view.slice(0, 0)
    match std.os.readlink_bytes(empt, &mut out) {{ Err(e) => {{ if e != -2 {{ return 34 }} }}, Ok(_) => return 35 }}
    match std.os.symlink_bytes(empt, &bad1) {{ Err(e) => {{ if e != -2 {{ return 36 }} }}, Ok(_) => return 37 }}
    // 4. overlong paths (4096 > PATH_MAX-1 rejected for each op)
    let long: [u8;4096] = [u8(65);4096]
    match std.os.readlink_bytes(&long, &mut out) {{ Err(e) => {{ if e != -36 {{ return 40 }} }}, Ok(_) => return 41 }}
    match std.os.symlink_bytes(&long, &bad1) {{ Err(e) => {{ if e != -36 {{ return 42 }} }}, Ok(_) => return 43 }}
    match std.os.symlink_bytes(&tgt, &long) {{ Err(e) => {{ if e != -36 {{ return 44 }} }}, Ok(_) => return 45 }}
    // 5. read through the symlink resolves to the target content
    let fd = std.os.open_bytes(&link, OpenMode::ReadOnly).unwrap_or(-1)
    if fd < 0 {{ return 50 }}
    let mut data: [u8;7] = [u8(0);7]
    match std.os.read_some(fd, &mut data, 0, 7) {{ Err(e) => return 51 + (-e), Ok(n) => {{ if n != 7 {{ return 52 }} }} }}
    if std.os.close(fd).unwrap_or(-1) != 0 {{ return 53 }}
    let expect: [u8;7] = [{payload}]
    for i in 0..7 {{ if data[i] != expect[i] {{ return 54 }} }}
    // 6. cleanup: symlinks unlink like regular files
    match std.os.unlink_bytes(&link) {{ Err(e) => return 60 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 61 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                missing = literal(b"missing"),
                bad1 = literal(b"bad1"),
                payload = literal(b"payload"),
            );
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// hard link roundtrip: shared inode/nlink, link errors, cleanup.
    #[test]
    fn hardlink_roundtrip_all_tiers() {
        let non_utf8 = OsStr::from_bytes(b"file-\xff");
        for tier in TIERS {
            let root = temp_root(&format!("hard-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            std::fs::write(root.join(non_utf8), b"non-utf8").unwrap();
            std::fs::create_dir(root.join("dir")).unwrap();
            std::fs::write(root.join("dir").join("inner"), b"inner").unwrap();
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let hard: [u8;4] = [{hard}]
    let tgt: [u8;4] = [{tgt}]
    let missing: [u8;7] = [{missing}]
    let dirp: [u8;3] = [{dirp}]
    let dirdst: [u8;4] = [{dirdst}]
    let dirinner: [u8;9] = [{dirinner}]
    let nonu: [u8;6] = [{nonu}]
    let nonhard: [u8;7] = [{nonhard}]
    let mut r1: [u8;144] = [u8(0);144]
    let mut r2: [u8;144] = [u8(0);144]
    // 1. symlink + hard link: shared inode bytes and nlink == 2
    match std.os.symlink_bytes(&tgt, &link) {{ Err(e) => return 10 + (-e), Ok(_) => {{}} }}
    match std.os.link_bytes(&file, &hard) {{ Err(e) => return 20 + (-e), Ok(_) => {{}} }}
    if std.os.lstat_raw(&file, &mut r1).unwrap_or(-1) != 144 {{ return 21 }}
    if std.os.lstat_raw(&hard, &mut r2).unwrap_or(-1) != 144 {{ return 22 }}
    for i in 8..16 {{ if r1[i] != r2[i] {{ return 23 }} }}
    if std.fs.stat_links(&r1) != 2 {{ return 24 }}
    if std.fs.stat_is_symlink(&r1) {{ return 25 }}
    // 2. link errors: missing source, directory source, existing target
    match std.os.link_bytes(&missing, &hard) {{ Err(e) => {{ if e != -2 {{ return 30 }} }}, Ok(_) => return 31 }}
    match std.os.link_bytes(&dirp, &dirdst) {{ Err(e) => {{ if e != -1 {{ return 32 }} }}, Ok(_) => return 33 }}
    match std.os.link_bytes(&file, &hard) {{ Err(e) => {{ if e != -17 {{ return 34 }} }}, Ok(_) => return 35 }}
    match std.os.symlink_bytes(&tgt, &link) {{ Err(e) => {{ if e != -17 {{ return 36 }} }}, Ok(_) => return 37 }}
    // 3. non-UTF-8 bytes survive hardlink creation verbatim
    match std.os.link_bytes(&nonu, &nonhard) {{ Err(e) => return 40 + (-e), Ok(_) => {{}} }}
    let mut r3: [u8;144] = [u8(0);144]
    if std.os.lstat_raw(&nonu, &mut r3).unwrap_or(-1) != 144 {{ return 41 }}
    if std.os.lstat_raw(&nonhard, &mut r2).unwrap_or(-1) != 144 {{ return 42 }}
    for i in 8..16 {{ if r3[i] != r2[i] {{ return 43 }} }}
    if std.fs.stat_links(&r3) != 2 {{ return 44 }}
    // 4. cleanup
    match std.os.unlink_bytes(&link) {{ Err(e) => return 50 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&hard) {{ Err(e) => return 51 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&nonhard) {{ Err(e) => return 52 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 53 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&nonu) {{ Err(e) => return 54 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&dirinner) {{ Err(e) => return 55 + (-e), Ok(_) => {{}} }}
    match std.os.remove_dir_bytes(&dirp) {{ Err(e) => return 56 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                hard = literal(b"hard"),
                tgt = literal(b"file"),
                missing = literal(b"missing"),
                dirp = literal(b"dir"),
                dirdst = literal(b"ddst"),
                dirinner = literal(b"dir/inner"),
                nonu = literal(b"file-\xff"),
                nonhard = literal(b"nonhard"),
            );
            run(&source, tier, &root);
            let left: Vec<String> = std::fs::read_dir(&root).unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with("exe-"))
                .collect();
            assert!(left.is_empty(), "{tier:?}: leftover entries {left:?}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// linkat roundtrip: AT_SYMLINK_FOLLOW vs NoFollow, dangling sources,
    /// non-UTF-8 symlink targets, cleanup.
    #[test]
    fn linkat_follow_modes_all_tiers() {
        let non_utf8 = OsStr::from_bytes(b"file-\xff");
        for tier in TIERS {
            let root = temp_root(&format!("lnkat-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            std::fs::write(root.join(non_utf8), b"non-utf8").unwrap();
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let hard2: [u8;5] = [{hard2}]
    let hard3: [u8;5] = [{hard3}]
    let dang: [u8;4] = [{dang}]
    let tgt: [u8;4] = [{tgt}]
    let missing: [u8;7] = [{missing}]
    let nonu: [u8;6] = [{nonu}]
    let nonlink: [u8;7] = [{nonlink}]
    let mut out: [u8;64] = [u8(0);64]
    let mut r1: [u8;144] = [u8(0);144]
    let mut r2: [u8;144] = [u8(0);144]
    // 1. symlink + hard reference for inode comparisons
    match std.os.symlink_bytes(&tgt, &link) {{ Err(e) => return 10 + (-e), Ok(_) => {{}} }}
    match std.os.link_bytes(&file, &hard2) {{ Err(e) => return 20 + (-e), Ok(_) => {{}} }}
    if std.os.lstat_raw(&file, &mut r1).unwrap_or(-1) != 144 {{ return 21 }}
    // 2. linkat Follow resolves the final symlink to the target inode
    match std.os.linkat_bytes(DirFd::Cwd, &link, DirFd::Cwd, &hard3, LinkFollow::Follow) {{
        Err(e) => return 30 + (-e), Ok(_) => {{}},
    }}
    if std.os.lstat_raw(&hard3, &mut r2).unwrap_or(-1) != 144 {{ return 31 }}
    if std.fs.stat_is_symlink(&r2) {{ return 32 }}
    for i in 8..16 {{ if r1[i] != r2[i] {{ return 33 }} }}
    if std.fs.stat_links(&r1) != 2 {{ return 34 }}
    // 3. a dangling symlink followed by linkat reports ENOENT
    match std.os.symlink_bytes(&missing, &dang) {{ Err(e) => return 40 + (-e), Ok(_) => {{}} }}
    let free: [u8;4] = [{free}]
    match std.os.linkat_bytes(DirFd::Cwd, &dang, DirFd::Cwd, &free, LinkFollow::Follow) {{
        Err(e) => {{ if e != -2 {{ return 41 }} }}, Ok(_) => return 42,
    }}
    // 4. linkat NoFollow copies the symlink itself
    let dst: [u8;3] = [{dst}]
    match std.os.linkat_bytes(DirFd::Cwd, &link, DirFd::Cwd, &dst, LinkFollow::NoFollow) {{
        Err(e) => return 50 + (-e), Ok(_) => {{}},
    }}
    if std.os.lstat_raw(&dst, &mut r2).unwrap_or(-1) != 144 {{ return 51 }}
    if std.fs.stat_is_symlink(&r2) == false {{ return 52 }}
    match std.os.readlink_bytes(&dst, &mut out) {{ Err(e) => return 53 + (-e), Ok(n) => {{ if n != 4 {{ return 54 }} }} }}
    for i in 0..4 {{ if out[i] != tgt[i] {{ return 55 }} }}
    // 5. non-UTF-8 symlink target survives readlink verbatim
    match std.os.symlink_bytes(&nonu, &nonlink) {{ Err(e) => return 60 + (-e), Ok(_) => {{}} }}
    match std.os.readlink_bytes(&nonlink, &mut out) {{ Err(e) => return 61 + (-e), Ok(n) => {{ if n != 6 {{ return 62 }} }} }}
    for i in 0..6 {{ if out[i] != nonu[i] {{ return 63 }} }}
    // 6. cleanup
    match std.os.unlink_bytes(&link) {{ Err(e) => return 70 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&hard2) {{ Err(e) => return 71 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&hard3) {{ Err(e) => return 72 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&dang) {{ Err(e) => return 73 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&dst) {{ Err(e) => return 74 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&nonlink) {{ Err(e) => return 75 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 76 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&nonu) {{ Err(e) => return 77 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                hard2 = literal(b"hard2"),
                hard3 = literal(b"hard3"),
                dang = literal(b"dang"),
                tgt = literal(b"file"),
                missing = literal(b"missing"),
                free = literal(b"free"),
                dst = literal(b"dst"),
                nonu = literal(b"file-\xff"),
                nonlink = literal(b"nonlink"),
            );
            run(&source, tier, &root);
            let left: Vec<String> = std::fs::read_dir(&root).unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with("exe-"))
                .collect();
            assert!(left.is_empty(), "{tier:?}: leftover entries {left:?}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Buffer boundaries: exact fit, silent truncation with n == len(out),
    /// untouched tails, sentinels preserved on errors, zero-length output.
    #[test]
    fn readlink_buffer_boundaries_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("buf-{tier:?}"));
            let source = format!(r#"
fn main() -> int {{
    let link: [u8;4] = [{link}]
    let tgt: [u8;4] = [{file}]
    // exact fit: n == len(out), every byte placed
    let mut exact: [u8;4] = [u8(0);4]
    match std.os.readlink_bytes(&link, &mut exact) {{ Err(e) => return 10 + (-e), Ok(n) => {{ if n != 4 {{ return 11 }} }} }}
    for i in 0..4 {{ if exact[i] != tgt[i] {{ return 12 }} }}
    // short buffer: the kernel truncates silently and returns len(out);
    // this is indistinguishable from an exact fit and is documented as such
    let mut short: [u8;2] = [u8(0);2]
    match std.os.readlink_bytes(&link, &mut short) {{ Err(e) => return 20 + (-e), Ok(n) => {{ if n != 2 {{ return 21 }} }} }}
    for i in 0..2 {{ if short[i] != tgt[i] {{ return 22 }} }}
    // one byte: only the first target byte lands
    let mut tiny: [u8;1] = [u8(0);1]
    match std.os.readlink_bytes(&link, &mut tiny) {{ Err(e) => return 30 + (-e), Ok(n) => {{ if n != 1 {{ return 31 }} }} }}
    if tiny[0] != tgt[0] {{ return 32 }}
    // long buffer: bytes beyond n keep their previous contents
    let mut longb: [u8;32] = [u8(123);32]
    match std.os.readlink_bytes(&link, &mut longb) {{ Err(e) => return 40 + (-e), Ok(n) => {{ if n != 4 {{ return 41 }} }} }}
    for i in 4..32 {{ if longb[i] != u8(123) {{ return 42 }} }}
    // error paths never touch the caller's buffer
    let missing: [u8;7] = [{missing}]
    let mut keep: [u8;8] = [u8(77);8]
    match std.os.readlink_bytes(&missing, &mut keep) {{ Err(e) => {{ if e != -2 {{ return 50 }} }}, Ok(_) => return 51 }}
    for i in 0..8 {{ if keep[i] != u8(77) {{ return 52 }} }}
    let file: [u8;4] = [{file}]
    match std.os.readlink_bytes(&file, &mut keep) {{ Err(e) => {{ if e != -22 {{ return 53 }} }}, Ok(_) => return 54 }}
    for i in 0..8 {{ if keep[i] != u8(77) {{ return 55 }} }}
    // NOTE: bufsiz == 0 reaches EINVAL in the kernel, but Golda rejects
    // zero-length arrays (E0107), so the source language cannot express it.
    return 0
}}
"#,
                link = literal(b"link"),
                file = literal(b"file"),
                missing = literal(b"missing"),
            );
            // Fixtures must exist before the program runs.
            std::os::unix::fs::symlink("file", root.join("link")).unwrap();
            std::fs::write(root.join("file"), b"payload").unwrap();
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// dirfd scoping: relative paths resolve against the borrowed directory
    /// descriptor and absolute paths ignore it.
    #[test]
    fn link_operations_dirfd_scoping_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("dfd-{tier:?}"));
            std::fs::create_dir(root.join("dir")).unwrap();
            std::fs::write(root.join("file"), b"payload").unwrap();
            let abs_path = root.join("file");
            let abs_file = literal(abs_path.to_string_lossy().as_bytes());

            let source = format!(r#"
fn main() -> int {{
    let dirp: [u8;3] = [{dirp}]
    let file: [u8;4] = [{file}]
    let name: [u8;3] = [{name}]
    let rel: [u8;4] = [{file}]
    let hard: [u8;4] = [{hard}]
    let hard2: [u8;5] = [{hard2}]
    let dirlnk: [u8;7] = [{dirlnk}]
    let absp: [u8;{abs_len}] = [{abs_file}]
    let mut out: [u8;64] = [u8(0);64]
    let dfd = std.os.open_dir_bytes(&dirp).unwrap_or(-1)
    if dfd < 0 {{ return 10 }}
    // symlinkat into the borrowed directory
    match std.os.symlinkat_bytes(&rel, DirFd::Fd(dfd), &name) {{ Err(e) => return 20 + (-e), Ok(_) => {{}} }}
    // readlinkat resolves the relative path against the same dirfd
    match std.os.readlinkat_bytes(DirFd::Fd(dfd), &name, &mut out) {{
        Err(e) => return 30 + (-e), Ok(n) => {{ if n != 4 {{ return 31 }} }},
    }}
    for i in 0..4 {{ if out[i] != rel[i] {{ return 32 }} }}
    // ...and against the process cwd as well
    match std.os.readlinkat_bytes(DirFd::Cwd, &dirlnk, &mut out) {{ Err(e) => return 40 + (-e), Ok(n) => {{ if n != 4 {{ return 41 }} }} }}
    for i in 0..4 {{ if out[i] != rel[i] {{ return 42 }} }}
    // linkat with the oldpath relative to dirfd and the newpath in cwd
    match std.os.linkat_bytes(DirFd::Fd(dfd), &name, DirFd::Cwd, &hard, LinkFollow::NoFollow) {{
        Err(e) => return 50 + (-e), Ok(_) => {{}},
    }}
    let mut r: [u8;144] = [u8(0);144]
    if std.os.lstat_raw(&hard, &mut r).unwrap_or(-1) != 144 {{ return 51 }}
    if std.fs.stat_is_symlink(&r) == false {{ return 52 }}
    // an absolute oldpath ignores the dirfd entirely
    match std.os.linkat_bytes(DirFd::Fd(dfd), &absp, DirFd::Cwd, &hard2, LinkFollow::NoFollow) {{
        Err(e) => return 60 + (-e), Ok(_) => {{}},
    }}
    if std.os.lstat_raw(&hard2, &mut r).unwrap_or(-1) != 144 {{ return 61 }}
    if std.fs.stat_is_symlink(&r) {{ return 62 }}
    // cleanup
    if std.os.close(dfd).unwrap_or(-1) != 0 {{ return 70 }}
    match std.os.unlink_bytes(&hard) {{ Err(e) => return 71 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&hard2) {{ Err(e) => return 72 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&dirlnk) {{ Err(e) => return 73 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 74 + (-e), Ok(_) => {{}} }}
    match std.os.remove_dir_bytes(&dirp) {{ Err(e) => return 75 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                dirp = literal(b"dir"),
                file = literal(b"file"),
                name = literal(b"lnk"),
                hard = literal(b"hard"),
                hard2 = literal(b"hard2"),
                dirlnk = literal(b"dir/lnk"),
                abs_file = abs_file,
                abs_len = abs_path.to_string_lossy().len(),
            );
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// dirfd validation: invalid, closed and non-directory descriptors are
    /// rejected with EBADF/ENOTDIR and never touch the filesystem.
    #[test]
    fn link_operations_dirfd_rejects_bad_descriptors_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("dfdx-{tier:?}"));
            std::fs::create_dir(root.join("dir")).unwrap();
            std::fs::write(root.join("file"), b"payload").unwrap();
            let source = format!(r#"
fn main() -> int {{
    let dirp: [u8;3] = [{dirp}]
    let file: [u8;4] = [{file}]
    let name: [u8;3] = [{name}]
    let rel: [u8;4] = [{rel}]
    let hard: [u8;4] = [{hard}]
    let mut out: [u8;64] = [u8(0);64]
    // invalid dirfds are rejected locally with EBADF before any syscall
    match std.os.readlinkat_bytes(DirFd::Fd(-1), &name, &mut out) {{ Err(e) => {{ if e != -9 {{ return 10 }} }}, Ok(_) => return 11 }}
    match std.os.readlinkat_bytes(DirFd::Fd(2147483648), &name, &mut out) {{ Err(e) => {{ if e != -9 {{ return 12 }} }}, Ok(_) => return 13 }}
    match std.os.symlinkat_bytes(&rel, DirFd::Fd(-1), &name) {{ Err(e) => {{ if e != -9 {{ return 14 }} }}, Ok(_) => return 15 }}
    match std.os.linkat_bytes(DirFd::Fd(-5), &name, DirFd::Cwd, &hard, LinkFollow::NoFollow) {{
        Err(e) => {{ if e != -9 {{ return 16 }} }}, Ok(_) => return 17,
    }}
    match std.os.linkat_bytes(DirFd::Cwd, &name, DirFd::Fd(-5), &hard, LinkFollow::NoFollow) {{
        Err(e) => {{ if e != -9 {{ return 18 }} }}, Ok(_) => return 19,
    }}
    // a closed descriptor is EBADF as well
    let dfd = std.os.open_dir_bytes(&dirp).unwrap_or(-1)
    if dfd < 0 {{ return 20 }}
    if std.os.close(dfd).unwrap_or(-1) != 0 {{ return 21 }}
    match std.os.readlinkat_bytes(DirFd::Fd(dfd), &name, &mut out) {{ Err(e) => {{ if e != -9 {{ return 22 }} }}, Ok(_) => return 23 }}
    // a regular file is not a directory: ENOTDIR from the kernel
    let ffd = std.os.open_bytes(&file, OpenMode::ReadOnly).unwrap_or(-1)
    if ffd < 0 {{ return 30 }}
    match std.os.readlinkat_bytes(DirFd::Fd(ffd), &rel, &mut out) {{ Err(e) => {{ if e != -20 {{ return 31 }} }}, Ok(_) => return 32 }}
    match std.os.symlinkat_bytes(&rel, DirFd::Fd(ffd), &name) {{ Err(e) => {{ if e != -20 {{ return 33 }} }}, Ok(_) => return 34 }}
    if std.os.close(ffd).unwrap_or(-1) != 0 {{ return 35 }}
    // nothing was created anywhere
    match std.os.unlink_bytes(&name) {{ Err(e) => {{ if e != -2 {{ return 40 }} }}, Ok(_) => return 41 }}
    match std.os.unlink_bytes(&hard) {{ Err(e) => {{ if e != -2 {{ return 42 }} }}, Ok(_) => return 43 }}
    return 0
}}
"#,
                dirp = literal(b"dir"),
                file = literal(b"file"),
                name = literal(b"lnk"),
                rel = literal(b"file"),
                hard = literal(b"hard"),
            );
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// The typed Fd branch validates 0..INT_MAX before conversion, so
    /// Fd(-100) can never alias AT_FDCWD from source; the Cwd branch keeps
    /// AT_FDCWD working, and rejected calls have no filesystem effect.
    #[test]
    fn dirfd_fd_branch_rejects_minus_100_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("m100-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            std::os::unix::fs::symlink("file", root.join("link")).unwrap();
            std::fs::create_dir(root.join("dir")).unwrap();
            // Program A: Fd(-100) must never alias AT_FDCWD.
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let name: [u8;3] = [{name}]
    let hard: [u8;4] = [{hard}]
    let mut out: [u8;64] = [u8(0);64]
    // Fd(-100): if it leaked into the raw helper as AT_FDCWD these calls
    // would succeed (readlink of an existing name, symlink/hardlink creation)
    match std.os.readlinkat_bytes(DirFd::Fd(-100), &link, &mut out) {{ Err(e) => {{ if e != -9 {{ return 10 }} }}, Ok(_) => return 11 }}
    match std.os.symlinkat_bytes(&file, DirFd::Fd(-100), &name) {{ Err(e) => {{ if e != -9 {{ return 12 }} }}, Ok(_) => return 13 }}
    match std.os.linkat_bytes(DirFd::Fd(-100), &file, DirFd::Cwd, &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 14 }} }}, Ok(_) => return 15 }}
    match std.os.linkat_bytes(DirFd::Cwd, &file, DirFd::Fd(-100), &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 16 }} }}, Ok(_) => return 17 }}
    // the Cwd branch still maps to AT_FDCWD and reads the real symlink
    match std.os.readlinkat_bytes(DirFd::Cwd, &link, &mut out) {{ Err(e) => return 40 + (-e), Ok(n) => {{ if n != 4 {{ return 41 }} }} }}
    for i in 0..4 {{ if out[i] != file[i] {{ return 42 }} }}
    // no rejected call created a name
    match std.os.unlink_bytes(&name) {{ Err(e) => {{ if e != -2 {{ return 50 }} }}, Ok(_) => return 51 }}
    match std.os.unlink_bytes(&hard) {{ Err(e) => {{ if e != -2 {{ return 52 }} }}, Ok(_) => return 53 }}
    // cleanup
    match std.os.unlink_bytes(&link) {{ Err(e) => return 70 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 71 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                name = literal(b"lnk"),
                hard = literal(b"hard"),
            );
            run(&source, tier, &root);
            // Program B: other negatives, > INT_MAX and the empty-path policy.
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let name: [u8;3] = [{name}]
    let hard: [u8;4] = [{hard}]
    let dirp: [u8;3] = [{dirp}]
    let mut out: [u8;64] = [u8(0);64]
    // other negatives and > INT_MAX in every Fd branch
    match std.os.readlinkat_bytes(DirFd::Fd(-1), &link, &mut out) {{ Err(e) => {{ if e != -9 {{ return 20 }} }}, Ok(_) => return 21 }}
    match std.os.readlinkat_bytes(DirFd::Fd(2147483648), &link, &mut out) {{ Err(e) => {{ if e != -9 {{ return 22 }} }}, Ok(_) => return 23 }}
    match std.os.symlinkat_bytes(&file, DirFd::Fd(-1), &name) {{ Err(e) => {{ if e != -9 {{ return 24 }} }}, Ok(_) => return 25 }}
    match std.os.symlinkat_bytes(&file, DirFd::Fd(2147483648), &name) {{ Err(e) => {{ if e != -9 {{ return 26 }} }}, Ok(_) => return 27 }}
    match std.os.linkat_bytes(DirFd::Fd(-1), &file, DirFd::Cwd, &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 28 }} }}, Ok(_) => return 29 }}
    match std.os.linkat_bytes(DirFd::Cwd, &file, DirFd::Fd(-1), &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 30 }} }}, Ok(_) => return 31 }}
    match std.os.linkat_bytes(DirFd::Fd(2147483648), &file, DirFd::Cwd, &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 32 }} }}, Ok(_) => return 33 }}
    match std.os.linkat_bytes(DirFd::Cwd, &file, DirFd::Fd(2147483648), &hard, LinkFollow::NoFollow) {{ Err(e) => {{ if e != -9 {{ return 34 }} }}, Ok(_) => return 35 }}
    // empty path through a real directory fd: rejected by the API with
    // -ENOENT before the syscall (the O_PATH empty-path case is not exposed)
    let dfd = std.os.open_dir_bytes(&dirp).unwrap_or(-1)
    if dfd < 0 {{ return 60 }}
    let base: [u8;4] = [u8(65), u8(65), u8(65), u8(65)]
    let view: &[u8] = &base
    let empt: &[u8] = view.slice(0, 0)
    match std.os.readlinkat_bytes(DirFd::Fd(dfd), empt, &mut out) {{ Err(e) => {{ if e != -2 {{ return 61 }} }}, Ok(_) => return 62 }}
    if std.os.close(dfd).unwrap_or(-1) != 0 {{ return 63 }}
    // cleanup
    match std.os.unlink_bytes(&name) {{ Err(e) => {{ if e != -2 {{ return 70 }} }}, Ok(_) => return 71 }}
    match std.os.unlink_bytes(&hard) {{ Err(e) => {{ if e != -2 {{ return 72 }} }}, Ok(_) => return 73 }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                name = literal(b"lnk"),
                hard = literal(b"hard"),
                dirp = literal(b"dir"),
            );
            run(&source, tier, &root);
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// The raw host_linkat helper keeps its flag set closed: 0 and
    /// AT_SYMLINK_FOLLOW (1024) reach the kernel; AT_EMPTY_PATH, their
    /// combination, -1 and an unknown bit return local -EINVAL without
    /// creating anything.
    #[test]
    fn host_linkat_raw_flags_closed_set_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("flags-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            std::os::unix::fs::symlink("file", root.join("link")).unwrap();
            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let hard0: [u8;5] = [{hard0}]
    let hard1: [u8;5] = [{hard1}]
    let d1: [u8;4] = [{d1}]
    let d2: [u8;4] = [{d2}]
    let d3: [u8;4] = [{d3}]
    let d4: [u8;4] = [{d4}]
    let mut r1: [u8;144] = [u8(0);144]
    let mut r2: [u8;144] = [u8(0);144]
    // flags 0: a real linkat runs and hard-links the regular file
    let r0 = std.fs.host_linkat("file", "hard0", -100, -100, 0)
    if r0 != 0 {{ return 10 + (-r0) }}
    if std.os.lstat_raw(&hard0, &mut r1).unwrap_or(-1) != 144 {{ return 12 }}
    if std.fs.stat_is_symlink(&r1) {{ return 13 }}
    // flags 1024 (AT_SYMLINK_FOLLOW): follows the final symlink
    let r1res = std.fs.host_linkat("link", "hard1", -100, -100, 1024)
    if r1res != 0 {{ return 20 + (-r1res) }}
    if std.os.lstat_raw(&hard1, &mut r2).unwrap_or(-1) != 144 {{ return 22 }}
    if std.fs.stat_is_symlink(&r2) {{ return 23 }}
    for i in 8..16 {{ if r1[i] != r2[i] {{ return 24 }} }}
    // forbidden flags: local -EINVAL before the syscall
    let e1 = std.fs.host_linkat("file", "dst1", -100, -100, 4096)
    if e1 != -22 {{ return 30 }}
    let e2 = std.fs.host_linkat("file", "dst2", -100, -100, 5120)
    if e2 != -22 {{ return 31 }}
    let e3 = std.fs.host_linkat("file", "dst3", -100, -100, -1)
    if e3 != -22 {{ return 32 }}
    let e4 = std.fs.host_linkat("file", "dst4", -100, -100, 8)
    if e4 != -22 {{ return 33 }}
    // none of the rejected calls created a name
    match std.os.lstat_raw(&d1, &mut r2) {{ Err(e) => {{ if e != -2 {{ return 40 }} }}, Ok(_) => return 41 }}
    match std.os.lstat_raw(&d2, &mut r2) {{ Err(e) => {{ if e != -2 {{ return 42 }} }}, Ok(_) => return 43 }}
    match std.os.lstat_raw(&d3, &mut r2) {{ Err(e) => {{ if e != -2 {{ return 44 }} }}, Ok(_) => return 45 }}
    match std.os.lstat_raw(&d4, &mut r2) {{ Err(e) => {{ if e != -2 {{ return 46 }} }}, Ok(_) => return 47 }}
    // cleanup
    match std.os.unlink_bytes(&hard0) {{ Err(e) => return 50 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&hard1) {{ Err(e) => return 51 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&link) {{ Err(e) => return 52 + (-e), Ok(_) => {{}} }}
    match std.os.unlink_bytes(&file) {{ Err(e) => return 53 + (-e), Ok(_) => {{}} }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                hard0 = literal(b"hard0"),
                hard1 = literal(b"hard1"),
                d1 = literal(b"dst1"),
                d2 = literal(b"dst2"),
                d3 = literal(b"dst3"),
                d4 = literal(b"dst4"),
            );
            run(&source, tier, &root);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Ptrace count-only mode: exactly one linkat (flags 0) reaches the
    /// kernel; every forbidden flag set is rejected locally and issues no
    /// syscall at all.
    #[test]
    fn forbidden_linkat_flags_issue_no_syscall_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("nosys-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            let source = format!(r#"
fn main() -> int {{
    // one valid call must reach the kernel...
    let ok = std.fs.host_linkat("file", "hard0", -100, -100, 0)
    if ok != 0 {{ return 10 + (-ok) }}
    // ...while every forbidden flag set is rejected locally
    let e1 = std.fs.host_linkat("file", "dst1", -100, -100, 4096)
    if e1 != -22 {{ return 20 }}
    let e2 = std.fs.host_linkat("file", "dst2", -100, -100, 5120)
    if e2 != -22 {{ return 21 }}
    let e3 = std.fs.host_linkat("file", "dst3", -100, -100, -1)
    if e3 != -22 {{ return 22 }}
    let e4 = std.fs.host_linkat("file", "dst4", -100, -100, 8)
    if e4 != -22 {{ return 23 }}
    return 0
}}
"#);
            let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_links_eintr_fault.py"))
                .arg(&report).arg(&exe).arg("--count-only")
                .current_dir(&root)
                .output().unwrap();
            assert_eq!(
                output.status.code(), Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout, String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert!(
                stats.contains("\"linkat\": 1"),
                "{tier:?}: exactly the flags-0 call must reach the kernel: {stats}");
            assert!(
                !stats.contains("\"linkat\": 4") && !stats.contains("\"linkat\": 5"),
                "{tier:?}: forbidden flags leaked into a syscall: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// Injected EINTR: readlinkat is a read-only query and retries until the
    /// kernel answers; symlinkat and linkat mutate directory entries and
    /// surface -EINTR after exactly one attempt.
    #[test]
    fn injected_eintr_link_retry_policy_all_tiers() {
        for tier in TIERS {
            let root = temp_root(&format!("eintr-{tier:?}"));
            std::fs::write(root.join("file"), b"payload").unwrap();
            std::os::unix::fs::symlink("file", root.join("link")).unwrap();

            let source = format!(r#"
fn main() -> int {{
    let file: [u8;4] = [{file}]
    let link: [u8;4] = [{link}]
    let tgt: [u8;4] = [{file}]
    let nl: [u8;2] = [{nl}]
    let nh: [u8;2] = [{nh}]
    let mut out: [u8;64] = [u8(0);64]
    // readlinkat: first attempt gets -EINTR and is retried transparently
    match std.os.readlink_bytes(&link, &mut out) {{ Err(e) => return 10 + (-e), Ok(n) => {{ if n != 4 {{ return 11 }} }} }}
    for i in 0..4 {{ if out[i] != tgt[i] {{ return 12 }} }}
    // symlinkat: the effect may already have happened, so -EINTR is final
    match std.os.symlink_bytes(&tgt, &nl) {{ Err(e) => {{ if e != -4 {{ return 20 + (-e) }} }}, Ok(_) => return 21 }}
    // linkat: same non-retry contract
    match std.os.link_bytes(&file, &nh) {{ Err(e) => {{ if e != -4 {{ return 30 + (-e) }} }}, Ok(_) => return 31 }}
    return 0
}}
"#,
                file = literal(b"file"),
                link = literal(b"link"),
                nl = literal(b"nl"),
                nh = literal(b"nh"),
            );
            let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_links_eintr_fault.py"))
                .arg(&report).arg(&exe)
                .current_dir(&root)
                .output().unwrap();
            assert_eq!(
                output.status.code(), Some(0),
                "{tier:?}: stdout={:?} stderr={}",
                output.stdout, String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            assert!(
                stats.contains("\"calls\": {\"readlinkat\": 2, \"symlinkat\": 1, \"linkat\": 1}"),
                "{tier:?}: {stats}");
            assert!(
                stats.contains("\"injected\": {\"readlinkat\": 1, \"symlinkat\": 1, \"linkat\": 1}"),
                "{tier:?}: {stats}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
