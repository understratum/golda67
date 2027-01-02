#!/usr/bin/env python3
"""Measure the real interner's packed-record scan without changing its API.

The generated programs construct a valid packed table with the existing R2
byte-builder primitives.  This avoids making the benchmark setup itself
quadratic (calling ``intern`` N times would scan N times during setup).  The
only timed region is one public ``intern`` call, bracketed by ``clock_ns()``:
fixture construction, printing, and free are outside that region.

``hit`` interns the last existing 8-byte key.  ``miss`` interns a distinct
8-byte key and therefore performs the absent-key scan and the subsequent
append.  Both use the same init capacity, with room for one additional record,
so the miss does not conflate scanning with a grow/allocation.

The default matrix is N=1k/4k/16k/64k, O0/O2, hit/miss, three consecutive
process runs per cell.  Raw nanosecond samples and observed capacity metadata
are written to JSON; a Markdown report can be written at the same time.

Usage:
    GOLDA=target/debug/golda python3 benchmarks/interner_scan_bench.py \
        --json /tmp/interner-scan.json --markdown /tmp/interner-scan.md
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
NS = (1_000, 4_000, 16_000, 64_000)
TIERS = ("O0", "O2")
MODES = ("hit", "miss")
RUNS = 3
KEY_BYTES = 8
HEADER_BYTES = 8
RECORD_BYTES = KEY_BYTES + HEADER_BYTES
MASK32 = (1 << 32) - 1
MAIN_MARKER = "fn main() -> int { return 0 }"

# Two positive 32-bit halves make deterministic, well-distributed binary keys.
# The first half is an odd-multiplicative permutation modulo 2^32, so these
# keys are unique for every index in the benchmark ladder.
def key_bytes(index: int) -> bytes:
    x = ((index + 1) * 2_654_435_761) & MASK32
    y = ((index + 1) * 2_246_822_519 + 3_266_489_917) & MASK32
    return x.to_bytes(4, "big") + y.to_bytes(4, "big")


HELPERS = r'''
fn bench_push_key(storage: OwnedBuf, state: &mut [int], key: &[u8]) -> OwnedBuf {
    let mut owner = storage
    let mut i = 0
    while i < 8 {
        let part = (len(key) >> (i * 8)) & 255
        owner = r2_builder_push(owner, state.slice(INTERN_BUILDER_STATE, INTERN_BUILDER_END), part)
        i = i + 1
    }
    i = 0
    while i < len(key) {
        owner = r2_builder_push(owner, state.slice(INTERN_BUILDER_STATE, INTERN_BUILDER_END), key[i])
        i = i + 1
    }
    return owner
}
fn bench_key(index: int, key: &mut [u8]) {
    let mut x = ((index + 1) * 2654435761) % 4294967296
    let mut y = ((index + 1) * 2246822519 + 3266489917) % 4294967296
    let mut j = 0
    while j < 4 {
        key[3 - j] = u8(x % 256)
        key[7 - j] = u8(y % 256)
        x = x / 256
        y = y / 256
        j = j + 1
    }
}
fn bench_build(storage: OwnedBuf, state: &mut [int], n: int) -> OwnedBuf {
    let mut owner = storage
    let mut i = 0
    while i < n {
        let mut key: [u8; 8] = [u8(0); 8]
        bench_key(i, &mut key)
        owner = bench_push_key(owner, state, &key)
        i = i + 1
    }
    // The fixture represents N successful new insertions into an already
    // capacity-preflighted interner.  The builder's own revision remains
    // unchanged because no reserve/growth is needed for these pushes.
    state[1] = n
    state[2] = n * 16
    state[3] = n
    state[4] = (n - 1) * 16 + 8
    state[5] = 8
    state[6] = 0
    return owner
}
'''


def make_source(base: str, n: int, mode: str) -> str:
    if mode not in MODES:
        raise ValueError(mode)
    hit_index = n - 1 if mode == "hit" else n
    expected_index = n - 1 if mode == "hit" else n
    expected_revision = n if mode == "hit" else n + 1
    expected_count = n if mode == "hit" else n + 1
    expected_used = expected_count * RECORD_BYTES
    return base + HELPERS + f'''
fn main() -> int {{
    let mut state: [int; INTERN_STATE_WORDS] = [0; INTERN_STATE_WORDS]
    let n = {n}
    assert(n > 0)
    let initialized = init_with_capacity(&mut state, 7, (n + 1) * 16)
    assert(initialized.error == 0)
    assert(state[9] == (n + 1) * 16)
    assert(buf_len(initialized.storage) * 8 == state[9])
    let storage = bench_build(initialized.storage, &mut state, n)
    assert(state[8] == n * 16)
    assert(state[2] == n * 16)
    assert(state[3] == n)
    assert(state[16] == 1)
    let mut key: [u8; 8] = [u8(0); 8]
    bench_key({hit_index}, &mut key)
    let root = root_handle(&state).unwrap_or(fallback_handle())
    // These are observed fixture/capacity facts, not timed operations.
    println(buf_len(storage))
    println(state[9])
    println(div_or(state[2], state[3], -1))
    println(state[16])
    let start = clock_ns()
    let result = intern(storage, &mut state, &key, root)
    let elapsed = clock_ns() - start
    println(elapsed)
    println(result.error)
    println(result.id.index)
    println(state[1])
    println(state[3])
    println(state[2])
    println(div_or(state[2], state[3], -1))
    assert(elapsed >= 0)
    assert(result.error == 0)
    assert(result.id.owner_id == 7 and result.id.epoch == 1)
    assert(result.id.index == {expected_index})
    assert(state[1] == {expected_revision})
    assert(state[3] == {expected_count})
    assert(state[2] == {expected_used})
    assert(div_or(state[2], state[3], -1) == 16)
    assert(free_interner(result.storage, &mut state) == 0)
    return 0
}}
'''


def git_head() -> str:
    result = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True
    )
    return result.stdout.strip() if result.returncode == 0 else "unknown"


def build_source(
    base: str, directory: Path, golda: str, n: int, mode: str, tier: str
) -> tuple[Path, Path]:
    name = f"n{n}_{mode}_{tier}"
    source = directory / f"{name}.gld"
    executable = directory / name
    source.write_text(make_source(base, n, mode))
    result = subprocess.run(
        [golda, "build", f"-{tier}", str(source), "-o", str(executable)],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if result.returncode:
        raise RuntimeError(
            f"build failed for {name}:\n{result.stdout}\n{result.stderr}\nsource={source}"
        )
    return source, executable


def parse_run(executable: Path, n: int, mode: str, timeout: float) -> tuple[int, int, list[int]]:
    start = time.perf_counter_ns()
    try:
        result = subprocess.run(
            [str(executable)], cwd=ROOT, capture_output=True, text=True, timeout=timeout
        )
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"run timed out for {executable}: {error}") from error
    wall_ns = time.perf_counter_ns() - start
    if result.returncode:
        raise RuntimeError(
            f"run failed for {executable}: {result.returncode}\n"
            f"stdout={result.stdout}\nstderr={result.stderr}"
        )
    lines = result.stdout.strip().splitlines()
    if len(lines) != 11:
        raise RuntimeError(
            f"unexpected output for {executable}: expected 11 lines, got {lines!r}"
        )
    try:
        values = [int(line.strip()) for line in lines]
    except ValueError as error:
        raise RuntimeError(f"non-integer output for {executable}: {lines!r}") from error
    allocated_words, capacity_bytes, bytes_before, epoch = values[:4]
    expected_allocated = 2 * (n + 1)
    expected_capacity = RECORD_BYTES * (n + 1)
    if (allocated_words, capacity_bytes, bytes_before, epoch) != (
        expected_allocated,
        expected_capacity,
        RECORD_BYTES,
        1,
    ):
        raise RuntimeError(f"fixture/capacity mismatch for {executable}: {values}")
    if mode == "hit":
        expected_tail = [0, n - 1, n, n, n * RECORD_BYTES, RECORD_BYTES]
    else:
        expected_tail = [0, n, n + 1, n + 1, (n + 1) * RECORD_BYTES, RECORD_BYTES]
    if values[5:] != expected_tail:
        raise RuntimeError(
            f"public result mismatch for {executable}: got {values[5:]}, expected {expected_tail}"
        )
    elapsed = values[4]
    if elapsed < 0:
        raise RuntimeError(f"negative clock delta for {executable}: {elapsed}")
    return elapsed, wall_ns, values


def us(value_ns: int | float) -> str:
    return f"{value_ns / 1000:.3f}"


def cell_summary(cell: dict) -> str:
    samples = cell["samples_ns"]
    return (
        f"{us(statistics.median(samples))} "
        f"[{us(min(samples))}–{us(max(samples))}]"
    )


def markdown_report(report: dict) -> str:
    lines = [
        "# Interner packed-scan measurement",
        "",
        f"measurement head: `{report['head']}`",
        "",
        "Workload: 8-byte deterministic binary keys; hit is the last existing key, "
        "miss is a distinct absent key. Each record is an 8-byte little-endian length "
        "plus an 8-byte payload (16 bytes/record). `init_with_capacity` reserves room "
        "for N+1 records so miss does not grow. The timed region is only the public "
        "`intern` call, measured with `clock_ns()`; setup, printing, and free are excluded.",
        "",
        "Each cell has three consecutive process runs. Cells show median [minimum–maximum] "
        "in microseconds; raw nanosecond samples and external wall samples are in JSON.",
        "",
        "## Capacity ladder",
        "",
        "| N | measured bytes/record | used bytes at N | init_with_capacity bytes | OwnedBuf words | spare record bytes |",
        "| ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for row in report["capacity"]:
        lines.append(
            f"| {row['n']} | {row['bytes_per_record']} | {row['used_bytes']} | "
            f"{row['init_with_capacity_bytes']} | {row['owned_words']} | "
            f"{row['spare_record_bytes']} |"
        )
    lines += [
        "",
        "## M1 scan cost (microseconds)",
        "",
        "| N | hit O0 median [range] | miss O0 median [range] | hit O2 median [range] | miss O2 median [range] |",
        "| ---: | ---: | ---: | ---: | ---: |",
    ]
    for n in NS:
        cells = {(c["n"], c["mode"], c["tier"]): c for c in report["cells"]}
        lines.append(
            f"| {n} | "
            + " | ".join(
                cell_summary(cells[(n, mode, tier)])
                for tier in TIERS
                for mode in MODES
            )
            + " |"
        )
    lines += [
        "",
        "The miss includes the absent-key scan and append; hit is a dedup hit and does not "
        "bump the interner revision. The assertions in every generated program pin the "
        "resulting index, revision, count, used bytes, epoch, and 16-byte record size.",
        "",
    ]
    return "\n".join(lines)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--golda", default=os.environ.get("GOLDA", str(ROOT / "target/debug/golda"))
    )
    parser.add_argument("--json", dest="json_path")
    parser.add_argument("--markdown", dest="markdown_path")
    parser.add_argument(
        "--timeout", type=float, default=300.0, help="per-process timeout in seconds"
    )
    args = parser.parse_args()
    golda = str(Path(args.golda).resolve())
    if not Path(golda).is_file():
        raise SystemExit(f"Golda compiler not found: {golda}")
    if args.timeout <= 0:
        raise SystemExit("timeout must be positive")

    # Check the Python model of the key generator before compiling anything.
    keys = [key_bytes(i) for i in range(max(NS) + 1)]
    if len(set(keys)) != len(keys):
        raise RuntimeError("benchmark key generator produced a duplicate")

    interner = (ROOT / "selfhost/core/interner.gld").read_text()
    if interner.count(MAIN_MARKER) != 1:
        raise RuntimeError("interner.gld placeholder main changed; update the harness explicitly")
    # Only the temporary measurement copy loses the placeholder main.  The
    # repository's interner.gld is read-only for this slice.
    base = interner.replace(MAIN_MARKER, "")
    report = {
        "schema": "golda.interner-scan-bench.v1",
        "head": git_head(),
        "compiler": golda,
        "runs_per_cell": RUNS,
        "workload": {
            "key_bytes": KEY_BYTES,
            "header_bytes": HEADER_BYTES,
            "record_bytes": RECORD_BYTES,
            "hit": "last existing key (index N-1)",
            "miss": "distinct absent key (index N)",
            "timer": "clock_ns around one public intern call",
        },
        "cells": [],
        "capacity": [],
    }
    with tempfile.TemporaryDirectory(prefix="golda-interner-scan-") as temporary:
        directory = Path(temporary)
        for source in (ROOT / "selfhost/core").glob("*.gld"):
            shutil.copy2(source, directory / source.name)
        for n in NS:
            capacity_row = None
            for tier in TIERS:
                for mode in MODES:
                    _, executable = build_source(base, directory, golda, n, mode, tier)
                    samples_ns = []
                    wall_samples_ns = []
                    observed = None
                    for _ in range(RUNS):
                        elapsed, wall_ns, values = parse_run(executable, n, mode, args.timeout)
                        samples_ns.append(elapsed)
                        wall_samples_ns.append(wall_ns)
                        if observed is None:
                            observed = values
                        elif values[:4] != observed[:4] or values[5:] != observed[5:]:
                            raise RuntimeError(f"non-deterministic result metadata for {executable}")
                    cell = {
                        "n": n,
                        "mode": mode,
                        "tier": tier,
                        "samples_ns": samples_ns,
                        "wall_samples_ns": wall_samples_ns,
                        "median_ns": statistics.median(samples_ns),
                        "min_ns": min(samples_ns),
                        "max_ns": max(samples_ns),
                        "median_ns_per_record": statistics.median(samples_ns) / n,
                        "observed": {
                            "owned_words_before": observed[0],
                            "init_capacity_bytes": observed[1],
                            "bytes_per_record_before": observed[2],
                            "epoch": observed[3],
                            "error": observed[5],
                            "id_index": observed[6],
                            "revision_after": observed[7],
                            "count_after": observed[8],
                            "used_bytes_after": observed[9],
                            "bytes_per_record_after": observed[10],
                        },
                    }
                    report["cells"].append(cell)
                    if capacity_row is None:
                        capacity_row = {
                            "n": n,
                            "bytes_per_record": observed[2],
                            "used_bytes": n * observed[2],
                            "init_with_capacity_bytes": observed[1],
                            "owned_words": observed[0],
                            "spare_record_bytes": observed[1] - n * observed[2],
                        }
                    print(
                        f"n={n} tier={tier} mode={mode} "
                        f"median_us={us(cell['median_ns'])} "
                        f"range_us=[{us(cell['min_ns'])},{us(cell['max_ns'])}]"
                    )
            if capacity_row is not None:
                report["capacity"].append(capacity_row)

    rendered = markdown_report(report)
    if args.json_path:
        Path(args.json_path).write_text(json.dumps(report, indent=2) + "\n")
    if args.markdown_path:
        Path(args.markdown_path).write_text(rendered)
    if not args.json_path and not args.markdown_path:
        print(rendered)


if __name__ == "__main__":
    main()
