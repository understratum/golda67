//! R2 slice 1 (agent 7): the static half of the scale-measurement contour, as a test.
//!
//! The measurement itself needs a toolchain and a runner with room, so it lives in the
//! `r2-scale` CI workflow (`selfhost/tools/r2_scale_contour.py`). What is enforceable on every
//! pull request is that the contour's inputs are stable and that its gates still fire:
//!
//!   * the ladder generator is deterministic and its width/literal table matches the known-good
//!     R0 fixture, so the rungs are valid Golda inputs and not a syntax experiment;
//!   * the committed ladder fixtures are byte-identical to the generator output;
//!   * `selfhost/r2/limits-inventory.json` still describes the sources it was taken from;
//!   * the silent-wrap gate ledger still matches the sources, and the detector is proven to fire;
//!   * the contour harness's own G1/G2/G3 gates are proven to fire on fake compilers.
//!
//! None of these tests measure the compiler, so none of them publish a number.

use std::path::Path;
use std::process::Command;

fn script(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("selfhost")
        .join("tools")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn run(args: &[&str]) -> (i32, String) {
    let output = Command::new("python3")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("python3 must be available: the R2 contour tooling is stdlib-only Python");
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.code().unwrap_or(-1), text)
}

#[test]
fn r2_scale_generator_is_deterministic_and_fixture_bounded() {
    let gen = script("r2_scale_gen.py");
    let (code, out) = run(&[&gen, "--selfcheck-fixture"]);
    assert_eq!(code, 0, "width/literal table drifted from the R0 fixture:\n{out}");
    assert!(out.contains("OK"), "expected a width/literal cross-check:\n{out}");

    // Same call twice, byte for byte: a rung's measurement identity is its sha256.
    let (code, first) = run(&[&gen, "--report"]);
    assert_eq!(code, 0, "ladder report failed:\n{first}");
    let (code, second) = run(&[&gen, "--report"]);
    assert_eq!(code, 0, "ladder report failed:\n{second}");
    assert_eq!(first, second, "the ladder generator is not deterministic");
    for rung in [127usize, 1_000, 16_000, 64_000] {
        let needle = format!("\"rung\": {rung}");
        assert!(first.contains(&needle), "rung {rung} missing from the ladder:\n{first}");
    }
    for shape in ["dense", "spread", "tree"] {
        let needle = format!("\"shape\": \"{shape}\"");
        assert!(first.contains(&needle), "shape {shape} missing from the ladder:\n{first}");
    }
}

#[test]
fn r2_scale_committed_ladder_matches_generator() {
    let gen = script("r2_scale_gen.py");
    let (code, out) = run(&[&gen, "--check"]);
    assert!(!out.contains("DRIFT"), "committed ladder fixture drifted:\n{out}");
    assert_eq!(code, 0, "committed ladder fixture drifted:\n{out}");
    let checked = out.lines().filter(|line| line.starts_with("LADDER_CHECK")).count();
    assert!(checked >= 2, "expected the committed rungs to be checked, saw:\n{out}");
}

#[test]
fn r2_limits_inventory_matches_sources() {
    let tool = script("r2_limits_inventory.py");
    let (code, out) = run(&[&tool, "--check"]);
    assert_eq!(
        code, 0,
        "regenerate the inventory with: python3 {tool} --write --markdown docs/GOLDA_R2_LIMITS.md\n{out}"
    );
    assert!(out.contains("LIMITS_LEDGER current"), "unexpected check output:\n{out}");
}

#[test]
fn r2_wrap_gate_ledger_is_closed_and_detector_fires() {
    let gate = script("r2_wrap_gates.py");
    let (code, out) = run(&[&gate, "--selftest"]);
    assert_eq!(code, 0, "the silent-wrap detector no longer classifies synthetic input:\n{out}");
    assert!(out.contains("mismatches=0"), "detector self-test mismatch:\n{out}");

    let (code, out) = run(&[&gate]);
    assert_eq!(code, 0, "un-pinned fixed-width shift site, weak waiver reason, or mask-domain drift:\n{out}");
    assert!(out.contains("WRAP_GATE PASS"), "wrap gate did not pass:\n{out}");

    let summary = out
        .lines()
        .find(|line| line.starts_with("WRAP_GATE sites_scanned="))
        .unwrap_or_default();
    let mut pinned = 0usize;
    for field in summary.split_whitespace() {
        if let Some(value) = field.strip_prefix("pinned=") {
            pinned = value.parse().unwrap_or(0);
        }
    }
    assert!(pinned > 0, "the wrap-gate ledger pins no debt, so it is watching nothing:\n{out}");
}

#[test]
fn r2_scale_contour_gates_fire_on_fake_compilers() {
    let contour = script("r2_scale_contour.py");
    let (code, out) = run(&[&contour, "--selftest"]);
    assert_eq!(code, 0, "a contour gate stopped firing, so the measurement would be blind:\n{out}");
    for model in ["good", "silent", "panic", "mystery", "slow"] {
        let needle = format!("model={model} rows=4");
        assert!(out.contains(&needle), "model {model} did not produce its cells:\n{out}");
    }
    assert!(out.contains("mismatches=0"), "contour gate self-test mismatch:\n{out}");
}
