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

/// Pinned structural passes per `golda build`. P2 S3 (handoff): the optimizer's
/// final structural pass now supplies the revision, so `VerifiedRevision::new`
/// (lib.rs, formerly a second pass) is gone on the budget-free path.
/// Per-site sites after S3, in tiers.rs / trust.rs:
///   O0 = 1: tiers.rs:483 (mandatory entry verify; also the handoff facts).
///   O1 = 5: entry (483) + phase-B 596, phase-C 644, phase-D 652 and the final
///           pass after phase E (670, the handoff source). Pre-S3 added lib.rs:348.
///   O2 = 5: O1 unchanged; tiers.rs:578 (after supercompile) runs only when
///           supercompile changed the SIR, which happens for `arx` only (+1 -> 6).
///   O3 = 7: O2 + 2 from trust::check_function_capsule (translation validation,
///           tiers.rs:660) on every build; `arx` also has the 578 pass (-> 8).
/// Pre-S3 values (measured, CI N=5): O0 2, O1 6, O2 6 (arx 7), O3 8 (arx 9).
/// The delta of each tier is exactly the removed lib.rs:348 pass.
fn expected_passes(name: &str, tier: OptTier) -> usize {
    let base = match tier {
        OptTier::O0 => 1,
        OptTier::O1 => 5,
        OptTier::O2 => 5,
        OptTier::O3 => 7,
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
    let mut mismatches: Vec<String> = Vec::new();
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
            if passes != expected_passes(&name, tier) {
                mismatches.push(format!("{name} {tier:?}: measured {passes}, pinned {}", expected_passes(&name, tier)));
            }
            rows += 1;
        }
    }
    println!("P2SCAN_ROWS={rows}");
    let _ = std::fs::remove_dir_all(&dir);
    // All rows are measured and printed first; the pin check runs over the full table.
    assert!(mismatches.is_empty(), "P2 S1 structural-pass pins moved:\n{}", mismatches.join("\n"));
}
