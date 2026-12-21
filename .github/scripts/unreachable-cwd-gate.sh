#!/usr/bin/env bash
# Mandatory unreachable-cwd gate — the single source of truth for the CI
# command line. Invoked by .github/workflows/unreachable-cwd.yml.
#
# Why this script exists (review remark on false-green pipelines): a
# formulation like
#
#     status=0
#     cargo test ... | tee log || status=$?
#
# only propagates cargo's failure when the invoking shell has pipefail.
# GitHub Actions' default run shell is `bash -e {0}` (NO pipefail), so
# the pipeline status was tee's status and a failing gate could look
# green. All pipe handling therefore lives inside this script under
# `set -euo pipefail`, and the workflow invokes the script as a single
# command (plus `shell: bash`, i.e. `bash -eo pipefail`, for its own
# steps) — failure propagation no longer depends on the caller.
#
# Modes:
#   (default)   Run the gate: the target test binary (which includes the
#               real namespace/chroot execution under
#               GOLDA_FORCE_UNREACHABLE_TEST=1) and then the harness
#               classification self-test. Exits non-zero on any failure.
#
#   --negative  Wiring self-check: run the SAME cargo gate with simulated
#               unavailability (GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE=1)
#               under GOLDA_FORCE_UNREACHABLE_TEST=1 and succeed ONLY if
#               cargo test exits non-zero. Runs on every normal CI run so
#               a pipeline change that would reintroduce a false-green
#               status fails the job immediately.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

LOG="${GOLDA_GATE_LOG:-/tmp/unreachable-cwd-gate.log}"

annotate_failure() {
  if [ -s "$LOG" ]; then
    {
      grep -E "^failures:|^ +\S+ \.\.\. FAILED|panicked at|test result:|^error" "$LOG" || true
      # panic message body (the lines after "panicked at") carries the
      # report text and the child's traceback (exact errno) needed to
      # diagnose environment-specific failures
      grep -A15 "panicked at" "$LOG" || true
    } | awk '!seen[$0]++' | head -80 | sed 's/^/::error::/'
  else
    echo "::error::gate failed before producing a log (cargo missing or crashed early); see the step output"
  fi
}

# Runs the cargo gate; returns cargo's status (never masked by tee).
cargo_gate() {
  local status=0
  cargo test --test linux_cwd_uname_tests 2>&1 | tee "$LOG" || status=$?
  if [ "$status" -ne 0 ]; then
    annotate_failure
    return "$status"
  fi
  return 0
}

mode="${1:-}"
case "$mode" in
  "")
    cargo_gate
    python3 tests/support/linux_cwd_unreachable.py --self-test
    ;;
  --negative)
    export GOLDA_UNREACHABLE_SIMULATE_UNAVAILABLE=1
    export GOLDA_FORCE_UNREACHABLE_TEST=1
    status=0
    cargo_gate || status=$?
    if [ "$status" -eq 0 ]; then
      echo "::error::negative wiring check FAILED: cargo test passed although unavailability was simulated under GOLDA_FORCE_UNREACHABLE_TEST=1 — the gate can no longer detect failures"
      exit 1
    fi
    echo "negative wiring check OK: cargo test exited with $status under simulated unavailability + force"
    ;;
  *)
    echo "usage: $0 [--negative]" >&2
    exit 64
    ;;
esac
