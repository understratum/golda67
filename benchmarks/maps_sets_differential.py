#!/usr/bin/env python3
"""A5-style differential measurements for the transitional maps/sets.

Builds O0 binaries from selfhost/core/maps_sets.gld in a temporary directory.
Init and insert runs cancel table construction; present/absent runs subtract the
matched insert/build run. The default table has exactly n slot records, matching
the cross-review setup. Keys are distinct, deterministic, and well distributed.

Usage:
    GOLDA=target/debug/golda python3 benchmarks/maps_sets_differential.py
    python3 benchmarks/maps_sets_differential.py --golda /path/to/golda --json /tmp/result.json
"""

import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
MODULUS = 1000000007
NS = [250, 500, 1000, 2000, 4000]


def make_source(base: str, n: int, mode: str, lookups: int) -> str:
    storage_len = 8 * n
    state_len = 7 + 5 * n
    insert = ""
    if mode != "init":
        insert = f"""
    for i in 0..{n} {{
        let mut key: [u8; 8] = [u8(0); 8]
        let mut x = (i * 1000003 + 12345) % {MODULUS}
        for j in 0..8 {{
            key[7 - j] = u8(x % 256)
            x = x / 256
        }}
        assert(insert_map_value((&mut storage).slice(0, {storage_len}), (&mut state).slice(0, {state_len}), &key, i + 1) == 0)
    }}
"""
    lookup = ""
    if mode == "present":
        lookup = f"""
    for i in 0..{lookups} {{
        let key_index = i % {n}
        let key_at = key_index * 8
        let key = (&storage).slice(key_at, key_at + 8)
        let root = require_root((&state).slice(0, {state_len}))
        let got = map_get((&storage).slice(0, {storage_len}), (&state).slice(0, {state_len}), root, key)
        assert(got.is_ok())
        let maybe = got.unwrap_or(Option::[int]::None)
        assert(maybe.is_some())
        assert(maybe.unwrap_or(-1) == key_index + 1)
    }}
"""
    elif mode == "absent":
        lookup = f"""
    let absent: [u8; 8] = [u8(255), u8(255), u8(255), u8(255), u8(255), u8(255), u8(255), u8(255)]
    for i in 0..{lookups} {{
        let root = require_root((&state).slice(0, {state_len}))
        let got = map_get((&storage).slice(0, {storage_len}), (&state).slice(0, {state_len}), root, &absent)
        assert(got.is_ok())
        let maybe = got.unwrap_or(Option::[int]::None)
        assert(maybe.is_none())
    }}
"""
    main = f"""fn main() -> int {{
    let mut storage: [u8; {storage_len}] = [u8(0); {storage_len}]
    let mut state: [int; {state_len}] = [0; {state_len}]
    assert(map_init((&mut storage).slice(0, {storage_len}), (&mut state).slice(0, {state_len}), 7) == 0)
{insert}{lookup}    return 0
}}
"""
    suffix = "fn main() -> int { return 0 }"
    if not base.endswith(suffix):
        raise RuntimeError("maps_sets.gld main function changed; update the benchmark generator")
    return base[: -len(suffix)] + main


def build(base: str, directory: Path, golda: str, n: int, mode: str, lookups: int) -> Path:
    name = f"n{n}_{mode}_m{lookups}"
    source = directory / f"{name}.gld"
    executable = directory / name
    source.write_text(make_source(base, n, mode, lookups))
    result = subprocess.run(
        [golda, "build", "-O0", str(source), "-o", str(executable)],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if result.returncode:
        raise RuntimeError(f"build failed for {name}:\n{result.stdout}\n{result.stderr}")
    return executable


def run(executable: Path) -> float:
    start = time.perf_counter()
    result = subprocess.run([str(executable)], cwd=ROOT, capture_output=True)
    elapsed = time.perf_counter() - start
    if result.returncode:
        raise RuntimeError(
            f"run failed for {executable}: {result.returncode}\n"
            f"{result.stdout.decode(errors='replace')}\n"
            f"{result.stderr.decode(errors='replace')}"
        )
    return elapsed


def median_run(executable: Path, count: int):
    values = [run(executable) for _ in range(count)]
    return statistics.median(values), values


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--golda", default=os.environ.get("GOLDA", str(ROOT / "target/debug/golda")))
    parser.add_argument("--lookups", type=int, default=4000)
    parser.add_argument("--json", dest="json_path")
    args = parser.parse_args()
    golda = str(Path(args.golda).resolve())
    if not Path(golda).is_file():
        raise SystemExit(f"Golda compiler not found: {golda}")
    base = (ROOT / "selfhost/core/maps_sets.gld").read_text().rstrip()
    results = []
    with tempfile.TemporaryDirectory(prefix="golda-maps-differential-") as temporary:
        directory = Path(temporary)
        for n in NS:
            row = {"n": n, "lookups": args.lookups}
            executables = {
                mode: build(base, directory, golda, n, mode, args.lookups)
                for mode in ["init", "insert", "present", "absent"]
            }
            init_median, init_raw = median_run(executables["init"], 9)
            insert_median, insert_raw = median_run(executables["insert"], 9)
            present_median, present_raw = median_run(executables["present"], 5)
            absent_median, absent_raw = median_run(executables["absent"], 5)
            row.update(
                {
                    "init_ms": init_median * 1000,
                    "insert_total_ms": (insert_median - init_median) * 1000,
                    "insert_us_per_op": (insert_median - init_median) * 1e6 / n,
                    "present_us_per_op": (present_median - insert_median) * 1e6 / args.lookups,
                    "absent_us_per_op": (absent_median - insert_median) * 1e6 / args.lookups,
                    "raw_seconds": {
                        "init": init_raw,
                        "insert": insert_raw,
                        "present": present_raw,
                        "absent": absent_raw,
                    },
                }
            )
            results.append(row)
            print(json.dumps({key: value for key, value in row.items() if key != "raw_seconds"}))
    for previous, current in zip(results, results[1:]):
        for key in ["insert_total_ms", "insert_us_per_op", "present_us_per_op", "absent_us_per_op"]:
            current[f"{key}_doubling_ratio"] = current[key] / previous[key] if previous[key] else None
    if args.json_path:
        Path(args.json_path).write_text(json.dumps(results, indent=2) + "\n")
    print("doubling ratios:")
    for row in results[1:]:
        print(row["n"], {key: value for key, value in row.items() if key.endswith("doubling_ratio")})


if __name__ == "__main__":
    main()
