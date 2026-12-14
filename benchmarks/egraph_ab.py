#!/usr/bin/env python3
"""Paired A/B end-to-end Golda compiler/runtime benchmark.

Build the two release compilers from otherwise identical workspaces, then run:
    python3 benchmarks/egraph_ab.py --before /path/to/old/golda --after /path/to/new/golda
The harness uses fresh compiler processes, alternates order, checks native
output/status, and reports medians rather than claiming a universal speedup.
Requires Linux x86-64 to execute the emitted ELF binaries.
"""
import argparse
import hashlib
import json
import os
import signal
import shutil
import platform
import statistics
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CASES = [ROOT / "benchmarks" / ("golda_" + suffix + ".gld") for suffix in (
    "05_futamura_simd_shader", "06_futamura_cyclic_vm", "07_futamura_cogen_regex")]


def find_time():
    """Use an external lightweight time process to avoid Python fork RSS inflation."""
    for path in ("/usr/bin/time", "/bin/time"):
        if os.path.isfile(path) and os.access(path, os.X_OK):
            return [path]
    busybox = shutil.which("busybox")
    if busybox:
        probe = subprocess.run([busybox, "--list"], stdout=subprocess.PIPE, check=True)
        if b"time" in probe.stdout.splitlines():
            return [busybox, "time"]
    raise RuntimeError("RSS measurement needs GNU time or BusyBox with the time applet")


def timed(command, timeout=120, time_tool=None, rss_divisor=1):
    """Measure one fresh child using time's wait4 RSS, in KiB on Linux.

    Wrapping the child in a small external program avoids counting Python's
    pre-exec resident high-water mark. Wall time includes wrapper startup.
    File-backed output avoids pipe deadlocks. Kill the group on timeout.
    """
    time_tool = time_tool or find_time()
    with tempfile.TemporaryDirectory(prefix="golda-measure-") as tmp, \
            tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        rss_file = Path(tmp) / "rss"
        wrapped = [*time_tool, "-f", "%M", "-o", str(rss_file), *command]
        start = time.perf_counter_ns()
        child = subprocess.Popen(wrapped, stdout=stdout, stderr=stderr,
                                 stdin=subprocess.DEVNULL, start_new_session=True)
        def expired(_signum, _frame):
            raise subprocess.TimeoutExpired(command, timeout)
        old_handler = signal.signal(signal.SIGALRM, expired)
        signal.setitimer(signal.ITIMER_REAL, timeout)
        try:
            _, status, _ = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        except BaseException:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.wait4(child.pid, 0)
            child.returncode = -signal.SIGKILL
            raise
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
            signal.signal(signal.SIGALRM, old_handler)
        elapsed = time.perf_counter_ns() - start
        stdout.seek(0)
        stderr.seek(0)
        rss_lines = rss_file.read_text().splitlines()
        if not rss_lines or not rss_lines[-1].strip().isdigit():
            raise RuntimeError(f"invalid RSS from {time_tool!r}: {rss_lines!r}")
        return elapsed, SimpleNamespace(returncode=child.returncode, stdout=stdout.read(),
                                       stderr=stderr.read(), max_rss_kib=int(rss_lines[-1]) // rss_divisor)


def calibrate_rss(time_tool):
    # Some BusyBox builds incorrectly convert ru_maxrss (already KiB on
    # Linux) as if it were pages. Compare with the child's self-reported
    # rusage after touching 32 MiB; accept only a clear 1x or page-size scale.
    probe = "import resource; x=bytearray(32*1024*1024); print(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)"
    _, result = timed([sys.executable, "-c", probe], time_tool=time_tool)
    if result.returncode:
        raise RuntimeError(f"RSS calibration failed: {result.stderr!r}")
    reported = int(result.stdout.strip())
    factors = {1, os.sysconf("SC_PAGE_SIZE") // 1024}
    matches = [factor for factor in factors if abs(result.max_rss_kib / factor - reported) <= reported * 0.05]
    if len(matches) != 1:
        raise RuntimeError(f"RSS calibration ambiguous: time={result.max_rss_kib}, child={reported}")
    return matches[0]


def perf_probe():
    perf = shutil.which("perf")
    if not perf:
        return None, "perf executable not found"
    result = subprocess.run([perf, "stat", "-e", "cycles,instructions", "--", "/bin/true"],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=15)
    if result.returncode:
        return None, "perf counters unavailable: " + result.stderr.decode(errors="replace").strip()
    return perf, None


def with_ipc(perf, command, time_tool, rss_divisor):
    # Separate execution so hardware counter collection does not contaminate
    # the wall-time samples. Do not treat unsupported counters as zero.
    with tempfile.TemporaryDirectory(prefix="golda-perf-") as tmp:
        output = Path(tmp) / "perf.csv"
        _, result = timed([perf, "stat", "-x,", "-e", "cycles,instructions", "-o", str(output), "--", *command],
                          time_tool=time_tool, rss_divisor=rss_divisor)
        if result.returncode:
            raise RuntimeError(f"perf command failed: {command!r}: {result.stderr.decode(errors='replace')}")
        counters = {}
        for line in output.read_text().splitlines():
            parts = line.split(",")
            if len(parts) >= 3 and parts[2] in ("cycles", "instructions"):
                try:
                    counters[parts[2]] = int(parts[0])
                except ValueError as error:
                    raise RuntimeError(f"perf counter unavailable: {line}") from error
        if counters.get("cycles", 0) <= 0 or "instructions" not in counters:
            raise RuntimeError(f"perf did not return both usable counters: {counters}")
        return counters["instructions"] / counters["cycles"], result


def median_ms(values):
    return round(statistics.median(values) / 1_000_000, 3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=9)
    parser.add_argument("--stress", choices=("egraph", "gvn", "both"), default="both",
                        help="generated compiler stress cases (default: both)")
    parser.add_argument("--ipc", action="store_true", help="collect IPC in additional runs if perf counters are accessible")
    args = parser.parse_args()
    if args.samples < 3 or platform.system() != "Linux" or platform.machine() not in ("x86_64", "amd64"):
        parser.error("need at least three samples and Linux x86-64")
    compilers = {"before": args.before.resolve(strict=True), "after": args.after.resolve(strict=True)}
    cpu = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")), "unknown")
    time_tool = find_time()
    rss_divisor = calibrate_rss(time_tool)
    perf, ipc_reason = perf_probe() if args.ipc else (None, "not requested")
    result = {"samples": args.samples, "warmup_pairs": 1, "tier": "O2", "platform": platform.platform(),
              "cpu": cpu, "compiler_sha256": {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in compilers.items()},
              "clock": "perf_counter_ns", "rss": "GNU/BusyBox time wait4 ru_maxrss KiB for direct child; not aggregate concurrent tree RSS", "time_tool": time_tool, "rss_calibration_divisor": rss_divisor,
              "ipc": "separate perf stat runs" if perf else ipc_reason, "cases": []}
    with tempfile.TemporaryDirectory(prefix="golda-egraph-ab-") as tmp:
        # Identical deep, nonconstant arithmetic in many called functions;
        # the assertions prevent benchmarking an incorrect binary as a win.
        generated = Path(tmp) / "egraph_stress.gld"
        lines, total = [], 0
        for i in range(40):
            expr, value = "x", 3
            for step in range(10):
                constant = i + step + 1
                expr, value = f"(({expr} * 3) + {constant})", value * 3 + constant
            lines.append(f"fn f{i}(x: int) -> int {{ return {expr} }}")
            total += value
        calls = " ".join(f"total += f{i}(x);" for i in range(40))
        lines.append(f"fn main() -> int {{ let x = @black_box(3); let mut total = 0; {calls} if total != {total} {{ return 1 }} return 0 }}")
        generated.write_text("\n".join(lines) + "\n")
        stress_cases = [generated] if args.stress in ("egraph", "both") else []
        if args.stress in ("gvn", "both"):
            generated = Path(tmp) / "gvn_stress.gld"
            lines, total = [], 0
            for i in range(60):
                left, right, value_l, value_r = "x", "y", 3, 5
                for j in range(10):
                    k = i + j + 1
                    left, value_l = f"({left} + {k})", value_l + k
                    right, value_r = f"({right} * 2 + {k})", value_r * 2 + k
                lines.append(f"fn f{i}(x: int, y: int) -> int {{ let a = ({left}) * ({right}); let b = ({right}) * ({left}); return a + b }}")
                total += 2 * value_l * value_r
            calls = " ".join(f"total += f{i}(x, y);" for i in range(60))
            lines.append(f"fn main() -> int {{ let x = @black_box(3); let y = @black_box(5); let mut total = 0; {calls} if total != {total} {{ return 1 }} return 0 }}")
            generated.write_text("\n".join(lines) + "\n")
            stress_cases.append(generated)
        for source in [*CASES, *stress_cases]:
            stats = {k: {"compile_ns": [], "run_ns": [], "compile_rss_kib": [], "runtime_rss_kib": [], "compile_ipc": [], "runtime_ipc": [], "sizes": [], "hashes": set()} for k in compilers}
            expected = None
            for sample in range(-1, args.samples):
                order = ("before", "after") if sample % 2 == 0 else ("after", "before")
                for kind in order:
                    output = Path(tmp) / kind
                    elapsed, build = timed([str(compilers[kind]), "build", "-O2", str(source), "-o", str(output)], time_tool=time_tool, rss_divisor=rss_divisor)
                    if build.returncode:
                        raise RuntimeError(f"{kind} compile failed for {source.name}: {build.stderr.decode(errors='replace')}")
                    runtime, execution = timed([str(output)], time_tool=time_tool, rss_divisor=rss_divisor)
                    observed = (execution.returncode, execution.stdout, execution.stderr)
                    if expected is None:
                        expected = observed
                    if observed != expected or execution.returncode != 0:
                        raise RuntimeError(f"incorrect or inconsistent runtime result: {kind}, {source.name}: {observed!r}")
                    if sample >= 0:
                        data = output.read_bytes()
                        stats[kind]["compile_ns"].append(elapsed)
                        stats[kind]["run_ns"].append(runtime)
                        stats[kind]["compile_rss_kib"].append(build.max_rss_kib)
                        stats[kind]["runtime_rss_kib"].append(execution.max_rss_kib)
                        stats[kind]["sizes"].append(len(data))
                        stats[kind]["hashes"].add(hashlib.sha256(data).hexdigest())
                        if perf:
                            ipc, _ = with_ipc(perf, [str(compilers[kind]), "build", "-O2", str(source), "-o", str(output)], time_tool, rss_divisor)
                            run_ipc, perf_execution = with_ipc(perf, [str(output)], time_tool, rss_divisor)
                            if (perf_execution.returncode, perf_execution.stdout, perf_execution.stderr) != expected:
                                raise RuntimeError(f"perf execution result mismatch: {kind}, {source.name}")
                            stats[kind]["compile_ipc"].append(ipc)
                            stats[kind]["runtime_ipc"].append(run_ipc)
            case = {"source": "generated/" + source.name if source in stress_cases else str(source.relative_to(ROOT)), "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest()}
            for kind, values in stats.items():
                case[kind] = {"compile_median_ms": median_ms(values["compile_ns"]),
                              "compile_min_ms": round(min(values["compile_ns"]) / 1e6, 3),
                              "compile_max_ms": round(max(values["compile_ns"]) / 1e6, 3),
                              "runtime_median_ms": median_ms(values["run_ns"]),
                              "runtime_min_ms": round(min(values["run_ns"]) / 1e6, 3),
                              "runtime_max_ms": round(max(values["run_ns"]) / 1e6, 3),
                              "compile_peak_rss_kib_median": statistics.median(values["compile_rss_kib"]),
                              "compile_peak_rss_kib_min": min(values["compile_rss_kib"]),
                              "compile_peak_rss_kib_max": max(values["compile_rss_kib"]),
                              "runtime_peak_rss_kib_median": statistics.median(values["runtime_rss_kib"]),
                              "runtime_peak_rss_kib_min": min(values["runtime_rss_kib"]),
                              "runtime_peak_rss_kib_max": max(values["runtime_rss_kib"]),
                              "samples": {key: values[key] for key in ("compile_ns", "run_ns", "compile_rss_kib", "runtime_rss_kib")},
                              "binary_sizes": sorted(set(values["sizes"])),
                              "binary_sha256": sorted(values["hashes"])}
                if perf:
                    case[kind]["compile_ipc_median"] = statistics.median(values["compile_ipc"])
                    case[kind]["runtime_ipc_median"] = statistics.median(values["runtime_ipc"])
                    case[kind]["samples"]["compile_ipc"] = values["compile_ipc"]
                    case[kind]["samples"]["runtime_ipc"] = values["runtime_ipc"]
            for metric in ("compile_ns", "run_ns"):
                case[metric + "_paired_delta_pct"] = round(statistics.median(
                    (new / old - 1) * 100 for old, new in zip(stats["before"][metric], stats["after"][metric])), 2)
            result["cases"].append(case)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
