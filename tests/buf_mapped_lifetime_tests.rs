#![forbid(unsafe_code)]
//! P1 Buf/Mapped slice: lifetime negatives (decision D3: split from the operand corpus).
//!
//! Source-level misuse of a linear owner or handle is reported by the frontend linearity pass
//! as E0201/E0202. The existing page-mapping tests pin that same pair for use after
//! `protect_pages` and double `unmap_pages`, and these tests follow that pattern. Each
//! violation has a control program that differs only by the violating step; the control must
//! compile. The verifier and the lifetime pass are not changed.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;

/// The cleanup helper from the page-mapping runtime tests: consumes a mapped owner through
/// `unmap_pages` and discharges the failed lane by recursion.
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

fn compile(src: &str) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None)
}

fn expect_ok(name: &str, src: &str) {
    if let Err(e) = compile(src) {
        panic!("{name}: control program rejected: {} ({})", e.title, e.code);
    }
}

fn expect_linear_misuse(name: &str, src: &str) {
    let e = match compile(src) {
        Ok(_) => panic!("{name}: use after consumption must be rejected"),
        Err(e) => e,
    };
    assert!(e.code == "E0201" || e.code == "E0202", "{name}: {} ({})", e.code, e.title);
}

// ---- Mapped owners --------------------------------------------------------------------------

#[test]
fn mapped_control_programs_are_accepted() {
    expect_ok(
        "unmap through cleanup",
        &format!("{CLEANUP}\nfn main() -> int {{\n    let mut s: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut s)\n    return cleanup_pages(m, &mut s)\n}}\n"),
    );
    expect_ok(
        "protect then use the new handle",
        &format!("{CLEANUP}\nfn main() -> int {{\n    let mut s: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut s)\n    let p = std.mem.protect_pages(m, std.mem.PageAccess.Read, &mut s)\n    assert(std.mem.mapped_len(p) == 1)\n    return cleanup_pages(p, &mut s)\n}}\n"),
    );
}

#[test]
fn use_after_unmap_is_rejected() {
    // `mapped_len(m)` borrows the handle that `unmap_pages(m, ..)` consumed.
    expect_linear_misuse(
        "use after unmap",
        "fn main() -> int {\n    let mut s: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut s)\n    let once = std.mem.unmap_pages(m, &mut s)\n    return std.mem.mapped_len(m)\n}\n",
    );
}

#[test]
fn double_unmap_is_rejected() {
    // Same source as the existing page-mapping linear-misuse case.
    expect_linear_misuse(
        "double unmap",
        "fn main() -> int {\n    let mut s: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut s)\n    let once = std.mem.unmap_pages(m, &mut s)\n    let twice = std.mem.unmap_pages(m, &mut s)\n    return 0\n}\n",
    );
}

#[test]
fn old_handle_after_protect_is_rejected() {
    // `protect_pages(m, ..)` consumes `m` and returns a new handle. The existing case pins E0201/E0202.
    expect_linear_misuse(
        "old handle after protect",
        "fn main() -> int {\n    let mut s: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut s)\n    let next = std.mem.protect_pages(m, std.mem.PageAccess.Read, &mut s)\n    return std.mem.mapped_len(m)\n}\n",
    );
}

// ---- Buf owners -----------------------------------------------------------------------------

#[test]
fn buf_control_programs_are_accepted() {
    expect_ok(
        "buf len before free",
        "fn main() -> int {\n    let a = alloc_buf(4)\n    let n = buf_len(a)\n    free_buf(a)\n    return n\n}\n",
    );
}

/// The exact code for these two is not yet confirmed by a run in this sandbox: the expectation
/// is the linear-misuse pair, the same as the mapped owners. Recorded as such in the design note.
#[test]
fn buf_len_after_free_is_rejected() {
    expect_linear_misuse(
        "buf len after free",
        "fn main() -> int {\n    let a = alloc_buf(4)\n    free_buf(a)\n    return buf_len(a)\n}\n",
    );
}

#[test]
fn double_free_is_rejected() {
    expect_linear_misuse(
        "double free",
        "fn main() -> int {\n    let a = alloc_buf(4)\n    free_buf(a)\n    free_buf(a)\n    return 0\n}\n",
    );
}

/// D2: the same owner as source and destination of `buf_copy` is recorded, not claimed as a
/// defence. The test accepts either verdict and prints it, so the gate log holds the verdict.
#[test]
fn bufcopy_with_one_owner_verdict_is_recorded() {
    let src = "fn main() -> int {\n    let a = alloc_buf(4)\n    buf_copy(a, 0, a, 0, 2)\n    free_buf(a)\n    return 0\n}\n";
    match compile(src) {
        Ok(_) => eprintln!("BUFCOPY_SAME_OWNER_VERDICT: accepted"),
        Err(e) => {
            eprintln!("BUFCOPY_SAME_OWNER_VERDICT: rejected code={} title={}", e.code, e.title);
            assert!(e.code == "E0201" || e.code == "E0202" || e.code == "E0901", "BufCopy same owner: {} ({})", e.code, e.title);
        }
    }
}

/// Finding 3 of PR #240: arithmetic in `return` over the result of a `mapped_*` call is
/// rejected on x86-64 with E0901 (the lifetime pass). The documented workaround is to return a
/// local without arithmetic. The violating program is pinned by its verdict; the two controls
/// must compile. The verdict is not changed here.
#[test]
fn return_arithmetic_over_mapped_result_is_e0901() {
    let violating = format!(
        "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    return std.mem.mapped_len(m) + cleanup_pages(m, &mut status)\n}}\n"
    );
    let e = match compile(&violating) {
        Ok(_) => panic!("finding 3: return arithmetic over mapped_len must be rejected (E0901)"),
        Err(e) => e,
    };
    assert_eq!(e.code, "E0901", "finding 3 verdict: {} ({})", e.code, e.title);
    assert!(e.title.contains("lifetime"), "finding 3 verdict title: {}", e.title);

    // Control A (the documented workaround): the mapped result is bound to a local and returned
    // without arithmetic.
    expect_ok(
        "finding 3 workaround: local returned without arithmetic",
        &format!(
            "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    let n = std.mem.mapped_len(m)\n    let r = cleanup_pages(m, &mut status)\n    assert(n == 1)\n    return r\n}}\n"
        ),
    );
    // Control B: arithmetic in `return` over a call result (the shape already used by CLEANUP).
    expect_ok(
        "finding 3 control: arithmetic over a cleanup call result",
        &format!(
            "{CLEANUP}\nfn main() -> int {{\n    let mut status: [int; 1] = [0]\n    let m = std.mem.map_pages(1, &mut status)\n    return cleanup_pages(m, &mut status) + 1\n}}\n"
        ),
    );
}

/// Finding 4 (recorded verdict, not a claim of correctness): a source-level `assert(..)` is accepted
/// by the x86-64 pipeline but the AArch64 cross pipeline reports E0902 with the unsupported-operation
/// title. Pinned so that the cross verdict is visible in the gate log.
#[test]
fn assert_cross_verdict_on_aarch64_is_e0902_pin() {
    let src = "fn main() -> int {\n    assert(true)\n    return 0\n}\n";
    expect_ok("finding 4 control: assert on x86-64", src);
    let e = match golda::compile_source_with_options(
        src,
        TargetOs::LinuxAarch64,
        CpuFeatures::baseline(),
        OptTier::O0,
        None,
    ) {
        Ok(_) => panic!("finding 4: AArch64 verdict for assert is now accepted; re-pin the verdict"),
        Err(e) => e,
    };
    eprintln!("ASSERT_AARCH64_VERDICT: code={} title={}", e.code, e.title);
    assert_eq!(e.code, "E0902", "finding 4 verdict: {} ({})", e.code, e.title);
    assert!(e.title.contains("unsupported"), "finding 4 title: {}", e.title);
}
