#![forbid(unsafe_code)]
//! R1 slice 3 (C2): runtime-nested input depth boundaries.
//!
//! Measured on #273 (frontend + SIR verifier + native O0/O2 agree; reference
//! side intentionally not pinned, see PR body D2).  Depth past the verifier cap
//! is the input-driven E0905 resource class (decision D1), not E0901.

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;

fn unary_chain(n: usize) -> String {
    format!(
        "fn f() -> int {{\n    return {}black_box(1)\n}}\nfn main() {{ println(f()) }}\n",
        "- ".repeat(n)
    )
}

fn add_chain(n: usize) -> String {
    let terms = vec!["x"; n].join(" + ");
    format!(
        "fn f() -> int {{\n    let x: int = black_box(1)\n    return {terms}\n}}\nfn main() {{ println(f()) }}\n"
    )
}

fn nested_if(n: usize) -> String {
    format!(
        "fn f() -> int {{\n    let x: int = black_box(1)\n{}    return x\n{}    return 0\n}}\nfn main() {{ println(f()) }}\n",
        "    if x == 1 {\n".repeat(n),
        "    }\n".repeat(n)
    )
}

fn nested_calls(n: usize) -> String {
    format!(
        "fn id(v: int) -> int {{\n    return v\n}}\nfn f() -> int {{\n    let x: int = black_box(1)\n    return {}x{}\n}}\nfn main() {{ println(f()) }}\n",
        "id(".repeat(n),
        ")".repeat(n)
    )
}

/// Frontend + verifier verdict (`compile_to_sir_with_tier` runs the verifier).
fn sir_verdict(src: &str) -> Result<(), String> {
    golda::compile_to_sir_with_tier(src, OptTier::O0).map(|_| ())
}

/// Native compile + run; returns the first stdout line on success.
fn native(src: &str, tag: &str, tier: OptTier) -> Result<String, String> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("c2b_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("c2b_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write source");
    let compiled = golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    );
    let result = match compiled {
        Err(e) => Err(e.to_string()),
        Ok(_) => {
            let mut attempt = 0;
            let out = loop {
                match std::process::Command::new(&bin_path).output() {
                    Ok(o) => break o,
                    Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                        attempt += 1;
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(e) => panic!("run {tag}: {e}"),
                }
            };
            Ok(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").to_string())
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    result
}

fn assert_ok(src: &str, tag: &str, expected: &str) {
    assert!(sir_verdict(src).is_ok(), "{tag}: frontend+verifier rejected a valid depth");
    for tier in [OptTier::O0, OptTier::O2] {
        assert_eq!(native(src, tag, tier), Ok(expected.to_string()), "{tag} {tier:?}");
    }
}

fn assert_resource_limit(src: &str, tag: &str) {
    let err = sir_verdict(src).expect_err(&format!("{tag}: over-depth input accepted"));
    assert!(err.contains("E0905"), "{tag}: expected E0905, got {err}");
    assert!(!err.contains("E0901"), "{tag}: depth exhaustion must not be E0901: {err}");
    for tier in [OptTier::O0, OptTier::O2] {
        let err = native(src, tag, tier).expect_err(&format!("{tag} {tier:?}: native accepted"));
        assert!(err.contains("E0905") && !err.contains("E0901"), "{tag} {tier:?}: {err}");
    }
}

#[test]
fn unary_chain_boundary_254_ok_255_resource_limit() {
    // 254 negations of black_box(1): even count, value 1.
    assert_ok(&unary_chain(254), "unary_254", "1");
    assert_resource_limit(&unary_chain(255), "unary_255");
}

#[test]
fn add_chain_boundary_256_ok_257_resource_limit() {
    assert_ok(&add_chain(256), "add_256", "256");
    assert_resource_limit(&add_chain(257), "add_257");
}

#[test]
fn nested_if_boundary_255_ok_256_resource_limit() {
    assert_ok(&nested_if(255), "if_255", "1");
    assert_resource_limit(&nested_if(256), "if_256");
}

#[test]
fn nested_calls_boundary_255_ok_256_resource_limit() {
    assert_ok(&nested_calls(255), "calls_255", "1");
    assert_resource_limit(&nested_calls(256), "calls_256");
}
