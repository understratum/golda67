//! P2 S1 (measurement only): structural verification passes per `golda build`.
//! Gate: a table of passes per compile. No behaviour is asserted beyond the
//! measurement being well-formed (every successful build runs >= 1 pass).
use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use std::path::PathBuf;

fn corpus() -> Vec<(String, String)> {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut out = Vec::new();
    for t in ["fib", "sort", "search", "arx"] {
        let path = format!("{root}/benchmarks/o2_harness/tasks/{t}/golda.gld");
        out.push((t.to_string(), std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))));
    }
    let inline: [(&str, &str); 5] = [
        ("chain", "fn f2(n:int)->int{return n+2}\nfn f1(n:int)->int{return f2(n)+1}\nfn main()->int{return f1(3)}\n"),
        ("order_fwd", "fn helper(x:int)->int{return x*3+1}\nfn main()->int{return helper(2)+helper(5)}\n"),
        ("pure_loop", "pure fn sq(x:int)->int{return x*x}\nfn main()->int{\nlet mut s=0\nlet mut i=0\nwhile i<20 {\ns=s+sq(i)\ni=i+1\n}\nreturn s\n}\n"),
        ("ct_seed_then_lazy", "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(2, x) }\nfn lazy(x: int) -> int { return @add(2, x) }\nfn main() -> int { return seed(3) * 100 + lazy(4) }\n"),
        ("ct_lazy_then_seed", "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn lazy(x: int) -> int { return @add(2, x) }\nfn seed(x: int) -> int { return @add(2, x) }\nfn main() -> int { return lazy(4) * 100 + seed(3) }\n"),
    ];
    for (n, s) in inline {
        out.push((n.to_string(), s.to_string()));
    }
    out
}

/// Pinned structural passes per `golda build` (measured in CI, N=5 identical runs,
/// per-site attribution in the probe run). Sites in tiers.rs / lib.rs / trust.rs:
///   O0 = 2: tiers.rs:483 (mandatory entry verify) + lib.rs:348 (VerifiedRevision::new).
///   O1 = 6: O0 + four unconditional verifies after phase B (596), phase C (644),
///           phase D (652) and the final verify after phase E (670).
///   O2 = 6: O1 unchanged; tiers.rs:578 (after supercompile) runs only when
///           supercompile changed the SIR, which happens for `arx` only (+1 -> 7).
///   O3 = 8: O2 + 2 from trust::check_function_capsule (translation validation,
///           tiers.rs:660) on every build; `arx` also has the 578 pass (-> 9).
fn expected_passes(name: &str, tier: OptTier) -> usize {
    let base = match tier {
        OptTier::O0 => 2,
        OptTier::O1 => 6,
        OptTier::O2 => 6,
        OptTier::O3 => 8,
        other => panic!("no pin for tier {other:?}"),
    };
    let supercompile_changed = name == "arx" && matches!(tier, OptTier::O2 | OptTier::O3);
    base + usize::from(supercompile_changed)
}

#[test]
fn p2_structural_passes_per_build() {
    let dir: PathBuf = std::env::temp_dir().join(format!("p2_s1_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut rows = 0usize;
    for (name, src) in corpus() {
        let input = dir.join(format!("{name}.gld"));
        std::fs::write(&input, &src).unwrap();
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let out = dir.join(format!("{name}.{tier:?}.bin"));
            let before = golda::sir_verify::structural_pass_count();
            let result = golda::compile_file_to_path_with_symbols(&input, &out, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None, false);
            let passes = golda::sir_verify::structural_pass_count() - before;
            let status = match &result {
                Ok(a) => format!("ok bytes={}", a.bytes.len()),
                Err(e) => format!("err {}", &e[..e.len().min(60)].replace('\n', " ")),
            };
            println!("P2SCAN program={name} tier={tier:?} passes={passes} {status}");
            assert!(result.is_ok(), "P2 S1 corpus build must succeed: {name} {tier:?}: {status}");
            assert_eq!(
                passes,
                expected_passes(&name, tier),
                "P2 S1 structural-pass pin moved: {name} {tier:?}"
            );
            rows += 1;
        }
    }
    println!("P2SCAN_ROWS={rows}");
    let _ = std::fs::remove_dir_all(&dir);
}

// TEMP P2 attribution probe (removed by cleanup commit): runs every corpus build
// with P2_TRACE set and prints where each structural pass was started from.
#[test]
fn p2_trace_attribution() {
    if std::env::var_os("P2_TRACE_RUN").is_none() {
        return;
    }
    std::env::set_var("P2_TRACE", "1");
    let dir: PathBuf = std::env::temp_dir().join(format!("p2_trace_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src) in corpus() {
        let input = dir.join(format!("{name}.gld"));
        std::fs::write(&input, &src).unwrap();
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let out = dir.join(format!("{name}.{tier:?}.bin"));
            println!("P2TRACE_BUILD program={name} tier={tier:?}");
            let _ = golda::compile_file_to_path_with_symbols(&input, &out, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None, false);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
