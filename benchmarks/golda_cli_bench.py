#!/usr/bin/env python3
"""Measure Golda CLI compilation and dynamic native runtimes.

Build the compiler before starting this script. Cargo/Rust build time is never
measured. Compilation timing is the actual `golda build` process wall time plus
the compiler-reported compile duration. Runtime timing is the wall time of
executing generated native programs with argv-provided dynamic inputs.
"""
from __future__ import annotations

import argparse
import csv
import os
import re
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
COMPILE_CASES = [
    *(ROOT / f"benchmarks/golda_{i:02d}_{name}.gld" for i, name in [
        (1, "series"),
        (2, "popcnt"),
        (3, "div_branch"),
        (4, "array_sum"),
        (5, "futamura_simd_shader"),
        (6, "futamura_cyclic_vm"),
        (7, "futamura_cogen_regex"),
    ]),
    ROOT / "benchmarks/golda_cli_runtime.gld",
    ROOT / "benchmarks/golda_cli_buffer_runtime.gld",
    ROOT / "benchmarks/golda_cli_switch_buffer_runtime.gld",
    ROOT / "benchmarks/golda_cli_dynamic_buffer_runtime.gld",
    ROOT / "examples/16_v10_super_comptime_and_selfhost_kit.gld",
]
RUNTIME_CASES = [
    ("arith_20m", "golda_cli_runtime", "arith", "20000000"),
    ("branch_20m", "golda_cli_runtime", "branch", "20000000"),
    ("array_2m", "golda_cli_runtime", "array", "2000000"),
    ("array_loop_2m", "golda_cli_runtime", "array_loop", "2000000"),
    ("buffer_alloc_20k", "golda_cli_buffer_runtime", "buffer_alloc", "20000"),
    ("switch_buffer_20k", "golda_cli_switch_buffer_runtime", "switch_alloc", "20000"),
    ("dynamic_buffer_20k", "golda_cli_dynamic_buffer_runtime", "buffer_alloc", "20000", "8"),
]


def percentile(values: list[float], q: float) -> float:
    ordered = sorted(values)
    return ordered[max(0, min(len(ordered) - 1, int((len(ordered) - 1) * q + 0.999999)))]


def run(command: list[str], *, capture: bool) -> tuple[str, int]:
    start = time.perf_counter_ns()
    result = subprocess.run(
        command,
        cwd=ROOT,
        stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
        stderr=subprocess.PIPE if capture else subprocess.DEVNULL,
        env={**os.environ, "NO_COLOR": "1"},
        check=False,
        text=True,
    )
    elapsed = time.perf_counter_ns() - start
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(command)}\n"
            f"stdout:\n{result.stdout or ''}\nstderr:\n{result.stderr or ''}"
        )
    return result.stdout or "", elapsed


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--golda", type=Path, default=ROOT / "target/release/golda",
                        help="candidate/current Golda CLI")
    parser.add_argument("--baseline-golda", type=Path,
                        help="optional prior Golda CLI; enables alternating paired A/B")
    parser.add_argument("--samples", type=int, default=15)
    parser.add_argument("--csv", type=Path, required=True, help="raw per-sample CSV output")
    args = parser.parse_args()
    if args.samples < 3:
        parser.error("use at least 3 samples")

    if args.baseline_golda:
        variants = [
            ("before", args.baseline_golda.resolve(strict=True)),
            ("after", args.golda.resolve(strict=True)),
        ]
    else:
        variants = [("current", args.golda.resolve(strict=True))]
    for _, binary in variants:
        if not os.access(binary, os.X_OK):
            parser.error(f"Golda CLI is not executable: {binary}")

    args.csv.parent.mkdir(parents=True, exist_ok=True)
    rows: list[dict[str, object]] = []
    compile_samples = {(v, p.stem): [] for v, _ in variants for p in COMPILE_CASES}
    compiler_samples = {(v, p.stem): [] for v, _ in variants for p in COMPILE_CASES}
    runtime_samples = {(v, case[0]): [] for v, _ in variants for case in RUNTIME_CASES}

    with tempfile.TemporaryDirectory(prefix="golda-cli-bench-") as temporary:
        outdir = Path(temporary)
        artifacts = {(v, p.stem): outdir / v / p.stem for v, _ in variants for p in COMPILE_CASES}
        for path in artifacts.values():
            path.parent.mkdir(parents=True, exist_ok=True)

        # Warm every compiler/source pair once. Timed rounds alternate A/B
        # order to reduce systematic drift between the two builds.
        for variant, golda in variants:
            for source in COMPILE_CASES:
                run([str(golda), "build", str(source), "-o", str(artifacts[(variant, source.stem)])], capture=True)
        for sample in range(args.samples):
            order = variants if sample % 2 == 0 else list(reversed(variants))
            for source in COMPILE_CASES:
                for variant, golda in order:
                    output, elapsed = run(
                        [str(golda), "build", str(source), "-o", str(artifacts[(variant, source.stem)])],
                        capture=True,
                    )
                    reported = re.search(r"in\s+(\d+)\s+µs", output)
                    if not reported:
                        raise RuntimeError(f"cannot read Golda-reported compile duration: {output!r}")
                    wall_us = elapsed / 1_000
                    compiler_us = float(reported.group(1))
                    compile_samples[(variant, source.stem)].append(wall_us)
                    compiler_samples[(variant, source.stem)].append(compiler_us)
                    rows.append({
                        "variant": variant,
                        "metric": "golda_build_wall",
                        "case": source.stem,
                        "sample": sample + 1,
                        "microseconds": f"{wall_us:.3f}",
                        "compiler_reported_us": f"{compiler_us:.3f}",
                    })

        # Every generated executable validates its result internally. Its work
        # count is parsed from argv at runtime, not a source constant/black_box.
        for variant, _ in variants:
            for _, source, *runtime_args in RUNTIME_CASES:
                run([str(artifacts[(variant, source)]), *runtime_args], capture=False)
        for sample in range(args.samples):
            order = variants if sample % 2 == 0 else list(reversed(variants))
            for case, source, *runtime_args in RUNTIME_CASES:
                for variant, _ in order:
                    _, elapsed = run(
                        [str(artifacts[(variant, source)]), *runtime_args],
                        capture=False,
                    )
                    wall_us = elapsed / 1_000
                    runtime_samples[(variant, case)].append(wall_us)
                    rows.append({
                        "variant": variant,
                        "metric": "native_binary_wall",
                        "case": case,
                        "sample": sample + 1,
                        "microseconds": f"{wall_us:.3f}",
                        "compiler_reported_us": "",
                    })

    with args.csv.open("w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(
            handle,
            fieldnames=["variant", "metric", "case", "sample", "microseconds", "compiler_reported_us"],
            lineterminator="\n",
        )
        writer.writeheader()
        writer.writerows(rows)

    print(f"Samples: {args.samples}; source-tree cwd: {ROOT}")
    print("Compilation: actual `golda build` wall time + Golda-reported compile time; no cargo/rustc is timed.")
    print("Runtime: generated ELF process wall time, dynamic argv inputs, in-program correctness checks.")
    print("variant,metric,case,p50_us,p95_us,min_us,max_us,compiler_p50_us")
    for (variant, case), values in compile_samples.items():
        reported = compiler_samples[(variant, case)]
        print(
            f"{variant},golda_build_wall,{case},{statistics.median(values):.3f},"
            f"{percentile(values, .95):.3f},{min(values):.3f},{max(values):.3f},"
            f"{statistics.median(reported):.3f}"
        )
    for (variant, case), values in runtime_samples.items():
        print(
            f"{variant},native_binary_wall,{case},{statistics.median(values):.3f},"
            f"{percentile(values, .95):.3f},{min(values):.3f},{max(values):.3f},"
        )

    if len(variants) == 2:
        print("paired median percentage change (after vs before; negative is faster):")
        for metric, series in [("golda_build_wall", compile_samples), ("native_binary_wall", runtime_samples)]:
            cases = [p.stem for p in COMPILE_CASES] if metric == "golda_build_wall" else [c[0] for c in RUNTIME_CASES]
            for case in cases:
                before = series[("before", case)]
                after = series[("after", case)]
                deltas = sorted((a - b) / b * 100 for b, a in zip(before, after))
                print(f"  {metric},{case},{statistics.median(deltas):+.2f}%")
    print(f"Raw samples: {args.csv}")


if __name__ == "__main__":
    main()
