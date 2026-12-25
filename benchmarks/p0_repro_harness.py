#!/usr/bin/env python3
"""P0 wave: build-determinism harness.

Compiles every corpus file 10 times with the release golda binary into
separate temporary files and compares SHA-256 of the outputs.

Outputs:
  benchmarks/p0_repro_report.json  (raw per-run data)
  benchmarks/p0_repro_report.md    (summary table)

Read-only with respect to the compiler: this script never touches src/.
A file with more than one distinct hash is a *result*, not a failure of
this harness: the first diverging run and both hashes are recorded.
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
BIN = REPO / "target" / "release" / "golda"
REPORT_JSON = REPO / "benchmarks" / "p0_repro_report.json"
REPORT_MD = REPO / "benchmarks" / "p0_repro_report.md"

CORPUS = [
    "benchmarks/golda_05_futamura_simd_shader.gld",
    "benchmarks/golda_06_futamura_cyclic_vm.gld",
    "benchmarks/golda_07_futamura_cogen_regex.gld",
    "examples/01_hello.gld",
    "examples/05_superopt_showcase.gld",
    "examples/09_nextgen_optimizer.gld",
]

RUNS = 10
COMMAND = "./target/release/golda build <file> -o <tmp>"


def cargo_env():
    """Environment for cargo invocations (repo convention)."""
    env = dict(os.environ)
    local_bin = str(Path.home() / ".local" / "bin")
    if local_bin not in env.get("PATH", ""):
        env["PATH"] = local_bin + os.pathsep + env.get("PATH", "")
    env.setdefault(
        "RUSTFLAGS", "-C link-self-contained=no -C link-arg=-fuse-ld=bfd"
    )
    return env


def ensure_release_binary():
    """Build the release golda binary if it is not present."""
    if BIN.exists() and os.access(BIN, os.X_OK):
        print(f"[harness] release binary present: {BIN}", flush=True)
        return True
    if shutil.which("cargo", path=cargo_env()["PATH"]) is None:
        print(
            "[harness] FATAL: cargo not found on PATH "
            "(install via: pip install --break-system-packages rustc-bin)",
            flush=True,
        )
        return False
    print("[harness] release binary missing -> cargo build --release", flush=True)
    proc = subprocess.run(
        ["cargo", "build", "--release"],
        cwd=REPO,
        env=cargo_env(),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    tail = "\n".join(proc.stdout.strip().splitlines()[-15:])
    print(tail, flush=True)
    if proc.returncode != 0 or not BIN.exists():
        print(
            f"[harness] FATAL: cargo build --release failed (exit {proc.returncode})",
            flush=True,
        )
        return False
    print(f"[harness] release binary built: {BIN}", flush=True)
    return True


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def compile_once(src, out):
    """One golda build invocation; records exit code, size, sha256."""
    proc = subprocess.run(
        [str(BIN), "build", str(src), "-o", str(out)],
        cwd=REPO,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    rec = {"exit_code": proc.returncode}
    if out.exists():
        rec["size"] = out.stat().st_size
        rec["sha256"] = sha256_of(out)
    else:
        rec["size"] = None
        rec["sha256"] = None
    lines = proc.stdout.strip().splitlines()
    rec["output_tail"] = "\n".join(lines[-5:]) if lines else ""
    return rec


def run_corpus(tmpdir):
    results = []
    for rel in CORPUS:
        src = REPO / rel
        print(f"[harness] === {rel} ===", flush=True)
        if not src.exists():
            print(f"[harness]   MISSING corpus file, recorded and skipped", flush=True)
            results.append(
                {
                    "file": rel,
                    "exists": False,
                    "runs": [],
                    "distinct_hashes": 0,
                    "distinct_sha256": [],
                    "sizes": [],
                    "exit_codes": [],
                    "deterministic": None,
                    "first_divergence": None,
                    "error": "corpus file missing",
                }
            )
            continue
        runs = []
        for i in range(1, RUNS + 1):
            out = tmpdir / f"{src.stem}.run{i:02d}.bin"
            t0 = time.time()
            rec = compile_once(src, out)
            rec["run"] = i
            rec["seconds"] = round(time.time() - t0, 3)
            runs.append(rec)
            print(
                f"[harness]   run {i:2d}: exit={rec['exit_code']} "
                f"size={rec['size']} sha256={rec['sha256']}",
                flush=True,
            )
        hashes = [r["sha256"] for r in runs]
        distinct = sorted({h for h in hashes if h is not None})
        first_div = None
        if hashes and hashes[0] is not None:
            for r in runs[1:]:
                if r["sha256"] != hashes[0]:
                    first_div = {
                        "run": r["run"],
                        "sha256": r["sha256"],
                        "reference_run": 1,
                        "reference_sha256": hashes[0],
                    }
                    break
        results.append(
            {
                "file": rel,
                "exists": True,
                "runs": runs,
                "distinct_hashes": len(distinct),
                "distinct_sha256": distinct,
                "sizes": [r["size"] for r in runs],
                "exit_codes": [r["exit_code"] for r in runs],
                "deterministic": len(distinct) == 1
                and all(r["exit_code"] == 0 for r in runs),
                "first_divergence": first_div,
            }
        )
    return results


def render_md(report):
    lines = []
    lines.append("# P0 — build determinism report")
    lines.append("")
    lines.append(f"- Generated (UTC): {report['generated_utc']}")
    lines.append(f"- Binary: `{report['golda_binary']}`")
    lines.append(f"- Runs per file: {report['runs_per_file']}")
    lines.append(f"- Command: `{report['command']}`")
    lines.append("")
    lines.append(
        "| File | Runs | Distinct SHA-256 | Exit codes | "
        "Sizes (bytes) | Deterministic |"
    )
    lines.append("|---|---|---|---|---|---|")
    for f in report["files"]:
        if not f.get("exists"):
            lines.append(f"| {f['file']} | 0 | — (missing) | — | — | — |")
            continue
        sizes = f["sizes"]
        if all(s is not None for s in sizes):
            size_str = f"{min(sizes)}..{max(sizes)}"
        else:
            size_str = "n/a"
        lines.append(
            f"| {f['file']} | {len(f['runs'])} | {f['distinct_hashes']} | "
            f"{','.join(map(str, f['exit_codes']))} | {size_str} | "
            f"{'YES' if f['deterministic'] else 'NO'} |"
        )
    lines.append("")
    divs = [f for f in report["files"] if f.get("first_divergence")]
    if divs:
        lines.append("## First divergence per file")
        lines.append("")
        for f in divs:
            d = f["first_divergence"]
            lines.append(
                f"- **{f['file']}**: run {d['run']} hash `{d['sha256']}` "
                f"!= run {d['reference_run']} hash `{d['reference_sha256']}`"
            )
        lines.append("")
    else:
        lines.append(
            "No divergence: every file produced a single distinct hash "
            "across all runs."
        )
        lines.append("")
    lines.append("Raw per-run data: `benchmarks/p0_repro_report.json`.")
    lines.append("")
    return "\n".join(lines)


def main():
    started = datetime.now(timezone.utc).isoformat()
    if not ensure_release_binary():
        return 1

    tmpdir = Path(tempfile.mkdtemp(prefix="p0_repro_"))
    print(f"[harness] temp dir: {tmpdir}", flush=True)
    try:
        results = run_corpus(tmpdir)
    finally:
        shutil.rmtree(tmpdir, ignore_errors=True)

    report = {
        "generated_utc": started,
        "golda_binary": str(BIN),
        "runs_per_file": RUNS,
        "command": COMMAND,
        "files": results,
    }
    REPORT_JSON.write_text(json.dumps(report, indent=2) + "\n")
    REPORT_MD.write_text(render_md(report))
    print(f"[harness] wrote {REPORT_JSON}", flush=True)
    print(f"[harness] wrote {REPORT_MD}", flush=True)
    print("[harness] === summary ===", flush=True)
    for f in results:
        print(
            f"{f['file']}: distinct={f['distinct_hashes']} "
            f"deterministic={f['deterministic']}",
            flush=True,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
