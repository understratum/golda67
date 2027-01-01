#![forbid(unsafe_code)]
//! R2 X-3 reproduction: `sir_regions::verify` encodes function parameters as
//! single bits of a `u128` (`1u128 << (2*i+1)` for the value fact and
//! `1u128 << (2*i+2)` for the memory fact, `src/sir_regions.rs`). The only
//! parameter-count guard in the region path is `sir_param_contracts::extract`
//! (`params.len() > 63` returns `Ok(None)`, i.e. no contract is built).
//!
//! Phase 1 (measurement): for each N, compile the real pipeline and run the
//! verifier under `catch_unwind`, classify the outcome as `ok`,
//! `verify_err <code>`, `compile_err <msg>`, `compile_panic <msg>` or
//! `panic <msg>`, and print one GitHub workflow annotation line per N. The
//! trailing panic keeps cargo from hiding the captured output of a passing test.

use golda::ast::OptTier;
use std::panic::{catch_unwind, AssertUnwindSafe};

const NS: [usize; 10] = [1, 2, 31, 62, 63, 64, 65, 70, 127, 128];

fn program(n: usize) -> String {
    let params: Vec<String> = (0..n).map(|i| format!("a{i}: int")).collect();
    let args: Vec<String> = (0..n).map(|i| format!("{i}")).collect();
    format!(
        "fn callee({}) -> int {{\n    return a0\n}}\nfn main() {{\n    println(callee({}))\n}}\n",
        params.join(", "),
        args.join(", ")
    )
}

fn payload_text(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Escape a value for a GitHub workflow command message.
fn escape(s: &str) -> String {
    s.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")
}

fn outcome(n: usize) -> String {
    let src = program(n);
    let compiled = match catch_unwind(AssertUnwindSafe(|| {
        golda::compile_to_sir_with_tier(&src, OptTier::O0)
    })) {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return format!("compile_err {}", e.lines().next().unwrap_or("")),
        Err(payload) => return format!("compile_panic {}", payload_text(payload)),
    };
    match catch_unwind(AssertUnwindSafe(|| golda::sir_verify::verify_program(&compiled))) {
        Ok(Ok(())) => "ok".to_string(),
        Ok(Err(d)) => format!("verify_err {} {}", d.code, d.title),
        Err(payload) => format!("panic {}", payload_text(payload)),
    }
}

#[test]
fn measure_param_count_outcomes() {
    let mut lines = Vec::new();
    for n in NS {
        let out = outcome(n);
        println!("::error title=X3-N{n}::{}", escape(&out));
        lines.push(format!("n={n} -> {out}"));
    }
    panic!("MEASURE\n{}", lines.join("\n"));
}
