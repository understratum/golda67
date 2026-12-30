//! P2 S3: the budget-free compile path publishes the optimizer's final structural
//! facts instead of running a second structural pass. The published stats must
//! equal a fresh structural pass over the very program the artifact carries.
use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::verified::VerifiedRevision;
use std::path::PathBuf;

fn sources() -> Vec<(String, String)> {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut out = Vec::new();
    for t in ["fib", "sort", "search", "arx"] {
        let path = format!("{root}/benchmarks/o2_harness/tasks/{t}/golda.gld");
        out.push((t.to_string(), std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))));
    }
    out.push((
        "chain".to_string(),
        "fn f2(n:int)->int{return n+2}\nfn f1(n:int)->int{return f2(n)+1}\nfn main()->int{return f1(3)}\n".to_string(),
    ));
    out
}

#[test]
fn handoff_stats_equal_a_fresh_structural_pass_on_every_tier() {
    let dir: PathBuf = std::env::temp_dir().join(format!("p2_s3_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src) in sources() {
        let input = dir.join(format!("{name}.gld"));
        std::fs::write(&input, &src).unwrap();
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let out = dir.join(format!("{name}.{tier:?}.bin"));
            let artifact = golda::compile_file_to_path_with_symbols(
                &input, &out, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None, false,
            )
            .unwrap_or_else(|e| panic!("build {name} {tier:?}: {e}"));
            let fresh = VerifiedRevision::new(artifact.program.clone())
                .unwrap_or_else(|e| panic!("fresh verify {name} {tier:?}: {e:?}"));
            assert_eq!(
                format!("{:?}", artifact.verification_stats),
                format!("{:?}", fresh.borrowed().stats()),
                "handoff stats differ from a fresh pass: {name} {tier:?}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
