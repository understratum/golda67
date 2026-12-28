//! PreparedProgram reuse measurement (integration packet, phase 4).
//! Ignored by default: run manually with
//!   cargo test --release --test p6_prepared_reuse_tests -- --ignored --nocapture
//! Numbers feed benchmarks/p6_prepared_reuse.md.
#![forbid(unsafe_code)]

use golda::ast::OptTier;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::Value;
use std::hint::black_box;
use std::time::Instant;

const SRC: &str = "fn f(n: int) -> int { let mut a: [int; 64] = [0; 64]\nlet mut s = 0\nfor i in 0..64 { a[i] = i * 31 - n\ns = s + a[i] }\nlet b = alloc_buf(16)\nfor i in 0..16 { buf_write(b, i, s + i) }\nlet mut t = 0\nfor i in 0..16 { t = t + buf_read(b, i, 0) }\nfree_buf(b)\nreturn s + t }\nfn main() -> int { return f(0) }";
const FUEL: usize = 1_000_000;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore = "timing measurement; run with --release --ignored --nocapture"]
fn p6_prepared_reuse_measurement() {
    let p = golda::compile_to_sir_with_tier(SRC, OptTier::O0).unwrap();
    let args = [Value::Int(7)];

    // Per-call prepare cost: 5 batches of 100.
    let mut prep_batches = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..100 {
            let vm = PreparedProgram::new(&p).unwrap();
            black_box(&vm);
        }
        prep_batches.push(t.elapsed().as_secs_f64() / 100.0 * 1e6);
    }
    let t_prep = median(prep_batches);

    // Per-call execute cost on a prepared program: 5 batches of 1000.
    let vm = PreparedProgram::new(&p).unwrap();
    let mut scratch = Scratch::default();
    let mut exec_batches = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..1000 {
            let rec = vm.replay_record("f", &args, FUEL, &mut scratch);
            black_box(&rec);
        }
        exec_batches.push(t.elapsed().as_secs_f64() / 1000.0 * 1e6);
    }
    let t_exec = median(exec_batches);

    // End-to-end strategies, median of 5: A = prepare-per-call, B = reuse.
    let n: usize = 300;
    let mut a_batches = Vec::new();
    let mut b_batches = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..n {
            let vm = PreparedProgram::new(&p).unwrap();
            let rec = vm.replay_record("f", &args, FUEL, &mut scratch);
            black_box(&rec);
        }
        a_batches.push(t.elapsed().as_secs_f64() / n as f64 * 1e6);
        let t = Instant::now();
        for _ in 0..n {
            let rec = vm.replay_record("f", &args, FUEL, &mut scratch);
            black_box(&rec);
        }
        b_batches.push(t.elapsed().as_secs_f64() / n as f64 * 1e6);
    }
    let t_a = median(a_batches);
    let t_b = median(b_batches);

    println!("prepared-reuse measurement (medium function: 64-elem array loop + 16-slot heap buffer loop, fuel budget {FUEL})");
    println!("  prepare per call      : {t_prep:.1} us");
    println!("  execute per call      : {t_exec:.1} us");
    println!("  A prepare-per-call    : {t_a:.1} us/call (direct, n={n})");
    println!("  B prepare-once+reuse  : {t_b:.1} us/call (direct, n={n})");
    println!("  prepare share of A    : {:.1}%", 100.0 * t_prep / (t_prep + t_exec));
    for &big_n in &[10usize, 100, 1000, 10_000] {
        let a_total = big_n as f64 * (t_prep + t_exec);
        let b_total = t_prep + big_n as f64 * t_exec;
        println!("  N={big_n:6}: A={a_total:.0} us  B={b_total:.0} us  saved={:.1}%", 100.0 * (a_total - b_total) / a_total);
    }
}
