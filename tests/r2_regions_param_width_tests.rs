#![forbid(unsafe_code)]
//! R2 X-3 pin: parameter-count limit of the region/origin path.
//!
//! `sir_regions` encodes parameters as single bits of a `u128`
//! (`1u128 << (2*i+1)`, `1u128 << (2*i+2)`, `src/sir_regions.rs`). The measured
//! pipeline behaviour is fail-closed at the origin budget of 63 parameters:
//!
//! - N <= 63: compiles and verifies (`ok`).
//! - N >= 64: rejected at compile time with `E0901`
//!   ("origin parameter budget exceeded (63)"); no silent wrap, no panic.
//!
//! Measured on CI run 53203125505 (head b55cb09) via per-N annotations:
//! 1->ok, 2->ok, 31->ok, 62->ok, 63->ok, 64/65/70/127/128->E0901.
//! Each N is asserted here; any panic or other outcome fails the test.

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

#[derive(Debug, PartialEq)]
enum Class {
    Ok,
    CompileE0901,
    Other(String),
}

fn payload_text(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

fn classify(n: usize) -> Class {
    let src = program(n);
    let compiled = match catch_unwind(AssertUnwindSafe(|| {
        golda::compile_to_sir_with_tier(&src, OptTier::O0)
    })) {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            return if e.contains("E0901") && e.contains("origin parameter budget exceeded (63)") {
                Class::CompileE0901
            } else {
                Class::Other(format!("compile_err {e}"))
            };
        }
        Err(p) => return Class::Other(format!("compile_panic {}", payload_text(p))),
    };
    match catch_unwind(AssertUnwindSafe(|| golda::sir_verify::verify_program(&compiled))) {
        Ok(Ok(())) => Class::Ok,
        Ok(Err(d)) => Class::Other(format!("verify_err {}", d.code)),
        Err(p) => Class::Other(format!("panic {}", payload_text(p))),
    }
}

fn expected(n: usize) -> Class {
    if n <= 63 {
        Class::Ok
    } else {
        Class::CompileE0901
    }
}

#[test]
fn param_count_outcome_is_pinned_per_n() {
    for n in [1usize, 2, 31, 62, 63, 64, 65, 70, 127, 128] {
        let got = classify(n);
        assert_eq!(got, expected(n), "outcome for N={n}");
    }
}
