//! Reproducible, std-only microbenchmark. No correctness gates are disabled.
//! cargo run --release --example safety_bench
use golda::ast::OptTier;
use std::hint::black_box;
use std::time::Instant;

fn corpus() -> Vec<(&'static str, String)> {
    let tiny = "fn main() -> int { return 7 }".to_string();
    let mut linear = "pure fn work(a: int) -> int { let v0 = a\n".to_string();
    for i in 1..=1000 { linear.push_str(&format!("let v{i} = v{} ^ {i}\n", i-1)); }
    linear.push_str("return v1000 }\nfn main() -> int { return work(7) }");
    let mut calls = String::new();
    for i in 0..128 { calls.push_str(&format!("pure fn f{i}(a: int) -> int {{ return a ^ {i} }}\n")); }
    calls.push_str("fn main() -> int {\n");
    for i in 0..128 { calls.push_str(&format!("let v{i} = f{i}({i})\n")); }
    calls.push_str("return v127 }");
    // Constant pure calls above can fold in the frontend. Keep that directory
    // fixture, and add a distinct case whose calls are definitely retained.
    let mut retained=calls.clone();
    for i in 0..128 { retained=retained.replace(&format!("= f{i}({i})"),&format!("= f{i}(black_box({i}))")); }
    vec![("tiny", tiny), ("linear1000", linear), ("functions128", calls), ("calls128", retained)]
}
fn main() {
    println!("case,iterations,samples,p50_ns,p95_ns,functions,expressions,statements,signature_lookups,max_pending");
    for (name, source) in corpus() {
        let program = golda::compile_to_sir_with_tier(&source, OptTier::O0).unwrap();
        let stats=golda::sir_verify::verify_program_with_stats(&program).unwrap();
        if name=="calls128" { assert!(stats.signature_lookups>=256,"call fixture must not fold away"); }
        let iterations = if name == "tiny" { 50_000 } else { 500 };
        let mut samples = Vec::new();
        for _ in 0..21 {
            let start = Instant::now();
            for _ in 0..iterations {
                golda::sir_verify::verify_program(black_box(&program)).unwrap();
            }
            samples.push(start.elapsed().as_nanos() / iterations);
        }
        samples.sort_unstable();
        println!("{name},{iterations},{},{},{},{},{},{},{},{}",samples.len(),samples[10],samples[19],
            stats.functions,stats.expressions,stats.statements,stats.signature_lookups,stats.max_pending);
    }
}
