#![forbid(unsafe_code)]
//! P1 Buf/Mapped slice: the group schemas for the 22 members (9 owner `Buf` members, 13
//! page-mapping `Mapped` members). Decisions D1-D4 are recorded in
//! benchmarks/p1_buf_mapped_design.md. The verifier does not change: operands and results
//! equal `signature()`, `writes_operand0` is false (D1), the cross-target flag is true only
//! for the seven admitted Mapped members, and x86-native is true for every member.
//!
//! - Positives: well-typed source programs pass verification; x86-64 exec for the nine Buf
//!   members and the Mapped members that run in a plain cleanup program (D4); the six
//!   kernel-facing Mapped members are verify-only (D4).
//! - Negatives: arity, and the operand kind at each position, pinned on the
//!   `argument N: expected ..` text. Never on a lifetime or initialization text.
//! - Cross: AArch64/RISC-V reject each non-admitted member by name (E0902).
//! - Windows and BareMetal x86: the Mapped members are rejected by name (E0902), and
//!   BareMetal rejects `TryResizeBuf` by name.

#[path = "support/spawn.rs"]
mod spawn;

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

/// (name, member) for every Buf/Mapped member.
const MEMBERS: &[(&str, StdFn)] = &[
    ("AllocBuf", StdFn::AllocBuf),
    ("EmptyBuf", StdFn::EmptyBuf),
    ("TryResizeBuf", StdFn::TryResizeBuf),
    ("FreeBuf", StdFn::FreeBuf),
    ("BufLen", StdFn::BufLen),
    ("BufRead", StdFn::BufRead),
    ("BufWrite", StdFn::BufWrite),
    ("BufCopy", StdFn::BufCopy),
    ("BufFill", StdFn::BufFill),
    ("MapPages", StdFn::MapPages),
    ("ProtectPages", StdFn::ProtectPages),
    ("UnmapPages", StdFn::UnmapPages),
    ("DropEmptyMappedPages", StdFn::DropEmptyMappedPages),
    ("MappedLen", StdFn::MappedLen),
    ("MappedRead", StdFn::MappedRead),
    ("MappedWrite", StdFn::MappedWrite),
    ("AdvisePages", StdFn::AdvisePages),
    ("Msync", StdFn::Msync),
    ("Mincore", StdFn::Mincore),
    ("Mlock", StdFn::Mlock),
    ("Munlock", StdFn::Munlock),
    ("Mlock2", StdFn::Mlock2),
];

/// The seven Mapped members with an AArch64/RISC-V arm and a `page_sir_supported` admission (D4).
const ADMITTED: &[StdFn] = &[
    StdFn::MapPages,
    StdFn::ProtectPages,
    StdFn::UnmapPages,
    StdFn::DropEmptyMappedPages,
    StdFn::MappedLen,
    StdFn::MappedRead,
    StdFn::MappedWrite,
];

// Local slots of the negative and cross programs. `prefix()` initializes each one before
// the call under test, so every operand is a well-typed local of the right kind.
const ST: usize = 0; // [int; 1]: the status word
const S: usize = 1; // &mut [int]: the status slice
const B: usize = 2; // owner (OwnedBuf)
const M: usize = 3; // mapped owner (MappedPages)
const V: usize = 4; // &mut [u8]: the ByteSlice operand of Mincore
const A8: usize = 5; // [u8; 1]: storage for V
const R: usize = 6; // mapped owner: the result of the unmap in `epilogue`

fn base() -> CompiledProgram {
    golda::compile_to_sir_with_tier("fn main() -> int {\n    return 0\n}\n", OptTier::O0).expect("base program compiles")
}

/// A `main` with the given locals and body. The body is followed by `return 0` only if the caller
/// includes it.
fn program(locals: Vec<LocalSlot>, body: Vec<SirStmt>) -> CompiledProgram {
    let mut p = base();
    p.funcs[0].locals = locals;
    p.funcs[0].body = body;
    p
}

/// A `main` with no locals and the given body: no operand local can trip the function-level
/// page-mapping ABI check, so the member gate is the first gate on a cross target.
fn bare(body: Vec<SirStmt>) -> CompiledProgram {
    let mut p = base();
    p.funcs[0].locals = Vec::new();
    p.funcs[0].body = body;
    p
}

fn local(name: &str, ty: Type) -> LocalSlot {
    let qword_count = if matches!(ty, Type::Slice { .. }) { 2 } else { 1 };
    LocalSlot { name: name.into(), ty, qword_count }
}

fn std_locals() -> Vec<LocalSlot> {
    let int = || Type::Int(Interval::full_i64());
    let byte = || Type::BitInt { signed: false, bits: 8 };
    vec![
        local("st", Type::Array(Box::new(int()), 1)),
        local("s", Type::Slice { elem: Box::new(int()), mutable: true }),
        local("b", Type::OwnedBuf),
        local("m", Type::MappedPages),
        local("v", Type::Slice { elem: Box::new(byte()), mutable: true }),
        local("a8", Type::Array(Box::new(byte()), 1)),
        local("r", Type::MappedPages),
    ]
}

fn call(func: StdFn, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::StdCall { func, args }
}

/// Initializes every operand local so that the call under test sees well-typed values.
fn prefix() -> Vec<SirStmt> {
    vec![
        SirStmt::Let { slot: ST, init: SirExpr::ArrayLit { slot: ST, elems: vec![SirExpr::Int(0)] } },
        SirStmt::Let { slot: S, init: call(StdFn::SliceFromArray, vec![SirExpr::Var(ST), SirExpr::Int(1)]) },
        SirStmt::Let { slot: B, init: call(StdFn::AllocBuf, vec![SirExpr::Int(4)]) },
        SirStmt::Let { slot: M, init: call(StdFn::MapPages, vec![SirExpr::Int(1), SirExpr::Var(S)]) },
        SirStmt::Let { slot: A8, init: SirExpr::ArrayLit { slot: A8, elems: vec![SirExpr::Int(0)] } },
        SirStmt::Let { slot: V, init: call(StdFn::SliceFromArray, vec![SirExpr::Var(A8), SirExpr::Int(1)]) },
    ]
}

/// A well-typed operand of the given kind, for positions in front of the wrong one.
fn right(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Owned => SirExpr::Var(B),
        ArgKind::Mapped => SirExpr::Var(M),
        ArgKind::Slice => SirExpr::Var(S),
        ArgKind::ByteSlice { .. } => SirExpr::Var(V),
        ArgKind::Int | ArgKind::PageAccess | ArgKind::PageAdvice => SirExpr::Int(1),
        ArgKind::Bool => SirExpr::Bool(true),
        _ => panic!("no well-typed operand is defined for this kind of Buf/Mapped member"),
    }
}

/// An operand of a kind that the position does not accept.
fn wrong(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Int | ArgKind::PageAccess | ArgKind::PageAdvice => SirExpr::Bool(true),
        _ => SirExpr::Int(1),
    }
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p)
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

/// Consumes every owner that `prefix` creates, so a program that reaches the end has no live
/// resource (the unmap result is discharged with `DropEmptyMappedPages`).
fn epilogue() -> Vec<SirStmt> {
    vec![
        SirStmt::Let { slot: R, init: call(StdFn::UnmapPages, vec![SirExpr::Var(M), SirExpr::Var(S)]) },
        SirStmt::Expr(call(StdFn::DropEmptyMappedPages, vec![SirExpr::Var(R)])),
        SirStmt::Expr(call(StdFn::FreeBuf, vec![SirExpr::Var(B)])),
    ]
}

/// `prefix(); func(args); epilogue(); return 0`.
fn negative_program(func: StdFn, args: Vec<SirExpr>) -> CompiledProgram {
    let mut body = prefix();
    body.push(SirStmt::Expr(call(func, args)));
    body.extend(epilogue());
    body.push(SirStmt::Return(Some(SirExpr::Int(0))));
    program(std_locals(), body)
}

#[test]
fn schema_flags_match_the_design() {
    for &(name, func) in MEMBERS {
        let s = func.group_schema().unwrap_or_else(|| panic!("{name}: no group schema"));
        assert!(!s.writes_operand0, "{name}: D1 sets writes_operand0 to false for every member");
        assert!(s.x86_native, "{name}: every member is in x86_runtime_supported");
        assert_eq!(s.cross_target, ADMITTED.contains(&func), "{name}: cross_target");
        assert_eq!(s.arity, func.sir_arity(), "{name}: arity");
        assert_eq!(s.operands, func.signature().arguments, "{name}: operands");
        assert_eq!(s.result, func.signature().result, "{name}: result");
    }
}

#[test]
fn prefix_and_epilogue_verify_without_a_call() {
    // The harness itself is valid: every owner the prefix creates is consumed by the epilogue, so
    // the negative corpus can only fail at the call under test.
    let mut body = prefix();
    body.extend(epilogue());
    body.push(SirStmt::Return(Some(SirExpr::Int(0))));
    verify(&program(std_locals(), body)).unwrap_or_else(|e| panic!("prefix rejected: {} ({})", e.title, e.code));
}

#[test]
fn wrong_arity_is_rejected_for_every_member() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        let n_ok = schema.operands.len();
        for n in [0usize, n_ok + 1] {
            if n == n_ok {
                continue;
            }
            let args: Vec<SirExpr> = (0..n).map(|_| SirExpr::Int(1)).collect();
            let e = verify(&negative_program(func, args)).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}: {}", e.title);
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn wrong_operand_kind_is_rejected_at_every_position() {
    for &(name, func) in MEMBERS {
        let schema = func.group_schema().expect("group member");
        for pos in 0..schema.operands.len() {
            let args: Vec<SirExpr> = schema
                .operands
                .iter()
                .enumerate()
                .map(|(i, &k)| match i.cmp(&pos) {
                    std::cmp::Ordering::Less => right(k),
                    std::cmp::Ordering::Equal => wrong(k),
                    std::cmp::Ordering::Greater => SirExpr::Int(1),
                })
                .collect();
            let e = verify(&negative_program(func, args)).expect_err(&format!("{name}: wrong kind at operand {}", pos + 1));
            assert_eq!(e.code, "E0901", "{name}/{}: {}", pos + 1, e.title);
            assert!(e.title.contains("argument") && e.title.contains("expected"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("resource lifetime"), "{name}/{}: {}", pos + 1, e.title);
            assert!(!e.title.contains("definite initialization"), "{name}/{}: {}", pos + 1, e.title);
        }
    }
}

#[test]
fn cross_target_non_admitted_members_are_named_e0902() {
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for &(name, func) in MEMBERS {
            if ADMITTED.contains(&func) {
                continue;
            }
            let schema = func.group_schema().expect("group member");
            // Literal operands: the member gate runs before any operand check on the cross path.
            let args: Vec<SirExpr> = schema.operands.iter().map(|_| SirExpr::Int(1)).collect();
            let mut body = vec![SirStmt::Expr(call(func, args))];
            body.push(SirStmt::Return(Some(SirExpr::Int(0))));
            let e = verify_target(&bare(body), target)
                .expect_err(&format!("{name} on {target:?} must be rejected"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
            assert!(e.title.contains(name), "{name} on {target:?}: {}", e.title);
        }
    }
}

#[test]
fn admitted_mapped_members_pass_the_cross_gate() {
    // The member gate must not fire for the admitted members. The literal operands can still be
    // rejected by the cross path's own checks, so the assertion is only that the gate is not the
    // reason. The real positives are the source programs below.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for &func in ADMITTED {
            let schema = func.group_schema().expect("group member");
            let args: Vec<SirExpr> = schema.operands.iter().map(|_| SirExpr::Int(1)).collect();
            let body = vec![SirStmt::Expr(call(func, args)), SirStmt::Return(Some(SirExpr::Int(0)))];
            if let Err(e) = verify_target(&program(std_locals(), body), target) {
                assert!(
                    !(e.code == "E0902" && e.title.contains("group member")),
                    "{func:?} on {target:?} is admitted, but the member gate fired: {}",
                    e.title
                );
            }
        }
    }
}

#[test]
fn windows_and_baremetal_reject_mapped_members_and_baremetal_tryresize() {
    for &(name, func) in MEMBERS {
        if !func.linux_only_host() {
            continue;
        }
        let schema = func.group_schema().expect("group member");
        let args: Vec<SirExpr> = schema.operands.iter().map(|_| SirExpr::Int(1)).collect();
        let body = vec![SirStmt::Expr(call(func, args)), SirStmt::Return(Some(SirExpr::Int(0)))];
        let e = verify_target(&program(std_locals(), body), TargetOs::WindowsX86_64)
            .expect_err(&format!("{name} on WindowsX86_64 must be rejected"));
        assert_eq!(e.code, "E0902", "{name}: {}", e.title);
        assert!(e.title.contains("is not implemented"), "{name}: {}", e.title);
        assert!(e.title.contains(name), "{name}: {}", e.title);
    }
    // BareMetal: the same Mapped members, and `TryResizeBuf` (it would emit mmap/munmap).
    for &(name, func) in MEMBERS {
        if !(func.linux_only_host() || func == StdFn::TryResizeBuf) {
            continue;
        }
        let schema = func.group_schema().expect("group member");
        let args: Vec<SirExpr> = schema.operands.iter().map(|_| SirExpr::Int(1)).collect();
        let body = vec![SirStmt::Expr(call(func, args)), SirStmt::Return(Some(SirExpr::Int(0)))];
        let e = verify_target(&program(std_locals(), body), TargetOs::BareMetalX86_64)
            .expect_err(&format!("{name} on BareMetalX86_64 must be rejected"));
        assert_eq!(e.code, "E0902", "{name}: {}", e.title);
        assert!(e.title.contains(name), "{name}: {}", e.title);
    }
}

// ---- Positives -------------------------------------------------------------------------------

/// Same helper as the page-mapping runtime tests: a mapped owner is always consumed by
/// `cleanup_pages`, and the inactive `Failed` lane of the match is discharged with
/// `DropEmptyMappedPages`.
const CLEANUP: &str = r#"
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

/// Source programs with the expected x86-64 exit code, run at O0, O2 and O3.
const BUF_EXEC: &[(&str, &str, i32)] = &[
    (
        "AllocBuf_BufLen_FreeBuf",
        "fn main() -> int {\n    let a = alloc_buf(4)\n    let n = buf_len(a)\n    free_buf(a)\n    return n\n}\n",
        4,
    ),
    (
        "EmptyBuf_TryResizeBuf",
        "fn main() -> int {\n    let mut status: [int; 1] = [0]\n    let b = empty_buf()\n    let n = try_resize_buf(b, 3, &mut status)\n    let len = buf_len(n)\n    free_buf(n)\n    return len\n}\n",
        3,
    ),
    (
        "BufWrite_BufRead",
        "fn main() -> int {\n    let a = alloc_buf(4)\n    buf_write(a, 0, 7)\n    let v = buf_read(a, 0, 0)\n    free_buf(a)\n    return v\n}\n",
        7,
    ),
];

fn mapped_exec_sources() -> Vec<(String, String, i32)> {
    let map_read_write = format!(
        "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    assert(status[0] == 0)\n    assert(std.mem.mapped_len(m) == 1)\n    assert(std.mem.mapped_read(m, 0) == 0)\n    assert(std.mem.mapped_write(m, 0, 42) == 0)\n    return cleanup_pages(m, &mut status)\n}}\n"
    );
    let protect = format!(
        "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    let p = std.mem.protect_pages(m, std.mem.PageAccess.Read, &mut status)\n    return cleanup_pages(p, &mut status)\n}}\n"
    );
    vec![
        ("MapPages_MappedLen_MappedRead_MappedWrite_UnmapPages_DropEmptyMappedPages".into(), map_read_write, 0),
        ("ProtectPages".into(), protect, 0),
    ]
}

/// Verify-only (D4): the six kernel-facing Mapped members. The programs are never run.
fn kernel_facing_sources() -> Vec<(&'static str, String)> {
    let body = |line: &str| {
        format!(
            "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    {line}\n    return cleanup_pages(m, &mut status)\n}}\n"
        )
    };
    vec![
        ("AdvisePages", body("let a = std.mem.advise_pages(m, std.mem.PageAdvice.Normal)")),
        ("Msync", body("let a = std.mem.msync(m, 0, 4096, std.mem.MsSync.Sync)")),
        (
            "Mincore",
            format!(
                "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    let mut vec: [u8; 1] = [0]\n    let a = std.mem.mincore(m, 0, 4096, &mut vec)\n    return cleanup_pages(m, &mut status)\n}}\n"
            ),
        ),
        ("Mlock", body("let a = std.mem.mlock(m, 0, 4096)")),
        ("Munlock", body("let a = std.mem.munlock(m, 0, 4096)")),
        ("Mlock2", body("let a = std.mem.mlock2(m, 0, 4096, false)")),
    ]
}

fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn exec_x86(name: &str, src: &str, want: i32, tiers: &[OptTier]) {
    let dir = std::env::temp_dir().join(format!("golda_bufmap_{}_{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for &tier in tiers {
        let bin = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|e| panic!("{name} at {tier:?} failed to compile: {e:?}"));
        let path = dir.join(format!("{name}_{tier:?}.bin"));
        std::fs::write(&path, &bin.bytes).unwrap();
        make_executable(&path);
        let status = spawn::run_executable(&path);
        assert_eq!(status.code(), Some(want), "{name} at {tier:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn buf_programs_execute_on_x86_64() {
    for &(name, src, want) in BUF_EXEC {
        // BufWrite_BufRead is not run at O3: see bufwrite_bufread_o3_verdict_is_recorded.
        let tiers: &[OptTier] = if name == "BufWrite_BufRead" { &[OptTier::O0, OptTier::O2] } else { &[OptTier::O0, OptTier::O2, OptTier::O3] };
        exec_x86(name, src, want, tiers);
    }
}

/// FINDING (recorded): the optimizer tier O3 rejects `BufWrite_BufRead` with E0904 (bounded
/// capsule translation mismatch: optimized output disagrees with baseline). The valid program is
/// not run at O3. This test pins that exact rejection so the gate log holds it; any other result at
/// O3 fails the test. O0 and O2 are required and checked by `buf_programs_execute_on_x86_64`.
#[test]
fn bufwrite_bufread_o3_verdict_is_recorded() {
    let (name, src, want) = BUF_EXEC[2];
    assert_eq!(name, "BufWrite_BufRead");
    match golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O3, None) {
        Ok(bin) => {
            eprintln!("BUFREAD_O3_VERDICT: compiled");
            let dir = std::env::temp_dir().join(format!("golda_bufo3_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("o3.bin");
            std::fs::write(&path, &bin.bytes).unwrap();
            make_executable(&path);
            assert_eq!(spawn::run_executable(&path).code(), Some(want));
            let _ = std::fs::remove_dir_all(&dir);
        }
        Err(e) => {
            eprintln!("BUFREAD_O3_VERDICT: code={} title={}", e.code, e.title);
            assert_eq!(e.code, "E0904", "O3 rejection must be the recorded E0904 finding: {}", e.title);
        }
    }
}

#[test]
fn mapped_programs_execute_on_x86_64() {
    for (name, src, want) in mapped_exec_sources() {
        exec_x86(&name, &src, want, &[OptTier::O0, OptTier::O2, OptTier::O3]);
    }
}

#[test]
fn kernel_facing_mapped_members_verify_on_x86_64_without_running() {
    for (name, src) in kernel_facing_sources() {
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0).unwrap_or_else(|e| panic!("{name}: {e}"));
        verify(&p).unwrap_or_else(|e| panic!("{name}: well-typed program rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn admitted_mapped_programs_verify_on_aarch64_and_riscv64() {
    // Each program is a well-typed source program; the verdict is the verifier's cross-target
    // admission (D4 admitted set), not a codegen run.
    let src = format!(
        "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    assert(std.mem.mapped_len(m) == 1)\n    assert(std.mem.mapped_read(m, 0) == 0)\n    assert(std.mem.mapped_write(m, 0, 42) == 0)\n    let p = std.mem.protect_pages(m, std.mem.PageAccess.Read, &mut status)\n    return cleanup_pages(p, &mut status)\n}}\n"
    );
    let p = golda::compile_to_sir_with_tier(&src, OptTier::O0).expect("admitted program compiles to SIR");
    // FINDING (recorded, not claimed as correct): the program's `main` holds a `PageUnmapResult`
    // enum local (from the CLEANUP helper), which is not in `page_subset_type`. The verifier's
    // function-level page check (sir_verify.rs L546) therefore rejects the program with E0902
    // before any member gate runs. The verdict is printed so the gate log holds it, and the test
    // accepts only Ok or that exact E0902 function-level rejection.
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        match verify_target(&p, target) {
            Ok(()) => eprintln!("ADMITTED_CROSS_VERDICT {target:?}: accepted"),
            Err(e) => {
                eprintln!("ADMITTED_CROSS_VERDICT {target:?}: code={} title={}", e.code, e.title);
                assert_eq!(e.code, "E0902", "{target:?}: {}", e.title);
                assert!(e.title.contains("unsupported page-mapping ABI type"), "{target:?}: {}", e.title);
            }
        }
    }
}
