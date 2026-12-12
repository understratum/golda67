//! Synthetic frontend benchmark for lazy-body scanning and materialization.
//! Run with `cargo run --release --example lazy_analysis_bench -- unused|called`.
//! Measures frontend compilation only; this is not an application benchmark.
use golda::ast::TargetOs;
use golda::frontend::SinglePassCompiler;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "unused".to_string());
    assert!(mode == "unused" || mode == "called", "expected unused or called");
    let mut src = String::new();
    for i in 0..400 {
        src.push_str(&format!("fn func_{i}(x: int) -> int {{ let mut y = x + 1; if y > 3 {{ y += 2 }} return y }}\n"));
    }
    src.push_str("fn main() -> int { let mut total = 0;\n");
    if mode == "called" {
        for i in 0..400 { src.push_str(&format!("total += func_{i}(1);\n")); }
    }
    src.push_str("return total }\n");
    // Warm up once; each timed run uses a new compiler and identical source.
    let run = || SinglePassCompiler::new(black_box(&src), TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    black_box(run());
    let mut samples = Vec::new();
    let mut functions = 0;
    for _ in 0..7 {
        let start = Instant::now();
        let program = run();
        let elapsed = start.elapsed();
        functions = program.funcs.len();
        black_box(program);
        samples.push(elapsed.as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    println!("{mode}: {} bytes, {functions} SIR functions, median {:.3} ms (min {:.3}, max {:.3})", src.len(), samples[3], samples[0], samples[6]);
}
