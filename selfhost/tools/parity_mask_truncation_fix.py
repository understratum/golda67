#!/usr/bin/env python3
"""Re-apply the R1 harness fix for the Unix exit-status truncation.

Context (found while reading selfhost/tests/windows/observations-linux.json on
commit d1b8a1e): ``path-remove-kind-matrix`` emits ``check.cleanup-dir=0`` on
Linux, i.e. that probe FAILED, yet the record carries ``exit: 0`` and the case is
counted as passed.  The corpus program returns the invariant mask as its exit
status (``fn main() -> int { ... return bad }``) and the Unix ABI truncates the
status to 8 bits, so every probe with index >= 8 (bit value >= 256) is invisible
in the Linux half of the parity evidence.  Native Windows keeps the full 32-bit
status, which is exactly why the two halves disagreed so loudly.

The fix makes the mask an emitted stdout value and lets the harness prefer it
over the exit code, so the Linux baseline stops under-reporting.  Run it, then
regenerate the evidence (the extra ``mask.total`` key changes every record):

    python3 selfhost/tools/parity_mask_truncation_fix.py
    cargo test --test windows_process_tests r1_parity_windows_linux_corpus -- --exact --nocapture
    python3 selfhost/tools/r1_compare_windows_linux.py baseline --zone all
    cp tmp_bench/windows_parity/linux-all.json selfhost/tests/windows/observations-linux.json
    python3 selfhost/tools/r1_compare_windows_linux.py verify-baseline
    python3 selfhost/tools/r1_compare_windows_linux.py compare --allow-pending-windows --out selfhost/tests/windows
    cp selfhost/tests/windows/parity-table.md selfhost/tests/windows/PARITY.md
    cp selfhost/tests/windows/parity-compare.json selfhost/tests/windows/parity-compare-pending.json
    rm selfhost/tests/windows/parity-table.md selfhost/tests/windows/parity-compare.json

Expect newly visible Linux failures (previously hidden bits).  Triage each one
the same way as the native failures: harness assumption -> fix the case; real
provider behaviour -> register it in ``expected_defects``.

Needs a Rust toolchain; kept out of the branch until it compiles green.
"""

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CORPUS = ROOT / "tests" / "support" / "windows_parity.rs"
MODEL = ROOT / "selfhost" / "tools" / "r1_compare_parity_model.json"

TAIL_OLD = '''    out.push_str("\\n    return bad\\n}\\n");'''
TAIL_NEW = '''    // The exit status is truncated to 8 bits by the Unix ABI, so the invariant
    // mask must also be emitted on stdout: probes numbered >= 8 are otherwise
    // invisible in the Linux half of the evidence.
    out.push_str("\\n    parity_emit_int(\\"mask.total\\", bad)\\n    return bad\\n}\\n");'''

UNHEX_ANCHOR = "pub fn unhex(text: &str) -> String {"
MASK_HELPER = '''/// The invariant mask the corpus program reports on stdout.
pub fn emitted_mask(text: &str) -> Option<i64> {
    let (_, tail) = text.split_once("mask.total=")?;
    let digits: String = tail
        .chars()
        .take_while(|char| char.is_ascii_digit() || *char == '-')
        .collect();
    digits.parse::<i64>().ok()
}

'''

RUNNER_OLD = '''                    if record.exit != 0 {
                        record.error = format!("invariant mask {}", record.exit);
                        case_ok = false;
                        if case_error.is_empty() {
                            case_error = format!("O{tier_index} mask={}", record.exit);
                        }
                    } else if !result.stderr.is_empty() {'''
RUNNER_NEW = '''                    let mask = match emitted_mask(&unhex(&record.stdout_hex)) {
                        Some(value) if value != 0 => value,
                        _ => i64::from(record.exit),
                    };
                    if mask != 0 {
                        record.error = format!("invariant mask {mask}");
                        case_ok = false;
                        if case_error.is_empty() {
                            case_error = format!("O{tier_index} mask={mask}");
                        }
                    } else if !result.stderr.is_empty() {'''


def main() -> int:
    import json

    source = CORPUS.read_text()
    applied = []
    for name, old, new in (("tail", TAIL_OLD, TAIL_NEW),
                           ("runner", RUNNER_OLD, RUNNER_NEW),
                           ("helper", UNHEX_ANCHOR, MASK_HELPER + UNHEX_ANCHOR)):
        if new in source:
            continue
        if old not in source:
            raise SystemExit(f"anchor for {name} is missing - the fix may already be applied differently")
        source = source.replace(old, new, 1)
        applied.append(name)
    if applied:
        CORPUS.write_text(source)

    model = json.loads(MODEL.read_text())
    touched = 0
    for spec in model["cases"].values():
        free = spec.setdefault("free", [])
        if "mask.total" not in free:
            free.insert(0, "mask.total")
            touched += 1
    rules = model.get("rules")
    if isinstance(rules, dict) and "mask.total" not in rules:
        rules["mask.total"] = (
            "Every case emits its invariant mask on stdout because the Unix exit status is "
            "truncated to 8 bits; free by design - the per-case checks carry the contract, the "
            "mask is harness bookkeeping."
        )
    MODEL.write_text(json.dumps(model, indent=2) + "\n")
    print(f"PARITY_MASK_FIX applied={applied or 'already'} model_cases={touched}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
