#![forbid(unsafe_code)]
//! Stage 13: Linux x86-64 vectored positioned I/O, pipe transfer and
//! mapped-pages residency (`std.os.preadv`, `preadv2`, `pwritev`,
//! `pwritev2`, `splice`, `vmsplice`, `tee`; `std.mem.msync`,
//! `mincore`, `mlock`, `munlock`).
//!
//! Coverage: target gate (Linux x86-64 only), source-level type/arity
//! rejection, catalog exports, raw-SIR intrinsic contracts (arity,
//! slice mutability, target), native O0-O3 roundtrips for positioned
//! vectored I/O (fd position unchanged, short counts, past-EOF zero),
//! splice offset/position discipline, vmsplice/tee pipe roundtrips with
//! the no-consume proof, msync/mincore/mlock/munlock range validation,
//! mincore copy-out freshness, and deterministic ptrace injections of
//! EINTR/ENOSYS plus count-only proofs that local rejects never issue a
//! syscall. No sleep polling is used anywhere.

use golda::ast::{OptTier, TargetOs};
use std::os::unix::fs::PermissionsExt;

const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering;
    let root = std::env::temp_dir().join(format!(
        "golda-stage13-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    root
}

/// Compile and run `source`, returning the process exit code.
fn run_code(source: &str, tier: OptTier, root: &std::path::Path) -> i32 {
    let artifact = compile(source, tier, TargetOs::LinuxX86_64)
        .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
    let exe = root.join(format!("exe-{tier:?}"));
    std::fs::write(&exe, artifact.bytes).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(root), std::path::Path::new(&(&exe))).unwrap();
    output.status.code().unwrap_or_else(|| {
        panic!("{tier:?}: killed by signal stdout={:?} stderr={:?}", output.stdout, output.stderr)
    })
}

fn run_expect(source: &str, tier: OptTier, root: &std::path::Path, expect: i32) {
    let code = run_code(source, tier, root);
    assert_eq!(code, expect, "{tier:?}: unexpected exit (stdout/stderr in program asserts)");
}

// ---------------------------------------------------------------------------
// Shared declarations.
// ---------------------------------------------------------------------------

/// Full preamble: fd-facing declarations plus the page-mapping state used by
/// the msync/mincore/mlock roundtrips. `m` is inert until a page intrinsic
/// borrows it, and every page program consumes it with cleanup_pages before
/// returning (E0202 discipline).
fn preamble() -> String {
    r#"
let fd:int = 0
let mut a:[u8;8]=[u8(0);8]
let mut b:[u8;8]=[u8(0);8]
let rw = new RwFlags {dsync:false,sync:false,nowait:false}
let sp = new SpliceFlags {move:false,nonblocking:false,more:false}
let so = SpliceOff::Advance
let vmf = new VmspliceFlags {nonblocking:false,gift:false}
let tf = new TeeFlags {nonblocking:false,more:false}
let mut st:[int;1]=[0]
let m = std.mem.map_pages(4096, &mut st)
let mut vec:[u8;1]=[u8(0);1]
"#
    .to_string()
}

/// fd-only preamble: no linear mapping, so every early return is clean.
fn fd_preamble() -> String {
    r#"
let fd:int = 0
let mut a:[u8;8]=[u8(0);8]
let mut b:[u8;8]=[u8(0);8]
let rw = new RwFlags {dsync:false,sync:false,nowait:false}
let sp = new SpliceFlags {move:false,nonblocking:false,more:false}
let so = SpliceOff::Advance
let vmf = new VmspliceFlags {nonblocking:false,gift:false}
let tf = new TeeFlags {nonblocking:false,more:false}
"#
    .to_string()
}

/// Same helper shape as page_mapping_runtime_tests: consume a mapping on
/// every path, including the Failed(owner, errno) variant.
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

// ---------------------------------------------------------------------------
// Compile-time gates: target, types, arity, catalog.
// ---------------------------------------------------------------------------

/// Every stage-13 wrapper carries both the facade guard and the Linux
/// host intrinsic gate, so every non-Linux-x86-64 target fails E0902.
/// fd expressions compile against the fd-only preamble; page expressions
/// consume the mapping with cleanup_pages so Linux compiles stay E0202-free.
#[test]
fn stage13_is_linux_x86_64_only() {
    let expressions = [
        ("std.os.preadv(fd, &mut a, &mut b, 0)", false),
        ("std.os.pwritev(fd, &a, &b, 0)", false),
        ("std.os.preadv2(fd, &mut a, &mut b, 0, rw)", false),
        ("std.os.pwritev2(fd, &a, &b, 0, rw)", false),
        ("std.os.splice(fd, so, fd, 8, sp)", false),
        ("std.os.vmsplice(fd, &a, vmf)", false),
        ("std.os.tee(fd, fd, 8, tf)", false),
        ("std.mem.msync(m, 0, 4096, std.mem.MsSync.Sync)", true),
        ("std.mem.mincore(m, 0, 4096, &mut vec)", true),
        ("std.mem.mlock(m, 0, 4096)", true),
        ("std.mem.munlock(m, 0, 4096)", true),
    ];
    for (expression, uses_page) in expressions {
        let decls = fd_preamble();
        let tail = if uses_page {
            "\nlet _consumed = cleanup_pages(m, &mut st)\nreturn 0"
        } else {
            "\nreturn 0"
        };
        let source = if uses_page {
            format!(
                "{}\nfn main()->int {{ {}\nlet result={}{} }}",
                CLEANUP_HELPER, preamble(), expression, tail
            )
        } else {
            format!(
                "fn main()->int {{ {}\nlet result={}{} }}",
                decls, expression, tail
            )
        };
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{expression}: {e:?}"));
        for target in [
            TargetOs::WindowsX86_64,
            TargetOs::BareMetalX86_64,
            TargetOs::LinuxAarch64,
            TargetOs::LinuxRiscv64,
        ] {
            let error = compile(&source, OptTier::O0, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted {expression}"));
            assert_eq!(error.code, "E0902", "{target:?} {expression}: {error:?}");
        }
    }
}

/// Wrong arity surfaces as E0113, wrong operand types as E0100/E0113, and
/// immutable slices where `&mut [u8]` is required as E0109 — all before any
/// code is emitted.
#[test]
fn stage13_rejects_wrong_types_and_arity() {
    let cases = [
        ("std.os.preadv(fd, &mut a, &mut b)", "E0113"),
        ("std.os.preadv(fd, &mut a, &mut b, 0, 1)", "E0113"),
        ("std.os.preadv(fd, &a, &b, 0)", "E0109"),
        ("std.os.preadv(fd, &mut a, &b, 0)", "E0109"),
        ("std.os.preadv2(fd, &mut a, &mut b, 0)", "E0113"),
        ("std.os.preadv2(fd, &a, &b, 0, rw)", "E0109"),
        ("std.os.pwritev2(fd, &a, &b, 0)", "E0113"),
        ("std.os.pwritev2(fd, 1, &b, 0, rw)", "E0100"),
        ("std.os.splice(fd, so, fd)", "E0113"),
        ("std.os.splice(fd, so, fd, 8, sp, 1)", "E0113"),
        ("std.os.splice(fd, 1, fd, 8, sp)", "E0100"),
        ("std.os.vmsplice(fd, &mut a)", "E0113"),
        ("std.os.vmsplice(fd, 0, vmf)", "E0100"),
        ("std.os.tee(fd, fd, 8)", "E0113"),
        ("std.os.tee(fd, fd, 8, 1)", "E0100"),
        ("std.mem.msync(m, 0, 4096)", "E0113"),
        ("std.mem.msync(m, 0, 4096, 0)", "E0113"),
        ("std.mem.msync(m, 0, 4096, std.mem.MsSync.Sync, 1)", "E0113"),
        ("std.mem.mincore(m, 0, 4096, vec)", "E0113"),
        ("std.mem.mincore(m, 0, 4096)", "E0113"),
        ("std.mem.mlock(m, 0)", "E0113"),
        ("std.mem.munlock(m, 0, 4096, 1)", "E0113"),
    ];
    for (expression, needle) in cases {
        let source = format!(
            "fn main()->int {{ {}\nlet result={}\nreturn 0 }}",
            preamble(),
            expression
        );
        let error = compile(&source, OptTier::O0, TargetOs::LinuxX86_64)
            .err()
            .unwrap_or_else(|| panic!("accepted {expression}"));
        assert_eq!(error.code, needle, "{expression}: {error:?}");
    }
}

#[test]
fn catalog_exports_stage13_and_types() {
    let os = golda::std_catalog::find_module("os").expect("std.os exists");
    for name in ["preadv", "preadv2", "pwritev", "pwritev2", "splice", "vmsplice", "tee"] {
        assert!(os.exported_fns.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_fn("os", name).is_some(),
            "missing resolver for std.os.{name}");
    }
    for ty in ["RwFlags", "SpliceOff", "SpliceFlags", "VmspliceFlags", "TeeFlags"] {
        assert!(os.exported_types.contains(&ty), "missing std.os.{ty}");
    }
    let mem = golda::std_catalog::find_module("mem").expect("std.mem exists");
    for name in ["msync", "mincore", "mlock", "munlock"] {
        assert!(mem.exported_fns.contains(&name), "missing std.mem.{name}");
    }
    assert!(mem.exported_types.contains(&"MsSync"), "missing std.mem.MsSync");
    // Existing foundation stays exported.
    for name in ["readv2", "pread", "sendfile", "flock"] {
        assert!(os.exported_fns.contains(&name), "lost std.os.{name}");
    }
}

// ---------------------------------------------------------------------------
// Raw-SIR contracts: arity, slice mutability, target gate.
// ---------------------------------------------------------------------------

mod raw_sir {
    use golda::{
        ast::*, sir_verify::{verify_program, verify_target}, span::Span, stdlib::StdFn,
    };

    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn v(index: usize) -> SirExpr { SirExpr::Var(index) }
    fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
    fn e(expr: SirExpr) -> SirStmt { SirStmt::Expr(expr) }
    fn ret() -> SirStmt { SirStmt::Return(Some(i(0))) }

    fn p(types: Vec<Type>, body: Vec<SirStmt>) -> CompiledProgram {
        let locals = types
            .into_iter()
            .enumerate()
            .map(|(slot, ty)| {
                let size = ty.byte_size(&[]);
                LocalSlot {
                    name: format!("v{slot}"),
                    ty,
                    qword_count: size.div_ceil(8).max(1),
                }
            })
            .collect();
        CompiledProgram {
            funcs: vec![SirFunc {
                name: "main".into(),
                params: vec![],
                ret_ty: Type::int(),
                is_pure: false,
                is_async: false,
                locals,
                body,
                span: Span::new(0, 0),
            }],
            strings: vec!["s".into()],
            structs: vec![],
            enums: vec![],
            report: SuperoptReport::default(),
        }
    }

    fn u8_slice(mutable: bool) -> Type {
        Type::Slice { elem: Box::new(Type::BitInt { signed: false, bits: 8 }), mutable }
    }

    #[test]
    fn arity_is_checked_before_anything_else() {
        for (func, args) in [
            (StdFn::HostPreadv, vec![i(0), i(0), i(0)]),
            (StdFn::HostPreadv, vec![i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::HostPwritev, vec![i(0), i(0), i(0)]),
            (StdFn::HostPreadv2, vec![i(0), i(0), i(0), i(0)]),
            (StdFn::HostPwritev2, vec![i(0), i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::HostSplice, vec![i(0), i(0), i(0), i(0)]),
            (StdFn::HostSplice, vec![i(0), i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::HostVmsplice, vec![i(0), i(0)]),
            (StdFn::HostVmsplice, vec![i(0), i(0), i(0), i(0)]),
            (StdFn::HostTee, vec![i(0), i(0), i(0)]),
            (StdFn::HostTee, vec![i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::Msync, vec![i(0), i(0), i(0)]),
            (StdFn::Msync, vec![i(0), i(0), i(0), i(0), i(0)]),
            (StdFn::Mincore, vec![i(0), i(0), i(0)]),
            (StdFn::Mlock, vec![i(0), i(0)]),
            (StdFn::Munlock, vec![i(0), i(0), i(0), i(0)]),
        ] {
            let program = p(vec![], vec![e(c(func, args)), ret()]);
            let error = verify_program(&program).expect_err("bad arity accepted");
            assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            assert!(error.title.contains("arity"), "{func:?}: {error:?}");
        }
    }

    #[test]
    fn slice_arguments_require_checked_u8_buffers() {
        // preadv/preadv2 publish kernel output into their buffers: an int
        // or a str in the slice position is rejected by the signature
        // schema (E0901). Slice mutability itself is pinned at the source
        // level by the `&mut [u8]` facade parameters (E0109), the same
        // division of labour as readv2/pread.
        for func in [StdFn::HostPreadv, StdFn::HostPreadv2] {
            let tail: Vec<SirExpr> = match func {
                StdFn::HostPreadv => vec![v(0), i(0)],
                _ => vec![v(0), i(0), i(0)],
            };
            for bad in [i(0), SirExpr::StrId(0)] {
                let mut args = vec![i(0), bad.clone()];
                args.extend(tail.clone());
                let mut program = p(vec![u8_slice(true)], vec![e(c(func, args)), ret()]);
                program.funcs[0].params.push(("s".into(), u8_slice(true), 0));
                let error = verify_program(&program).expect_err("bad buffer accepted");
                assert_eq!(error.code, "E0901", "{func:?}: {error:?}");
            }
        }
        // mincore's out vector sits at args[3].
        for bad in [i(0), SirExpr::StrId(0)] {
            let args = vec![i(0), i(0), i(0), bad];
            let program = p(vec![], vec![e(c(StdFn::Mincore, args)), ret()]);
            let error = verify_program(&program).expect_err("bad mincore buffer accepted");
            assert_eq!(error.code, "E0901", "{error:?}");
        }
    }

    #[test]
    fn target_gate_rejects_every_non_linux_x86_target() {
        // Type-valid programs: all-int host signatures and a slice-backed
        // preadv, so verify_program passes and only the target gate fires.
        let mut programs: Vec<(StdFn, CompiledProgram)> = vec![
            (StdFn::HostSplice, p(vec![], vec![e(c(StdFn::HostSplice, vec![i(0), i(0), i(0), i(0), i(0)])), ret()])),
            (StdFn::HostTee, p(vec![], vec![e(c(StdFn::HostTee, vec![i(0), i(0), i(0), i(0)])), ret()])),
        ];
        let mut preadv = p(vec![u8_slice(true), u8_slice(true)], vec![
            e(c(StdFn::HostPreadv, vec![i(0), v(0), v(1), i(0)])),
            ret(),
        ]);
        preadv.funcs[0].params.push(("s0".into(), u8_slice(true), 0));
        preadv.funcs[0].params.push(("s1".into(), u8_slice(true), 1));
        programs.push((StdFn::HostPreadv, preadv));
        for (func, program) in programs {
            verify_program(&program).unwrap_or_else(|e| panic!("{func:?} must verify: {e:?}"));
            verify_target(&program, TargetOs::LinuxX86_64).expect("linux target must pass");
            for target in [
                TargetOs::WindowsX86_64,
                TargetOs::BareMetalX86_64,
                TargetOs::LinuxAarch64,
                TargetOs::LinuxRiscv64,
            ] {
                let error = verify_target(&program, target).expect_err("non-linux host accepted");
                assert_eq!(error.code, "E0902", "{func:?} {target:?}: {error:?}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Native O0-O3 roundtrips. Each program stays within the O2 borrow-state
// budget (the optimizer inlines every gld wrapper, so programs are split
// into small single-purpose steps that share files through the temp root).
// ---------------------------------------------------------------------------

/// preadv/pwritev position discipline across three small programs that
/// share one temp root per tier: the write side, the positioned reads,
/// and the whole-file content check.
#[test]
fn preadv_pwritev_position_and_short_semantics_all_tiers() {
    let source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(112),u8(111),u8(115),u8(49),u8(46),u8(100),u8(97),u8(116)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let mut pat:[u8;16]=[u8(0);16]
    let mut i = 0
    while i < 16 { pat[i & 15] = u8(65 + i); i = i + 1 }
    match std.os.write_some(inf, &pat, 0, 16) { Err(e)=>return 11, Ok(n)=>{ if n != 16 { return 12 } } }
    // write_some is sequential: rewind so the positioned call starts from 0.
    match std.os.seek(inf, 0, SeekOrigin::Start) { Err(e)=>return 18, Ok(p)=>{ if p != 0 { return 19 } } }
    let mut a:[u8;8]=[u8(0);8]
    let mut k = 0
    while k < 8 { a[k & 7] = u8(48 + k); k = k + 1 }
    let b:[u8;8]=[u8(56),u8(57),u8(58),u8(59),u8(60),u8(61),u8(62),u8(63)]
    match std.os.pwritev(inf, &a, &b, 4) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 16 { return 15 } } }
    match std.os.seek(inf, 0, SeekOrigin::Current) { Err(e)=>return 16, Ok(p)=>{ if p != 0 { return 17 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    return 0
}
"#;
    let read_source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(112),u8(111),u8(115),u8(49),u8(46),u8(100),u8(97),u8(116)]
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    let mut ra:[u8;8]=[u8(0);8]
    let mut rb:[u8;8]=[u8(0);8]
    match std.os.preadv(inr, &mut ra, &mut rb, 0) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 16 { return 18 } } }
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 19, Ok(p)=>{ if p != 0 { return 20 } } }
    // file[0..4]=pat, [4..12]=a, [12..20]=b
    let mut pat:[u8;16]=[u8(0);16]
    let mut i = 0
    while i < 16 { pat[i & 15] = u8(65 + i); i = i + 1 }
    let mut a:[u8;8]=[u8(0);8]
    let mut k = 0
    while k < 8 { a[k & 7] = u8(48 + k); k = k + 1 }
    let b:[u8;8]=[u8(56),u8(57),u8(58),u8(59),u8(60),u8(61),u8(62),u8(63)]
    let mut j = 0
    while j < 4 { if ra[j & 7] != pat[j & 15] { return 21 } j = j + 1 }
    while j < 8 { if ra[j & 7] != a[(j - 4) & 7] { return 22 } j = j + 1 }
    j = 0
    while j < 4 { if rb[j & 7] != a[(4 + j) & 7] { return 23 } j = j + 1 }
    while j < 8 { if rb[j & 7] != b[(j - 4) & 7] { return 24 } j = j + 1 }
    // Short read: offset 16 leaves 4 bytes; the tail must stay zeroed.
    let mut sa:[u8;8]=[u8(0);8]
    let mut sb:[u8;8]=[u8(0);8]
    match std.os.preadv(inr, &mut sa, &mut sb, 16) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 4 { return 25 } } }
    j = 0
    while j < 4 { if sa[j & 7] != b[(4 + j) & 7] { return 26 } j = j + 1 }
    while j < 8 { if sa[j & 7] != 0 { return 27 } j = j + 1 }
    j = 0
    while j < 8 { if sb[j & 7] != 0 { return 28 } j = j + 1 }
    // Past EOF is a valid Ok(0).
    match std.os.preadv(inr, &mut sa, &mut sb, 20) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 0 { return 29 } } }
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 30, Ok(p)=>{ if p != 0 { return 31 } } }
    match std.os.close(inr) { Err(e)=>return 32, Ok(_)=>{} }
    return 0
}
"#;
    let whole_source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(112),u8(111),u8(115),u8(49),u8(46),u8(100),u8(97),u8(116)]
    let rr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if rr < 0 { return 33 }
    let mut whole:[u8;32]=[u8(0);32]
    match std.os.read_some(rr, &mut whole, 0, 24) { Err(e)=>return 34, Ok(n)=>{ if n != 20 { return 35 } } }
    let mut pat:[u8;16]=[u8(0);16]
    let mut i = 0
    while i < 16 { pat[i & 15] = u8(65 + i); i = i + 1 }
    let mut a:[u8;8]=[u8(0);8]
    let mut k = 0
    while k < 8 { a[k & 7] = u8(48 + k); k = k + 1 }
    let b:[u8;8]=[u8(56),u8(57),u8(58),u8(59),u8(60),u8(61),u8(62),u8(63)]
    let mut j = 0
    while j < 4 { if whole[j & 31] != pat[j & 15] { return 36 } j = j + 1 }
    while j < 12 { if whole[j & 31] != a[(j - 4) & 7] { return 37 } j = j + 1 }
    while j < 20 { if whole[j & 31] != b[(j - 12) & 7] { return 38 } j = j + 1 }
    match std.os.close(rr) { Err(e)=>return 39, Ok(_)=>{} }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("vect-{tier:?}"));
        run_expect(source, tier, &root, 0);
        run_expect(read_source, tier, &root, 0);
        run_expect(whole_source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}


/// preadv2 accepts the closed RwFlags subset — both the all-zero mask and a
/// nonzero RWF_NOWAIT bit — and pwritev2 publishes a full 16-byte write
/// without moving the fd position.
#[test]
fn preadv2_pwritev2_flags_all_tiers() {
    let source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(118),u8(50),u8(46),u8(100),u8(97),u8(116),u8(32),u8(32)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let data:[u8;8]=[u8(118),u8(101),u8(99),u8(116),u8(48),u8(51),u8(0),u8(0)]
    match std.os.write_some(inf, &data, 0, 6) { Err(e)=>return 11, Ok(n)=>{ if n != 6 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    // The facade only exposes O_RDONLY and O_WRONLY opens (no O_RDWR), so the
    // read side and the write side run on freshly reopened descriptors.
    let rf = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if rf < 0 { return 14 }
    let mut ga:[u8;8]=[u8(0);8]
    let mut gb:[u8;8]=[u8(0);8]
    let nw = new RwFlags {dsync:false,sync:false,nowait:true}
    match std.os.preadv2(rf, &mut ga, &mut gb, 0, nw) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 6 { return 15 } } }
    let mut j = 0
    while j < 6 { if ga[j & 7] != data[j & 7] { return 16 } j = j + 1 }
    while j < 8 { if ga[j & 7] != 0 { return 17 } j = j + 1 }
    j = 0
    while j < 8 { if gb[j & 7] != 0 { return 18 } j = j + 1 }
    match std.os.seek(rf, 0, SeekOrigin::Current) { Err(e)=>return 19, Ok(p)=>{ if p != 0 { return 20 } } }
    match std.os.close(rf) { Err(e)=>return 24, Ok(_)=>{} }
    let wf = std.os.open_bytes(&ip, OpenMode::CreateOrOpenAtStart).unwrap_or(-1)
    if wf < 0 { return 25 }
    let a:[u8;8]=[u8(97),u8(98),u8(99),u8(100),u8(101),u8(102),u8(103),u8(104)]
    let b:[u8;8]=[u8(105),u8(106),u8(107),u8(108),u8(109),u8(110),u8(111),u8(112)]
    match std.os.pwritev2(wf, &a, &b, 4, nw) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 16 { return 21 } } }
    match std.os.seek(wf, 0, SeekOrigin::Current) { Err(e)=>return 22, Ok(p)=>{ if p != 0 { return 23 } } }
    match std.os.close(wf) { Err(e)=>return 26, Ok(_)=>{} }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("vect2-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// A negative file offset is a local -EINVAL on both *2 wrappers: no
/// syscall is issued (proved by the count-only watch in the injection
/// matrix).
#[test]
fn preadv2_pwritev2_negative_offset_local_reject_all_tiers() {
    let source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(118),u8(50),u8(46),u8(100),u8(97),u8(116),u8(32),u8(32)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let data:[u8;6]=[u8(118),u8(101),u8(99),u8(116),u8(48),u8(51)]
    match std.os.write_some(inf, &data, 0, 6) { Err(e)=>return 11, Ok(n)=>{ if n != 6 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let rw = new RwFlags {dsync:false,sync:false,nowait:false}
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    match std.os.preadv2(r, &mut x, &mut y, -1, rw) { Err(e)=>{ if e != -22 { return 15 } }, Ok(_)=>return 16 }
    match std.os.pwritev2(r, &x, &y, -1, rw) { Err(e)=>{ if e != -22 { return 17 } }, Ok(_)=>return 18 }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("vect2r-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// splice local rejects: negative count and negative At offset are refused
/// splice position semantics across three small programs sharing one temp
/// root per tier: local rejects, the Advance transfer, and the At(2)
/// private-offset transfer (the sendfile document).
#[test]
fn splice_offset_and_position_semantics_all_tiers() {
    let reject_source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(115),u8(112),u8(49),u8(51),u8(46),u8(100),u8(97),u8(116)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let data:[u8;8]=[u8(97),u8(98),u8(99),u8(100),u8(101),u8(102),u8(103),u8(104)]
    match std.os.write_some(inf, &data, 0, 8) { Err(e)=>return 11, Ok(n)=>{ if n != 8 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.read_end < 0 or p.write_end < 0 { return 15 }
    let flags = new SpliceFlags {move:false,nonblocking:false,more:false}
    match std.os.splice(inr, SpliceOff::Advance, p.write_end, -1, flags) { Err(e)=>{ if e != -22 { return 16 } }, Ok(_)=>return 17 }
    match std.os.splice(inr, SpliceOff::At(-1), p.write_end, 4, flags) { Err(e)=>{ if e != -22 { return 18 } }, Ok(_)=>return 19 }
    return 0
}
"#;
    let advance_source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(115),u8(112),u8(49),u8(51),u8(46),u8(100),u8(97),u8(116)]
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.read_end < 0 or p.write_end < 0 { return 15 }
    let flags = new SpliceFlags {move:false,nonblocking:false,more:false}
    match std.os.splice(inr, SpliceOff::Advance, p.write_end, 8, flags) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 8 { return 20 } } }
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 21, Ok(pos)=>{ if pos != 8 { return 22 } } }
    let mut got:[u8;16]=[u8(0);16]
    match std.os.read_some(p.read_end, &mut got, 0, 16) { Err(e)=>return 23, Ok(n)=>{ if n != 8 { return 24 } } }
    let data:[u8;8]=[u8(97),u8(98),u8(99),u8(100),u8(101),u8(102),u8(103),u8(104)]
    let mut j = 0
    while j < 8 { if got[j & 15] != data[j & 7] { return 25 } j = j + 1 }
    return 0
}
"#;
    let at_source = r#"
fn main() -> int {
    let ip:[u8;8]=[u8(115),u8(112),u8(49),u8(51),u8(46),u8(100),u8(97),u8(116)]
    let inr = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if inr < 0 { return 14 }
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.read_end < 0 or p.write_end < 0 { return 15 }
    let flags = new SpliceFlags {move:false,nonblocking:false,more:false}
    match std.os.splice(inr, SpliceOff::Advance, p.write_end, 8, flags) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 8 { return 20 } } }
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 21, Ok(pos)=>{ if pos != 8 { return 22 } } }
    match std.os.splice(inr, SpliceOff::At(2), p.write_end, 4, flags) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 4 { return 26 } } }
    match std.os.seek(inr, 0, SeekOrigin::Current) { Err(e)=>return 27, Ok(pos)=>{ if pos != 8 { return 28 } } }
    let data:[u8;8]=[u8(97),u8(98),u8(99),u8(100),u8(101),u8(102),u8(103),u8(104)]
    let mut got:[u8;16]=[u8(0);16]
    match std.os.read_some(p.read_end, &mut got, 0, 8) { Err(e)=>return 29, Ok(n)=>{ if n != 8 { return 30 } } }
    let mut j = 0
    while j < 8 { if got[j & 15] != data[j & 7] { return 31 } j = j + 1 }
    match std.os.read_some(p.read_end, &mut got, 0, 16) { Err(e)=>return 32, Ok(n)=>{ if n != 4 { return 33 } } }
    j = 0
    while j < 4 { if got[j & 15] != data[(2 + j) & 7] { return 34 } j = j + 1 }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("splice-{tier:?}"));
        run_expect(reject_source, tier, &root, 0);
        run_expect(advance_source, tier, &root, 0);
        run_expect(at_source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// vmsplice: a foreign fd is a local -EBADF, and a gifted nonblocking
/// transfer delivers the user bytes exactly once.
#[test]
fn vmsplice_delivers_once_all_tiers() {
    let source = r#"
fn main() -> int {
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.read_end < 0 or p.write_end < 0 { return 10 }
    let data:[u8;8]=[u8(118),u8(109),u8(115),u8(112),u8(108),u8(101),u8(33),u8(33)]
    let vmf = new VmspliceFlags {nonblocking:true,gift:true}
    match std.os.vmsplice(-1, &data, vmf) { Err(e)=>{ if e != -9 { return 11 } }, Ok(_)=>return 12 }
    match std.os.vmsplice(p.write_end, &data, vmf) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 8 { return 13 } } }
    let mut one:[u8;16]=[u8(0);16]
    match std.os.read_some(p.read_end, &mut one, 0, 16) { Err(e)=>return 14, Ok(n)=>{ if n != 8 { return 15 } } }
    let mut j = 0
    while j < 8 { if one[j & 15] != data[j & 7] { return 16 } j = j + 1 }
    // Close the write end: the second read sees EOF (0) instead of blocking.
    match std.os.close(p.write_end) { Err(e)=>return 17, Ok(_)=>{} }
    match std.os.read_some(p.read_end, &mut one, 0, 16) { Err(e)=>return 18, Ok(n)=>{ if n != 0 { return 19 } } }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("vt-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// tee copies pipe to pipe without consuming the source: both ends hold
/// the same bytes, and the tee target sees them exactly once.
#[test]
fn tee_copies_without_consuming_all_tiers() {
    let source = r#"
fn main() -> int {
    let p1 = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p1.read_end < 0 or p1.write_end < 0 { return 10 }
    let p2 = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p2.read_end < 0 or p2.write_end < 0 { return 11 }
    let data:[u8;8]=[u8(116),u8(101),u8(101),u8(45),u8(116),u8(101),u8(115),u8(116)]
    let vmf = new VmspliceFlags {nonblocking:false,gift:false}
    match std.os.vmsplice(p1.write_end, &data, vmf) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 8 { return 12 } } }
    let tf = new TeeFlags {nonblocking:true,more:true}
    match std.os.tee(p1.read_end, p2.write_end, 8, tf) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 8 { return 13 } } }
    let mut two:[u8;16]=[u8(0);16]
    match std.os.read_some(p2.read_end, &mut two, 0, 16) { Err(e)=>return 14, Ok(n)=>{ if n != 8 { return 15 } } }
    let mut one:[u8;16]=[u8(0);16]
    match std.os.read_some(p1.read_end, &mut one, 0, 16) { Err(e)=>return 16, Ok(n)=>{ if n != 8 { return 17 } } }
    let mut j = 0
    while j < 8 { if two[j & 15] != data[j & 7] { return 18 } j = j + 1 }
    j = 0
    while j < 8 { if one[j & 15] != data[j & 7] { return 19 } j = j + 1 }
    match std.os.close(p2.write_end) { Err(e)=>return 20, Ok(_)=>{} }
    match std.os.read_some(p2.read_end, &mut two, 0, 16) { Err(e)=>return 21, Ok(n)=>{ if n != 0 { return 22 } } }
    return 0
}
"#;
    for tier in TIERS {
        let root = temp_root(&format!("tee-{tier:?}"));
        run_expect(source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// msync: all three MsSync variants return 0 on a live mapping; unaligned,
/// negative and out-of-range spans are local -EINVAL before any syscall.
#[test]
fn msync_range_validation_all_tiers() {
    let body = r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    assert(std.mem.msync(m, 0, 4096, std.mem.MsSync.Sync) == 0)
    assert(std.mem.msync(m, 0, 4096, std.mem.MsSync.Async) == 0)
    assert(std.mem.msync(m, 0, 4096, std.mem.MsSync.Invalidate) == 0)
    assert(std.mem.msync(m, 1, 4096, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, 0, 100, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, -1, 4096, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, 4096, 4096, std.mem.MsSync.Sync) == -22)
    assert(cleanup_pages(m, &mut st) == 0)
    return 0
}
"#;
    let source = format!("{CLEANUP_HELPER}\n{body}");
    for tier in TIERS {
        let root = temp_root(&format!("msync-{tier:?}"));
        run_expect(&source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// mincore: residency copies out only on success — a fresh anonymous page
/// reads 0, a written page reads 1, and malformed requests are local
/// -EINVAL with the output vector untouched.
#[test]
fn mincore_residency_copyout_all_tiers() {
    let body = r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let mut vec:[u8;1]=[u8(0);1]
    let mut wrong:[u8;2]=[u8(0);2]
    // Fresh anonymous payload has never been faulted: not resident yet.
    assert(std.mem.mincore(m, 0, 4096, &mut vec) == 0)
    assert(vec[0] == 0)
    // Local rejects: unaligned offset/length, out of range, and an output
    // vector whose length is not len/4096.
    assert(std.mem.mincore(m, 1, 4096, &mut vec) == -22)
    assert(std.mem.mincore(m, 0, 100, &mut vec) == -22)
    assert(std.mem.mincore(m, -1, 4096, &mut vec) == -22)
    assert(std.mem.mincore(m, 4096, 4096, &mut vec) == -22)
    assert(std.mem.mincore(m, 0, 4096, &mut wrong) == -22)
    // Writing the page faults it in; the next query must publish 1.
    assert(std.mem.mapped_write(m, 0, 42) == 0)
    assert(std.mem.mincore(m, 0, 4096, &mut vec) == 0)
    assert(vec[0] == 1)
    assert(cleanup_pages(m, &mut st) == 0)
    return 0
}
"#;
    let source = format!("{CLEANUP_HELPER}\n{body}");
    for tier in TIERS {
        let root = temp_root(&format!("mincore-{tier:?}"));
        run_expect(&source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// mlock/munlock: one link covering both operations. A successful lock
/// unlocks cleanly (kernel EPERM/ENOMEM passes through untouched), while
/// unaligned, negative, zero-length and out-of-range spans are local
/// -EINVAL before any syscall.
#[test]
fn mlock_munlock_roundtrip_all_tiers() {
    let body = r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let locked = std.mem.mlock(m, 0, 4096)
    assert(locked == 0 or locked == -1 or locked == -12)
    let unlocked = std.mem.munlock(m, 0, 4096)
    assert(unlocked == 0 or unlocked == -1 or unlocked == -12)
    assert(std.mem.mlock(m, 1, 4096) == -22)
    assert(std.mem.mlock(m, -1, 4096) == -22)
    assert(std.mem.mlock(m, 4096, 4096) == -22)
    assert(std.mem.mlock(m, 0, 0) == -22)
    assert(std.mem.munlock(m, 0, 100) == -22)
    assert(std.mem.munlock(m, 4096, 4096) == -22)
    assert(cleanup_pages(m, &mut st) == 0)
    return 0
}
"#;
    let source = format!("{CLEANUP_HELPER}\n{body}");
    for tier in TIERS {
        let root = temp_root(&format!("mlock-{tier:?}"));
        run_expect(&source, tier, &root, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Fault injection: EINTR retry policy, ENOSYS/EAGAIN surfacing, short-count
// publication. The first entry of each watched number is cancelled by
// tests/support/linux_alloc_time_fault.py.
// ---------------------------------------------------------------------------

#[test]
fn injected_eintr_enosys_eagain_and_short_counts_all_tiers() {
    // (tag, source, --watch, --inject, expected program exit, report needles)
    let cases: Vec<(&str, String, &str, &str, i32, Vec<&str>)> = vec![
        (
            "preadv-eintr-retries",
            r#"
fn main() -> int {
    let ip:[u8;4]=[u8(101),u8(105),u8(46),u8(100)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let data:[u8;4]=[u8(101),u8(105),u8(110),u8(102)]
    match std.os.write_some(inf, &data, 0, 4) { Err(e)=>return 11, Ok(n)=>{ if n != 4 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    // First entry is cancelled with -EINTR; the offset-based wrapper
    // restarts and the second entry delivers the real bytes.
    match std.os.preadv(r, &mut x, &mut y, 0) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 4 { return 41 } } }
    if x[0] != 101 or x[1] != 105 or x[2] != 110 or x[3] != 102 { return 42 }
    match std.os.close(r) { Err(e)=>return 15, Ok(_)=>{} }
    return 0
}
"#
            .to_string(),
            "295",
            "eintr",
            0,
            vec!["\"295\": 2", "\"injected\": {\"295\": 1}"],
        ),
        (
            "mincore-eintr-retries",
            format!(
                "{CLEANUP_HELPER}\n{}",
                r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let mut vec:[u8;1]=[u8(0);1]
    // The EINTR retry happens inside the host emitter, before the copy-out,
    // so the second entry publishes residency and the caller sees 0.
    let r = std.mem.mincore(m, 0, 4096, &mut vec)
    assert(cleanup_pages(m, &mut st) == 0)
    if r != 0 { return 41 }
    return 0
}
"#
            ),
            "27",
            "eintr",
            0,
            vec!["\"27\": 2", "\"injected\": {\"27\": 1}"],
        ),
        (
            "splice-eintr-no-restart",
            r#"
fn main() -> int {
    let ip:[u8;4]=[u8(115),u8(112),u8(46),u8(100)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    let data:[u8;4]=[u8(115),u8(112),u8(108),u8(116)]
    match std.os.write_some(inf, &data, 0, 4) { Err(e)=>return 11, Ok(n)=>{ if n != 4 { return 12 } } }
    match std.os.close(inf) { Err(e)=>return 13, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 14 }
    let p = std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
    if p.write_end < 0 { return 15 }
    let flags = new SpliceFlags {move:false,nonblocking:false,more:false}
    // A cancelled blocking transfer surfaces -EINTR without a restart:
    // a retry would show calls == 2.
    match std.os.splice(r, SpliceOff::Advance, p.write_end, 4, flags) { Err(e)=>return 0 - e, Ok(_)=>return 41 }
}
"#
            .to_string(),
            "275",
            "eintr",
            4,
            vec!["\"275\": 1", "\"injected\": {\"275\": 1}"],
        ),
        (
            "msync-eintr-no-restart",
            format!(
                "{CLEANUP_HELPER}\n{}",
                r#"
fn main() -> int {
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    // msync has no EINTR retry: the cancelled entry surfaces -4 as-is.
    let r = std.mem.msync(m, 0, 4096, std.mem.MsSync.Sync)
    assert(cleanup_pages(m, &mut st) == 0)
    if r != -4 { return 42 }
    return 0 - r
}
"#
            ),
            "26",
            "eintr",
            4,
            vec!["\"26\": 1", "\"injected\": {\"26\": 1}"],
        ),
        (
            "preadv-enosys-surfaces",
            r#"
fn main() -> int {
    let ip:[u8;4]=[u8(101),u8(110),u8(46),u8(100)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    match std.os.close(inf) { Err(e)=>return 11, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 12 }
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    match std.os.preadv(r, &mut x, &mut y, 0) { Err(e)=>return 0 - e, Ok(_)=>return 41 }
}
"#
            .to_string(),
            "295",
            "rax:-38",
            38,
            vec!["\"295\": 1", "\"injected\": {\"295\": 1}"],
        ),
        (
            "preadv-eagain-surfaces",
            r#"
fn main() -> int {
    let ip:[u8;4]=[u8(101),u8(103),u8(97),u8(105)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    match std.os.close(inf) { Err(e)=>return 11, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 12 }
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    // -EAGAIN is not retried: it surfaces exactly like any other kernel
    // error (exit 11 = -(-11)), with a single syscall entry.
    match std.os.preadv(r, &mut x, &mut y, 0) { Err(e)=>return 0 - e, Ok(_)=>return 41 }
}
"#
            .to_string(),
            "295",
            "rax:-11",
            11,
            vec!["\"295\": 1"],
        ),
        (
            "preadv-short-count-publishes",
            r#"
fn main() -> int {
    let ip:[u8;4]=[u8(115),u8(104),u8(46),u8(100)]
    let inf = std.os.create_new_bytes(&ip).unwrap_or(-1)
    if inf < 0 { return 10 }
    match std.os.close(inf) { Err(e)=>return 11, Ok(_)=>{} }
    let r = std.os.open_bytes(&ip, OpenMode::ReadOnly).unwrap_or(-1)
    if r < 0 { return 12 }
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    // A short transfer is Ok(n): the wrapper publishes the reduced count
    // instead of failing or looping (no buffer content is asserted — the
    // cancelled entry never touched memory).
    match std.os.preadv(r, &mut x, &mut y, 0) { Err(e)=>return 0 - e, Ok(n)=>{ if n != 4 { return 41 } } }
    return 0
}
"#
            .to_string(),
            "295",
            "rax:4",
            0,
            vec!["\"295\": 1"],
        ),
    ];
    for (tag, source, watch, inject, expected_exit, needles) in cases {
        for tier in TIERS {
            let root = temp_root(&format!("{tag}-{tier:?}"));
            let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
                .unwrap_or_else(|e| panic!("{tag} {tier:?}: {e:?}"));
            let exe = root.join(format!("exe-{tier:?}"));
            let report = root.join(format!("report-{tier:?}.json"));
            std::fs::write(&exe, artifact.bytes).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let output = std::process::Command::new("python3")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
                .arg("--watch")
                .arg(watch)
                .arg("--inject")
                .arg(inject)
                .arg(&report)
                .arg(&exe)
                .current_dir(&root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{tag} {tier:?}: harness stdout={:?} stderr={}",
                output.stdout,
                String::from_utf8_lossy(&output.stderr));
            let stats = std::fs::read_to_string(&report).unwrap();
            for needle in needles.iter().chain([format!("\"exit\": {expected_exit}").as_str()].iter()) {
                assert!(stats.contains(needle), "{tag} {tier:?}: {needle} missing in {stats}");
            }
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

/// Every stage-13 local reject is issued under a count-only watch: the
/// watched syscall numbers stay at zero, proving the facade rejected the
/// arguments before any kernel entry.
#[test]
fn local_rejects_issue_no_syscall_all_tiers() {
    let body = r#"
fn main() -> int {
    let fd = -1
    let mut x:[u8;8]=[u8(0);8]
    let mut y:[u8;8]=[u8(0);8]
    let rw = new RwFlags {dsync:false,sync:false,nowait:false}
    let sp = new SpliceFlags {move:false,nonblocking:false,more:false}
    let vmf = new VmspliceFlags {nonblocking:false,gift:false}
    let tf = new TeeFlags {nonblocking:false,more:false}
    match std.os.preadv(fd, &mut x, &mut y, 0) { Err(e)=>{ if e != -9 { return 50 } }, Ok(_)=>return 51 }
    match std.os.pwritev(fd, &x, &y, 0) { Err(e)=>{ if e != -9 { return 52 } }, Ok(_)=>return 53 }
    match std.os.preadv2(fd, &mut x, &mut y, -1, rw) { Err(e)=>{ if e != -9 { return 54 } }, Ok(_)=>return 55 }
    match std.os.pwritev2(fd, &x, &y, -1, rw) { Err(e)=>{ if e != -9 { return 56 } }, Ok(_)=>return 57 }
    match std.os.splice(fd, SpliceOff::Advance, fd, -1, sp) { Err(e)=>{ if e != -9 { return 58 } }, Ok(_)=>return 59 }
    match std.os.vmsplice(fd, &x, vmf) { Err(e)=>{ if e != -9 { return 60 } }, Ok(_)=>return 61 }
    match std.os.tee(fd, fd, -1, tf) { Err(e)=>{ if e != -9 { return 62 } }, Ok(_)=>return 63 }
    // Page rejects run after the mapping exists; asserts keep every path
    // flowing into cleanup_pages so the linear owner is consumed.
    let mut st:[int;1]=[0]
    let m = std.mem.map_pages(4096, &mut st)
    let mut vec:[u8;1]=[u8(0);1]
    let mut wrong:[u8;2]=[u8(0);2]
    assert(std.mem.msync(m, 1, 4096, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, 0, 100, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, -1, 4096, std.mem.MsSync.Sync) == -22)
    assert(std.mem.msync(m, 4096, 4096, std.mem.MsSync.Sync) == -22)
    assert(std.mem.mincore(m, 0, 4096, &mut wrong) == -22)
    assert(std.mem.mincore(m, 1, 4096, &mut vec) == -22)
    assert(std.mem.mincore(m, 0, 100, &mut vec) == -22)
    assert(std.mem.mincore(m, -1, 4096, &mut vec) == -22)
    assert(std.mem.mincore(m, 4096, 4096, &mut vec) == -22)
    assert(std.mem.mlock(m, 1, 4096) == -22)
    assert(std.mem.mlock(m, -1, 4096) == -22)
    assert(std.mem.mlock(m, 4096, 4096) == -22)
    assert(std.mem.mlock(m, 0, 0) == -22)
    assert(std.mem.munlock(m, 1, 4096) == -22)
    assert(std.mem.munlock(m, 4096, 4096) == -22)
    assert(std.mem.munlock(m, 0, 100) == -22)
    assert(cleanup_pages(m, &mut st) == 0)
    return 0
}
"#;
    let source = format!("{CLEANUP_HELPER}\n{body}");
    for tier in TIERS {
        let root = temp_root(&format!("noreject-{tier:?}"));
        let artifact = compile(&source, tier, TargetOs::LinuxX86_64)
            .unwrap_or_else(|e| panic!("{tier:?}: {e:?}"));
        let exe = root.join(format!("exe-{tier:?}"));
        let report = root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new("python3")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/linux_alloc_time_fault.py"))
            .arg("--watch")
            .arg("295,296,327,328,275,278,276,26,27,149,150")
            .arg("--count-only")
            .arg(&report)
            .arg(&exe)
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{tier:?}: harness stdout={:?} stderr={}",
            output.stdout,
            String::from_utf8_lossy(&output.stderr));
        let stats = std::fs::read_to_string(&report).unwrap();
        for nr in ["295", "296", "327", "328", "275", "278", "276", "26", "27", "149", "150"] {
            let needle = format!("\"{nr}\": 0");
            assert!(stats.contains(&needle), "{tier:?}: {needle} missing in {stats}");
        }
        assert!(stats.contains("\"exit\": 0"), "{tier:?}: {stats}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[path = "support/spawn.rs"]
mod spawn;
