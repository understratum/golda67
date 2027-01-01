#![forbid(unsafe_code)]
//! R2 X-3 reproduction: `sir_regions::verify` encodes function parameters as
//! single bits of a `u128` (`1u128 << (2*i+1)` for the value fact and
//! `1u128 << (2*i+2)` for the memory fact, `src/sir_regions.rs`). The only
//! parameter-count guard in the region path is `sir_param_contracts::extract`
//! (`params.len() > 63` returns `Ok(None)`, i.e. no contract is built).
//!
//! This file measures what the real pipeline does for 1..N parameters:
//! compile to SIR, then run the verifier under `catch_unwind`, and classify
//! the outcome as `ok`, `verify_err <code>`, or `panic <message>`.

use golda::ast::OptTier;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn program(n: usize) -> String {
    let params: Vec<String> = (0..n).map(|i| format!("a{i}: int")).collect();
    let args: Vec<String> = (0..n).map(|i| format!("{i}")).collect();
    format!(
        "fn callee({}) -> int {{\n    return a0\n}}\nfn main() {{\n    println(callee({}))\n}}\n",
        params.join(", "),
        args.join(", ")
    )
}

fn outcome(n: usize) -> String {
    let src = program(n);
    let compiled = match golda::compile_to_sir_with_tier(&src, OptTier::O0) {
        Ok(p) => p,
        Err(e) => return format!("compile_err {}", e.lines().next().unwrap_or("")),
    };
    match catch_unwind(AssertUnwindSafe(|| golda::sir_verify::verify_program(&compiled))) {
        Ok(Ok(())) => "ok".to_string(),
        Ok(Err(d)) => format!("verify_err {} {}", d.code, d.title),
        Err(payload) => {
            let msg = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            format!("panic {msg}")
        }
    }
}

#[test]
fn measure_param_count_outcomes() {
    let mut lines = Vec::new();
    for n in [1usize, 2, 31, 62, 63, 64, 65, 70, 127, 128] {
        lines.push(format!("n={n} -> {}", outcome(n)));
    }
    // Temporary measurement surfacing: the fact is read from this failure text.
    panic!("MEASURE\n{}", lines.join("\n"));
}
