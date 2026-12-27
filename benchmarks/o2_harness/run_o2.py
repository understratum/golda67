#!/usr/bin/env python3
"""O2 benchmark harness v1: Golda vs Rust vs C on the same tasks.

One command builds and runs every (task, implementation) pair, enforces the
correctness gate (stdout and exit code must equal the C -O2 reference for every
measured implementation), and writes results/o2_results.{json,md} plus raw logs.

Only the Python standard library is used. See README.md for the exact commands,
toolchain versions and discipline (separate target dirs, neutral source dir).

Exit status: 0 if every measured pair passes the correctness gate, 1 otherwise.
Blood is reported as NOT_MEASURED (never as a guessed number) when unavailable.
"""
import argparse
import hashlib
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
TASKS_DIR = HERE / "tasks"
TASKS = ["fib", "sort", "search", "arx"]

# (label, language, golda opt level or None)
IMPLS = [
    ("golda-O0", "golda", "-O0"),
    ("golda-O2", "golda", "-O2"),
    ("rust-O", "rust", None),
    ("c-O2", "c", None),
    ("blood", "blood", None),
]
REFERENCE = "c-O2"

# Linker flags used by every rustc invocation in this repo's sandbox (same as
# the cargo RUSTFLAGS convention in the gates). Override with O2_RUSTC_FLAGS.
DEFAULT_RUSTC_FLAGS = "-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd"


def run(cmd, cwd=None, env=None, timeout=600):
    return subprocess.run(
        cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout,
    )


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def tool_versions(golda):
    out = {}
    out["golda"] = run([golda, "--version"]).stdout.decode(errors="replace").strip() or "unknown"
    out["rustc"] = run(["rustc", "--version"]).stdout.decode(errors="replace").strip()
    out["cc"] = run(["cc", "--version"]).stdout.decode(errors="replace").splitlines()[0]
    out["python"] = platform.python_version()
    out["kernel"] = platform.release()
    out["machine"] = platform.machine()
    cpu = "unknown"
    try:
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                cpu = line.split(":", 1)[1].strip()
                break
    except OSError:
        pass
    out["cpu"] = cpu
    out["nproc"] = os.cpu_count()
    return out


def build_cmd(lang, opt, src, out, golda, rustc_flags):
    if lang == "golda":
        return [golda, "build", src, opt, "-o", out]
    if lang == "rust":
        return ["rustc", "-O", *rustc_flags.split(), "-o", out, src]
    if lang == "c":
        return ["cc", "-O2", "-o", out, src]
    raise ValueError(lang)


def blood_status():
    """Return (available: bool, reason: str) for the optional Blood path."""
    bin_path = os.environ.get("BLOOD_BIN", "").strip()
    if not bin_path:
        return False, "BLOOD_BIN not set"
    if not (os.path.isfile(bin_path) and os.access(bin_path, os.X_OK)):
        return False, f"BLOOD_BIN not an executable file: {bin_path}"
    return True, "BLOOD_BIN set"


def measure(task, label, lang, opt, args, work, rustc_flags, results_dir):
    rec = {"task": task, "impl": label, "status": "MEASURED"}
    src_dir = work / "src" / task
    src_name = {"golda": "golda.gld", "rust": "rust.rs", "c": "c.c"}[lang]
    src = src_dir / src_name
    if not src.exists():
        rec.update(status="NOT_MEASURED", reason=f"no source {src_name} for task {task}")
        return rec

    bdir = work / "bin" / task
    bdir.mkdir(parents=True, exist_ok=True)
    out = bdir / label
    if out.exists():
        out.unlink()

    # Build: median wall time of N builds; every build must succeed and yield
    # the same binary hash (determinism of the build itself is recorded).
    build_times, hashes = [], []
    for k in range(args.build_runs):
        if out.exists():
            out.unlink()
        cmd = build_cmd(lang, opt, str(src), str(out), args.golda, rustc_flags)
        t0 = time.perf_counter_ns()
        p = run(cmd, cwd=str(src_dir))
        build_times.append((time.perf_counter_ns() - t0) / 1e6)
        log = results_dir / "logs" / f"{task}.{label}.build{k + 1}.txt"
        log.write_bytes(p.stdout)
        if p.returncode != 0 or not out.exists():
            rec.update(status="BUILD_FAILED", build_exit=p.returncode,
                       reason=p.stdout.decode(errors="replace").strip().splitlines()[-1:] or ["?"])
            return rec
        hashes.append(sha256(out))
    rec["build_ms_median"] = round(statistics.median(build_times), 1)
    rec["build_ms_all"] = [round(x, 1) for x in build_times]
    rec["sha256"] = hashes[0]
    rec["build_hash_stable"] = len(set(hashes)) == 1

    # Run: N timed runs; stdout and exit code must be identical across runs.
    run_times, outs, codes = [], [], []
    for _ in range(args.runs):
        t0 = time.perf_counter_ns()
        p = run([str(out)], cwd=str(bdir), timeout=600)
        run_times.append((time.perf_counter_ns() - t0) / 1e6)
        outs.append(p.stdout)
        codes.append(p.returncode)
    rec["run_ms_median"] = round(statistics.median(run_times), 1)
    rec["run_ms_all"] = [round(x, 1) for x in run_times]
    rec["exit"] = codes[0]
    rec["stdout"] = outs[0].decode(errors="replace")
    rec["run_output_stable"] = len(set(outs)) == 1 and len(set(codes)) == 1
    (results_dir / "logs" / f"{task}.{label}.stdout.txt").write_bytes(outs[0])
    return rec


def blood_not_measured(task, reason):
    return {"task": task, "impl": "blood", "status": "NOT_MEASURED", "reason": reason}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--golda", default=os.environ.get("GOLDA_BIN", str(HERE.parents[1] / "target/release/golda")),
                    help="golda binary (default: $GOLDA_BIN or ./target/release/golda)")
    ap.add_argument("--runs", type=int, default=5, help="timed runs per binary (median reported)")
    ap.add_argument("--build-runs", type=int, default=3, help="builds per pair (median reported)")
    ap.add_argument("--tasks", default=",".join(TASKS))
    ap.add_argument("--results", default=str(HERE / "results"))
    ap.add_argument("--work", default="", help="neutral work dir (default: a fresh temp dir)")
    args = ap.parse_args(argv)

    golda = str(Path(args.golda).resolve())
    if not os.access(golda, os.X_OK):
        print(f"[o2] golda binary not found: {golda}", file=sys.stderr)
        return 2
    tasks = [t for t in args.tasks.split(",") if t]
    rustc_flags = os.environ.get("O2_RUSTC_FLAGS", DEFAULT_RUSTC_FLAGS)

    results_dir = Path(args.results)
    (results_dir / "logs").mkdir(parents=True, exist_ok=True)
    for old in (results_dir / "logs").glob("*.txt"):
        old.unlink()

    work = Path(args.work) if args.work else Path(tempfile.mkdtemp(prefix="o2_work_"))
    # Neutral source dir: copy task sources out of the repo so the repo path
    # cannot leak into binaries or build logs.
    for t in tasks:
        dst = work / "src" / t
        if dst.exists():
            shutil.rmtree(dst)
        dst.mkdir(parents=True)
        for f in (TASKS_DIR / t).iterdir():
            shutil.copy(f, dst / f.name)

    b_ok, b_reason = blood_status()
    records = []
    for t in tasks:
        for label, lang, opt in IMPLS:
            if lang == "blood":
                if not b_ok:
                    records.append(blood_not_measured(t, b_reason))
                else:
                    # No Blood sources ship with this harness (Blood syntax is not
                    # verified here); report honestly instead of guessing.
                    records.append(blood_not_measured(t, "BLOOD_BIN set, but no blood source in tasks/"))
                continue
            print(f"[o2] {t} {label} ...", flush=True)
            records.append(measure(t, label, lang, opt, args, work, rustc_flags, results_dir))

    # Correctness gate: every measured implementation must match the reference
    # (stdout and exit code) for the same task.
    gate_fail = []
    for t in tasks:
        ref = next((r for r in records if r["task"] == t and r["impl"] == REFERENCE), None)
        for r in records:
            if r["task"] != t or r["status"] != "MEASURED":
                continue
            if ref is None or ref["status"] != "MEASURED":
                r["gate"] = "NO_REFERENCE"
                gate_fail.append(f"{t}/{r['impl']}: reference {REFERENCE} not measured")
                continue
            ok = r["stdout"] == ref["stdout"] and r["exit"] == ref["exit"] and r["run_output_stable"]
            r["gate"] = "PASS" if ok else "FAIL"
            if not ok:
                gate_fail.append(f"{t}/{r['impl']}: stdout/exit differs from {REFERENCE}")
    for r in records:
        if r["status"] == "MEASURED":
            ref = next(x for x in records if x["task"] == r["task"] and x["impl"] == REFERENCE)
            if ref.get("status") == "MEASURED" and ref["run_ms_median"] > 0:
                r["ratio_vs_c_O2"] = round(r["run_ms_median"] / ref["run_ms_median"], 2)

    env = tool_versions(golda)
    report = {"env": env, "runs": args.runs, "build_runs": args.build_runs,
              "reference": REFERENCE, "rustc_flags": rustc_flags,
              "blood": {"available": b_ok, "reason": b_reason}, "records": records,
              "gate_failures": gate_fail, "gate": "PASS" if not gate_fail else "FAIL"}
    (results_dir / "o2_results.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    (results_dir / "o2_results.md").write_text(render_md(report))
    print(render_md(report))
    if gate_fail:
        print("[o2] CORRECTNESS GATE FAILED:", *gate_fail, sep="\n  ", file=sys.stderr)
        return 1
    print("[o2] CORRECTNESS GATE PASSED")
    return 0


def render_md(rep):
    lines = []
    e = rep["env"]
    lines.append("# O2 benchmark results (v1)\n")
    lines.append(f"- golda: `{e['golda']}`; rustc: `{e['rustc']}`; cc: `{e['cc']}`; python {e['python']}")
    lines.append(f"- machine: {e['machine']}, kernel {e['kernel']}, {e['nproc']} CPUs, CPU: {e['cpu']}")
    lines.append(f"- timing: median of {rep['runs']} runs (run) and {rep['build_runs']} builds (build), wall clock in ms")
    lines.append(f"- reference for correctness and ratio: `{rep['reference']}`; rustc flags: `{rep['rustc_flags']}`")
    lines.append(f"- correctness gate: **{rep['gate']}**" + (f" ({'; '.join(rep['gate_failures'])})" if rep["gate_failures"] else ""))
    lines.append(f"- Blood: {'available' if rep['blood']['available'] else 'NOT_MEASURED'} ({rep['blood']['reason']})\n")
    lines.append("| task | impl | status | build ms (median) | run ms (median) | ratio vs c-O2 | sha256 (16) | gate | stdout / exit |")
    lines.append("|---|---|---|---:|---:|---:|---|---|---|")
    for r in rep["records"]:
        if r["status"] == "MEASURED":
            so = r["stdout"].strip().replace("|", "\\|")
            lines.append(f"| {r['task']} | {r['impl']} | MEASURED | {r['build_ms_median']} | {r['run_ms_median']} | "
                         f"{r.get('ratio_vs_c_O2', '-')} | {r['sha256'][:16]} | {r.get('gate', '-')} | `{so}` exit={r['exit']} |")
        else:
            reason = r.get("reason", "")
            if isinstance(reason, list):
                reason = " ".join(reason)
            lines.append(f"| {r['task']} | {r['impl']} | {r['status']} | - | - | - | - | - | {reason} |")
    lines.append("")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    sys.exit(main())
