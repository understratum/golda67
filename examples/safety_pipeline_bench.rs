//! Whole compiler A/B benchmark, std only; never disables safety gates.
//! Build this same driver against both revisions, then:
//! cargo run --release --example safety_pipeline_bench -- /path/to/baseline-driver
//! Output is raw CSV. Alternate AB/BA ordering; each worker is a fresh process.
//! `cold` means process/cache cold, NOT an OS page-cache flush.
//! Worker rows append reproducible VerificationStats counters and the
//! incremental cache-hit count, both taken from the public compile API:
//! stats from `BuildArtifact.verification_stats` (the verified revision's
//! own VerificationStats, no repeat verification) and cache hits from
//! `BuildArtifact.program.report.incremental_cache_hits` (`SuperoptReport`).
//! No safety gate is disabled by this instrumentation.
use golda::ast::{OptTier,TargetOs};
use golda::cpu::CpuFeatures;
use std::{process::Command,time::Instant};

fn source(case:&str)->String {
    match case {
        "tiny"=>"fn main() -> int { return 7 }".to_owned(),
        "linear128"=> {
            let mut s="pure fn work(a: int) -> int { let v0 = a\n".to_owned();
            for i in 1..=128 { s.push_str(&format!("let v{i} = v{} ^ {i}\n",i-1)); }
            s.push_str("return v128 }\nfn main() -> int { return work(black_box(7)) }");s
        }
        "calls32"=> {
            let mut s=String::new();
            for i in 0..32 { s.push_str(&format!("pure fn f{i}(x: int) -> int {{ return x ^ {i} }}\n")); }
            s.push_str("fn main() -> int { let mut x = black_box(7)\n");
            for i in 0..32 { s.push_str(&format!("x = f{i}(x)\n")); }
            s.push_str("return x }");s
        }
        _=>panic!("unknown fixture"),
    }
}
fn peak_rss_kib()->Option<u64> {
    // Linux process high-water mark, not live allocations or per-compile delta.
    let text=std::fs::read_to_string("/proc/self/status").ok()?;
    text.lines().find(|l|l.starts_with("VmHWM:"))?.split_whitespace().nth(1)?.parse().ok()
}
fn worker(case:&str,tier:&str,state:&str) {
    let src=source(case);
    let tier=match tier { "O0"=>OptTier::O0,"O2"=>OptTier::O2,_=>panic!("unknown tier") };
    let compile=||golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).expect("benchmark fixture must compile with mandatory safety gates");
    if state=="warm" { std::hint::black_box(compile()); }
    let iterations=if state=="warm" { 10 } else { 1 };
    for _ in 0..iterations {
        let start=Instant::now();
        let art=compile();
        let nanos=start.elapsed().as_nanos();
        // Counters come straight from the compile API result: the verified
        // revision's VerificationStats plus the report's cache-hit count.
        let stats=art.verification_stats;
        println!("{nanos},{},{},{},{},{},{},{},{},{}",
            peak_rss_kib().map_or(String::new(),|n|n.to_string()),art.bytes.len(),
            stats.functions,stats.expressions,stats.statements,stats.cfg_terms,
            stats.signature_lookups,stats.max_pending,
            art.program.report.incremental_cache_hits);
        std::hint::black_box(art);
    }
}
fn main() {
    let args:Vec<_>=std::env::args().collect();
    if args.get(1).map(String::as_str)==Some("--worker") {
        assert_eq!(args.len(),5);worker(&args[2],&args[3],&args[4]);return;
    }
    let current=std::env::current_exe().unwrap();
    let baseline=args.get(1).map(std::path::PathBuf::from);
    println!("revision,case,tier,state,round,iteration,pipeline_ns,process_peak_rss_kib,code_bytes,stats_functions,stats_expressions,stats_statements,stats_cfg_terms,stats_signature_lookups,stats_max_pending,cache_hits,worker_wall_ns");
    for round in 0..11 {
        for case in ["tiny","linear128","calls32"] {
            for tier in ["O0","O2"] {
                for state in ["cold","warm"] {
                    let mut builds=vec![("candidate",current.as_path())];
                    if let Some(ref path)=baseline { builds.push(("baseline",path.as_path())); }
                    if round%2!=0 { builds.reverse(); }
                    for (revision,exe) in builds {
                        let start=Instant::now();
                        let output=Command::new(exe).args(["--worker",case,tier,state]).output().expect("start benchmark worker");
                        let wall=start.elapsed().as_nanos();
                        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
                        for (iteration,row) in String::from_utf8(output.stdout).unwrap().lines().enumerate() {
                            println!("{revision},{case},{tier},{state},{round},{iteration},{row},{wall}");
                        }
                    }
                }
            }
        }
    }
}
