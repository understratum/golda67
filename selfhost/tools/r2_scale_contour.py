#!/usr/bin/env python3
"""R2 slice 1 (A7): the scale-measurement contour of the B0 core.

What it measures, and how a number here can be read
---------------------------------------------------
For every rung of the object ladder (127 -> 1k -> 16k -> 64k, emitted by
selfhost/tools/r2_scale_gen.py) and for every shape (dense = all objects in one function,
spread = objects distributed over reachable functions), this harness runs the real compiler
and records:

  outcome       "0" / a non-zero exit code / "timeout" / "signal-N"
  wall_ms       monotonic wall time of the compiler invocation
  cpu_ms        ru_utime + ru_stime of the compiler process (os.wait4 rusage, not sampling)
  peak_kib      ru_maxrss of the compiler process - exact peak resident set, kernel accounting
  codes         every E-coded diagnostic the compiler printed
  objects       declarations in the generated source, with the source sha256 as identity

Methodology, stated with the digits because numbers without methodology are not published:
  * one compiler process per cell, so rusage cannot be contaminated by an earlier cell; the
    measurement is taken by a thin wrapper that reaps that process with `os.wait4` and writes
    its rusage to a side file - no /proc polling, no runner-total memory;
  * a cell that exceeds `--budget` is killed as a process group and recorded as `timeout`,
    which is a legitimate B0 outcome and is never averaged into a pass;
  * `build -O2` (release pipeline) and `check` (front end only) are both recorded because they
    trip different budgets; `-O0` is available for a debug-profile control run;
  * every cell is measured `--repeats` times: the median is reported and a cell whose *outcome*
    differs across repeats is labelled FLAKY instead of averaged;
  * nothing here chooses sparse vs dense. It only produces the memory / access / growth columns
    that decision needs (docs/GOLDA_FULL_REWRITE_PLAN.md, section R2).

Fail-closed gates (any violation exits non-zero):
  G1 silent wrap: a dense rung with more objects than the recorded mask domain (from
     selfhost/r2/limits-inventory.json) must be *diagnosed*. Accepting it with no E-code means
     the place mask aliased object 0 instead of refusing - the failure the R2 gates exist to catch.
  G2 unexplained failure: a non-zero exit with no E-coded diagnostic and no panic text is not a
     measurement; it fails closed.
  G3 diagnosed exhaustion only: a panic, an abort signal, or exit 101 fails closed - resource
     exhaustion must be a diagnosed error, never a proof (owner decision,
     docs/AGENT_COORDINATION.md journal entry 90878ef).
  G4 broken probe: a cell that reports zero objects, or whose generated source does not match
     the committed ladder ledger sha256, fails closed.

Usage (CI):
  python3 selfhost/tools/r2_scale_contour.py --no-build --rungs 127,1000,16000,64000 \
      --shapes dense,spread --verbs build,check --profiles release --repeats 3 --annotate
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

try:
    import resource  # noqa: F401  POSIX accounting; kept for the fallback below
except ImportError:  # pragma: no cover
    resource = None

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import r2_scale_gen as gen  # noqa: E402  same-repository generator, deterministic by contract
import r2_wrap_gates as wrap  # noqa: E402

ANSI = re.compile(r"\x1b\[[0-9;]*m")
PCODE = re.compile(r"\bE\d{4}\b")
PANIC = re.compile(r"panicked at|stack overflow|attempt to (add|subtract|multiply|shift|negate) with overflow"
                   r"|index out of bounds|capacity overflow")
LADDER_LEDGER = ROOT / "selfhost" / "r2" / "scale" / "ladder.json"
INVENTORY = ROOT / "selfhost" / "r2" / "limits-inventory.json"


def digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


# ------------------------------------------------------------------ child (rusage) mode
def child_main(argv: list[str]) -> int:
    """Run one command, reap it with os.wait4, write its rusage to --meta.

    stdout/stderr are inherited so the parent captures the compiler output through the same
    pipes, while the exit status and resource usage come from the kernel.
    """
    meta = Path(argv[argv.index("--meta") + 1])
    budget = float(argv[argv.index("--budget") + 1]) if "--budget" in argv else 240.0
    cmd = argv[argv.index("--") + 1:]
    started = time.monotonic_ns()
    p = subprocess.Popen(cmd, start_new_session=True)
    deadline = time.monotonic() + budget
    timed_out = False
    status, ru = 0, None
    while True:
        try:
            pid, status, kid = os.wait4(p.pid, os.WNOHANG)
        except ChildProcessError:
            pid, status, kid = p.pid, status, None
            break
        if pid:
            ru = kid
            break
        if time.monotonic() > deadline:
            timed_out = True
            try:
                os.killpg(os.getpgid(p.pid), signal.SIGKILL)
            except OSError:
                p.kill()
            try:
                _, status, kid = os.wait4(p.pid, 0)
                ru = ru or kid
            except ChildProcessError:
                pass
            break
        time.sleep(0.01)
    p.returncode = os.waitstatus_to_exitcode(status) if not timed_out else -9
    if ru is None:
        ru = type("R", (), dict(ru_utime=0.0, ru_stime=0.0, ru_maxrss=0))()
    exit_code = None if timed_out else os.waitstatus_to_exitcode(status)
    meta.write_text(json.dumps(dict(
        exit=("timeout" if timed_out else exit_code),
        cpu_ms=round((ru.ru_utime + ru.ru_stime) * 1000, 1),
        peak_kib=int(ru.ru_maxrss), wall_ms=round((time.monotonic_ns() - started) / 1e6, 1),
    )))
    return 0


# ------------------------------------------------------------------ one cell
def command(exe: Path, cell: dict, src: Path, out: Path) -> list[str]:
    if cell["verb"] == "build":
        return [str(exe), "build", {"debug": "-O0", "release": "-O2"}[cell["profile"]], str(src),
                "-o", str(out / "out")]
    return [str(exe), cell["verb"], str(src)]


def measure(exe: Path, cell: dict, source: str, budget: float, env: dict) -> dict:
    with tempfile.TemporaryDirectory(prefix="golda-r2-cell-") as d:
        tmp = Path(d)
        src = tmp / f"{cell['shape']}_{cell['rung']}.gld"
        src.write_text(source)
        meta = tmp / "meta.json"
        argv = [sys.executable, str(Path(__file__).resolve()), "--child", "--meta", str(meta),
                "--budget", str(budget), "--", *map(str, command(exe, cell, src, tmp))]
        started = time.monotonic_ns()
        try:
            p = subprocess.run(argv, cwd=tmp, env=env, capture_output=True, text=True,
                               errors="replace", timeout=budget + 60)
            stdout, stderr = p.stdout, p.stderr
            outer_rc = p.returncode
        except subprocess.TimeoutExpired as e:
            stdout, stderr, outer_rc = str(e.stdout or ""), str(e.stderr or ""), "wrapper-timeout"
        try:
            record = json.loads(meta.read_text())
        except (OSError, ValueError):
            record = dict(exit="unrecorded", cpu_ms=None, peak_kib=None, wall_ms=None)
    text = ANSI.sub("", stdout + stderr)
    first = next((re.sub(r"\s+", " ", l).strip()[:150] for l in text.splitlines() if PCODE.search(l)), "")
    row = dict(cell)
    row.update(outcome=str(record["exit"]), codes=sorted(set(PCODE.findall(text))),
               panic=bool(PANIC.search(text)), message=first,
               cpu_ms=record["cpu_ms"], peak_kib=record["peak_kib"],
               wall_ms=record["wall_ms"] or round((time.monotonic_ns() - started) / 1e6, 1),
               objects=source.count("black_box("), source_sha256=digest(source),
               source_bytes=len(source.encode()), outer_rc=outer_rc)
    return row


def locate(exe: Path, verb: str, profile: str, budget: float, env: dict, domain: int,
           lo: int, hi: int, probes: int, results: list[dict]) -> dict:
    """Bisect the largest dense rung the compiler completes, so the wall is a number and not a guess.

    `lo` starts accepted and `hi` rejected, which is the invariant the loop maintains; every probe
    is appended to `results` as an ordinary dense cell, so the same G1/G2/G3 gates judge it.
    """
    used, row = 0, None
    while hi - lo > 1 and used < probes:
        mid = (lo + hi) // 2
        source = gen.emit(mid, "dense")
        row = measure(exe, dict(rung=mid, shape="dense", verb=verb, profile=profile), source, budget, env)
        row["probe"] = True
        results.append(row)
        used += 1
        print(f"R2_SCALE_PROBE verb={verb} profile={profile} probe={used} objects={mid} rc={row['outcome']} "
              f"codes={','.join(row['codes']) or '-'} wall_ms={row['wall_ms']} cpu_ms={row['cpu_ms']} "
              f"peak_kib={row['peak_kib']}", flush=True)
        if row["outcome"] == "0":
            lo = mid
        else:
            hi = mid
    return dict(verb=verb, profile=profile, accepted_objects=lo, rejected_objects=hi,
                probes=used, domain=domain,
                last_message=row["message"] if row else "",
                silent=lo > domain)

def locate_tree(exe: Path, verb: str, profile: str, budget: float, env: dict,
                lo_f: int, hi_f: int, probes: int, results: list[dict]) -> dict:
    """Bisect the tree shape's wall on the function axis (the E0905 measured in slice 1).

    The tree shape holds TREE_PER_FUNCTION (2) objects per function plus `main`, so F functions
    is exactly 2*(F-1) objects and the two axes cannot be separated inside this shape alone -
    that is what the spread control (same object counts, 25x fewer functions) is for. Unlike
    `locate`, both bracket ends are probed end-to-end before bisecting: the slice-1 run showed
    8001 functions completing and 32001 refused, but a contour that publishes a bracket it never
    probed on this tree would be quoting the last run, not measuring this one. Every probe is
    appended to `results` as an ordinary tree cell, so the same G1-G4 gates judge it, and the
    first refusal line is carried from the smallest refused probe actually observed.
    """
    used = 0

    def probe(f: int) -> dict:
        nonlocal used
        rung = 2 * (f - 1)
        row = measure(exe, dict(rung=rung, shape="tree", verb=verb, profile=profile),
                      gen.emit(rung, "tree"), budget, env)
        row["probe"] = True
        results.append(row)
        used += 1
        print(f"R2_SCALE_PROBE verb={verb} profile={profile} probe={used} shape=tree functions={f} "
              f"objects={rung} rc={row['outcome']} codes={','.join(row['codes']) or '-'} "
              f"wall_ms={row['wall_ms']} cpu_ms={row['cpu_ms']} peak_kib={row['peak_kib']}", flush=True)
        return row

    lo_row = probe(lo_f)
    if lo_row["outcome"] != "0":
        return dict(verb=verb, profile=profile, shape="tree", bracketed=False,
                    reason=f"lo bracket {lo_f} functions already refused (outcome {lo_row['outcome']})",
                    accepted_functions=None, refused_functions=lo_f,
                    accepted_objects=None, refused_objects=2 * (lo_f - 1), probes=used,
                    refusal_message=lo_row["message"], refusal_codes=lo_row["codes"])
    hi_row = probe(hi_f)
    if hi_row["outcome"] == "0":
        return dict(verb=verb, profile=profile, shape="tree", bracketed=False,
                    reason=f"hi bracket {hi_f} functions completed; the wall is above this range",
                    accepted_functions=hi_f, refused_functions=None,
                    accepted_objects=2 * (hi_f - 1), refused_objects=None, probes=used,
                    refusal_message="", refusal_codes=[])
    refused_row = hi_row
    lo, hi = lo_f, hi_f
    while hi - lo > 1 and used < probes:
        mid = (lo + hi) // 2
        row = probe(mid)
        if row["outcome"] == "0":
            lo = mid
        else:
            hi = mid
            refused_row = row
    return dict(verb=verb, profile=profile, shape="tree", bracketed=(hi - lo == 1),
                reason="" if hi - lo == 1 else f"probe budget exhausted with bracket {lo}..{hi} functions",
                accepted_functions=lo, refused_functions=hi,
                accepted_objects=2 * (lo - 1), refused_objects=2 * (hi - 1), probes=used,
                refusal_message=refused_row["message"] if refused_row else "",
                refusal_codes=refused_row["codes"] if refused_row else [])


def owner_trip_probe(exe: Path, tier: int, form: str, trips: int, budget: float, env: dict) -> dict:
    """Compile one owner-trip program at one golda tier and report outcome/code/message.

    The tier is a golda `-O<level>` flag on the build verb, independent of the cargo profile the
    binary was built with, so this probe does not go through `measure`/`command` (which map the
    cargo profile to -O0/-O2). Round-trip programs contain no black_box objects by construction,
    so they are deliberately not ladder cells and never enter the gate table; the bisection that
    owns them publishes its own record with the first refusal line verbatim.
    """
    source = gen.owner_trip_a3(trips) if form == "a3" else gen.owner_trip(form, trips)
    with tempfile.TemporaryDirectory(prefix="golda-r2-owner-") as d:
        tmp = Path(d)
        src = tmp / f"owner_{form}.gld"
        src.write_text(source)
        started = time.monotonic_ns()
        try:
            p = subprocess.run([str(exe), "build", f"-O{tier}", str(src), "-o", str(tmp / "out")],
                               cwd=tmp, env=env, capture_output=True, text=True,
                               errors="replace", timeout=budget + 60)
            text, outcome = ANSI.sub("", p.stdout + p.stderr), str(p.returncode)
        except subprocess.TimeoutExpired as e:
            text, outcome = ANSI.sub("", str(e.stdout or "") + str(e.stderr or "")), "timeout"
        wall_ms = round((time.monotonic_ns() - started) / 1e6, 1)
    first = next((re.sub(r"\s+", " ", l).strip()[:150] for l in text.splitlines() if PCODE.search(l)), "")
    return dict(outcome=outcome, codes=sorted(set(PCODE.findall(text))), message=first, wall_ms=wall_ms)


def locate_owner_fact(exe: Path, tier: int, form: str, hi: int, probes: int,
                      budget: float, env: dict) -> dict:
    """Bisect round-trips in one main() to the first E0901 owner-fact budget refusal (stage-4 M3).

    Both bracket ends are probed on this tree (0 round-trips must compile; `hi` must refuse or
    the wall is reported unbracketed above the range). The smallest refused probe's message and
    codes are carried verbatim: at some tiers a different budget (e.g. borrow-solver work) may
    trip first, and that refusal - not the budget we hoped for - is the measurement.
    """
    used = 0

    def probe(trips: int) -> dict:
        nonlocal used
        row = owner_trip_probe(exe, tier, form, trips, budget, env)
        used += 1
        print(f"R2_OWNER_PROBE form={form} tier=O{tier} probe={used} trips={trips} rc={row['outcome']} "
              f"codes={','.join(row['codes']) or '-'} wall_ms={row['wall_ms']}", flush=True)
        return row

    lo_row = probe(0)
    if lo_row["outcome"] != "0":
        return dict(form=form, tier=f"O{tier}", bracketed=False,
                    reason=f"zero round-trips refused (outcome {lo_row['outcome']})",
                    accepted_trips=None, refused_trips=0, probes=used,
                    refusal_message=lo_row["message"], refusal_codes=lo_row["codes"])
    hi_row = probe(hi)
    if hi_row["outcome"] == "0":
        return dict(form=form, tier=f"O{tier}", bracketed=False,
                    reason=f"{hi} round-trips compiled; the wall is above this range",
                    accepted_trips=hi, refused_trips=None, probes=used,
                    refusal_message="", refusal_codes=[])
    refused_row = hi_row
    lo, hi_f = 0, hi
    while hi_f - lo > 1 and used < probes:
        mid = (lo + hi_f) // 2
        row = probe(mid)
        if row["outcome"] == "0":
            lo = mid
        else:
            hi_f = mid
            refused_row = row
    return dict(form=form, tier=f"O{tier}", bracketed=(hi_f - lo == 1),
                reason="" if hi_f - lo == 1 else f"probe budget exhausted with bracket {lo}..{hi_f} trips",
                accepted_trips=lo, refused_trips=hi_f, probes=used,
                refusal_message=refused_row["message"] if refused_row else "",
                refusal_codes=refused_row["codes"] if refused_row else [])


# ------------------------------------------------------------------ aggregation
def fit_slope(points):
    """Least-squares slope of y against object count, with the scatter made visible.

    The first published version took a two-endpoint ratio. On CI at repeats=1 that gave -4.5 KiB per
    object for the accepted dense region, which is physically impossible: the ~22 MiB RSS floor of a
    short compiler run scatters by more than 32 objects of real growth. Fitting every completed rung
    and publishing max_abs_residual next to the slope lets a reader check whether the slope exceeds
    the noise instead of having to trust it.
    """
    n = len(points)
    if n < 2:
        return None
    sx = sum(x for x, _ in points)
    sy = sum(y for _, y in points)
    sxx = sum(x * x for x, _ in points)
    sxy = sum(x * y for x, y in points)
    denom = n * sxx - sx * sx
    if denom == 0:
        return None
    slope = (n * sxy - sx * sy) / denom
    intercept = (sy - slope * sx) / n
    resid = [y - (slope * x + intercept) for x, y in points]
    sst = sum((y - sy / n) ** 2 for _, y in points)
    r2 = 1.0 - sum(r * r for r in resid) / sst if sst else 1.0
    return dict(n=n, slope=slope, r2=r2, max_abs_residual=max(abs(r) for r in resid))


def summarize(table: list[dict], domains: list[int]) -> dict:
    domain = max(domains) if domains else 0
    by: dict[tuple, list[dict]] = {}
    for row in table:
        by.setdefault((row["rung"], row["shape"], row["verb"], row["profile"]), []).append(row)

    def med(rows, key):
        values = [r[key] for r in rows if isinstance(r.get(key), (int, float))]
        return statistics.median(values) if values else 0

    def spread_of(rows, key):
        values = [r[key] for r in rows if isinstance(r.get(key), (int, float))]
        return (min(values), max(values)) if values else (0, 0)

    ladder, flaky = [], []
    for (rung, shape, verb, profile), rows in sorted(by.items()):
        outcomes = {r["outcome"] for r in rows}
        entry = dict(rung=rung, shape=shape, verb=verb, profile=profile, objects=rows[0]["objects"],
                     outcome="/".join(sorted(outcomes)),
                     codes=sorted({c for r in rows for c in r["codes"]}),
                     wall_ms=round(med(rows, "wall_ms"), 1), cpu_ms=round(med(rows, "cpu_ms"), 1),
                     peak_kib=round(med(rows, "peak_kib")), panic=any(r["panic"] for r in rows),
                     repeats=len(rows),
                     wall_ms_min=round(spread_of(rows, "wall_ms")[0], 1),
                     wall_ms_max=round(spread_of(rows, "wall_ms")[1], 1),
                     peak_kib_min=round(spread_of(rows, "peak_kib")[0]),
                     peak_kib_max=round(spread_of(rows, "peak_kib")[1]),
                     messages=[r["message"] for r in rows if r["message"]][:1],
                     source_bytes=rows[0].get("source_bytes", 0),
                     probe=any(r.get("probe") for r in rows))
        ladder.append(entry)
        if len(outcomes) > 1:
            flaky.append(f"{shape}/{rung}/{verb}/{profile}: {entry['outcome']}")

    def rungs(shape, verb, profile, test):
        return [e["rung"] for e in ladder if e["shape"] == shape and e["verb"] == verb
                and e["profile"] == profile and test(e["outcome"])]

    per_object, diagnosed = {}, []
    for shape in ("dense", "spread", "tree"):
        for verb in ("build", "check"):
            for profile in ("debug", "release"):
                # Growth is measured over rungs the compiler *completed*: a rejected cell has
                # paid only for diagnosis, and mixing the two would report a slope the model
                # never actually exhibited.
                rows = [e for e in ladder if e["shape"] == shape and e["verb"] == verb
                        and e["profile"] == profile and e["objects"] and e["outcome"] == "0"
                        and not e.get("probe")]
                for e in ladder:
                    if e["shape"] == shape and e["verb"] == verb and e["profile"] == profile \
                            and e["outcome"] != "0" and not e.get("probe"):
                        diagnosed.append(dict(rung=e["rung"], shape=shape, verb=verb, profile=profile,
                                              objects=e["objects"], outcome=e["outcome"],
                                              codes=e["codes"], wall_ms=e["wall_ms"],
                                              cpu_ms=e["cpu_ms"], peak_kib=e["peak_kib"]))
                if len(rows) < 2:
                    continue
                small, big = rows[0], rows[-1]
                d_obj = max(1, big["objects"] - small["objects"])
                ms_fit = fit_slope([(e["objects"], e["wall_ms"]) for e in rows])
                rss_fit = fit_slope([(e["objects"], float(e["peak_kib"])) for e in rows])
                entry = dict(
                    from_rung=small["rung"], to_rung=big["rung"],
                    from_objects=small["objects"], to_objects=big["objects"],
                    accepted_rungs=len(rows),
                    ms_per_1k_objects=round((big["wall_ms"] - small["wall_ms"]) * 1000 / d_obj, 1),
                    kib_per_object=round((big["peak_kib"] - small["peak_kib"]) / d_obj, 3),
                    wall_ratio=round(big["wall_ms"] / small["wall_ms"], 2) if small["wall_ms"] else None,
                    rss_ratio=round(big["peak_kib"] / small["peak_kib"], 2) if small["peak_kib"] else None)
                if ms_fit:
                    entry["ms_per_object_fit"] = round(ms_fit["slope"], 4)
                    entry["ms_fit_r2"] = round(ms_fit["r2"], 3)
                    entry["ms_fit_max_resid_ms"] = round(ms_fit["max_abs_residual"], 1)
                if rss_fit:
                    entry["kib_per_object_fit"] = round(rss_fit["slope"], 4)
                    entry["rss_fit_r2"] = round(rss_fit["r2"], 3)
                    entry["rss_fit_max_resid_kib"] = round(rss_fit["max_abs_residual"], 1)
                # The cost of refusal belongs next to the growth of acceptance: "exhaustion is a
                # diagnosed error, not a proof" means the reader must see what a rejected rung paid.
                refusals = [d for d in diagnosed if d["shape"] == shape and d["verb"] == verb
                            and d["profile"] == profile]
                if refusals:
                    worst = max(refusals, key=lambda d: d["objects"])
                    entry["refused_at_objects"] = worst["objects"]
                    entry["refused_wall_ms"] = worst["wall_ms"]
                    entry["refused_peak_kib"] = worst["peak_kib"]
                per_object[f"{shape}-{verb}-{profile}"] = entry
    return dict(mask_domain=domain, mask_domains=domains, ladder=[e for e in ladder if not e.get("probe")],
                flaky=flaky, diagnosed=diagnosed,
                dense_accepted=rungs("dense", "build", "release", lambda o: o == "0"),
                dense_diagnosed=rungs("dense", "build", "release", lambda o: o != "0"),
                spread_accepted=rungs("spread", "build", "release", lambda o: o == "0"),
                spread_diagnosed=rungs("spread", "build", "release", lambda o: o != "0"),
                per_object=per_object)


def gate(table: list[dict], summary: dict) -> list[str]:
    failures = []
    domain = summary["mask_domain"]
    for row in table:
        tag = f"{row['shape']}/{row['rung']}/{row['verb']}/{row['profile']}/r{row.get('repeat', 0)}"
        if row["objects"] <= 0:
            failures.append(f"G4 broken probe: {tag} produced 0 objects")
        if row["shape"] == "dense" and row["outcome"] == "0" and row["objects"] > domain and not row["codes"]:
            failures.append(f"G1 silent wrap: {tag} accepted {row['objects']} objects with no diagnostic, "
                            f"but the fixed place-mask domain is {domain}")
        if row["outcome"] not in ("0", "timeout", "unrecorded") and not row["codes"] and not row["panic"]:
            failures.append(f"G2 unexplained failure: {tag} exit {row['outcome']} without an E-coded diagnostic")
        if row["panic"] or row["outcome"] == "101" or row["outcome"].startswith("signal"):
            failures.append(f"G3 undiagnosed exhaustion: {tag} panicked/aborted (outcome {row['outcome']})")
        if row["outcome"] == "unrecorded":
            failures.append(f"G4 broken probe: {tag} wrote no rusage record (wrapper rc {row['outer_rc']})")
    for wall in summary.get("walls", []):
        if wall["silent"]:
            failures.append(f"G1 silent wrap: the {wall['verb']}/{wall['profile']} dense ladder completes at "
                            f"{wall['accepted_objects']} objects, above the fixed place-mask domain "
                            f"{wall['domain']}, and the first refusal is only at {wall['rejected_objects']}")
    for row in summary["flaky"]:
        print(f"NOTE flaky cell, outcome differs across repeats: {row}")
    return failures


def markdown(summary: dict, table: list[dict], head: str, budget: float, repeats: int,
             inventory: dict, failures: list[str]) -> str:
    lines = [f"**R2 scale contour** - head `{head[:7]}`, median of {repeats} repeats, wall budget "
             f"{budget:.0f}s per cell. `cpu_ms`/`peak_kib` are `os.wait4` rusage of the compiler "
             f"process itself; `objects` are `black_box` declarations in the generated source; "
             f"each cell ran in its own process, so nothing is contaminated by an earlier rung.", ""]
    for profile in sorted({e["profile"] for e in summary["ladder"]}):
        rows = [e for e in summary["ladder"] if e["profile"] == profile]
        if not rows:
            continue
        lines += [f"Profile `{profile}`:", "",
                  "| objects | shape | verb | outcome | E-codes | wall_ms | cpu_ms | peak_kib | source bytes |",
                  "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
        for e in rows:
            lines.append(f"| {e['objects']} | {e['shape']} | {e['verb']} | `{e['outcome']}` | "
                         f"{', '.join(e['codes']) or '-'} | {e['wall_ms']} | {e['cpu_ms']} | {e['peak_kib']} | "
                         f"{e.get('source_bytes', 0)} |")
        lines.append("")
    def fmt(name):
        return ", ".join(str(v) for v in summary[name]) if summary[name] else "none"
    lines += [f"- dense rungs accepted: **{fmt('dense_accepted')}**; dense rungs diagnosed: "
              f"**{fmt('dense_diagnosed')}**",
              f"- spread rungs accepted: **{fmt('spread_accepted')}**; spread rungs diagnosed: "
              f"**{fmt('spread_diagnosed')}**",
              f"- fixed place-mask domain from the limits inventory: **{summary['mask_domain']}** "
              f"(all widths: {summary['mask_domains']}; inventory fingerprint "
              f"`{inventory.get('fingerprint', 'absent')}`, counts {inventory.get('counts')})", ""]
    if summary.get("walls"):
        lines += ["Located walls (bisection over the dense ladder, so the number is the boundary and "
                  "not the closest rung we happened to try):", ""]
        for w in summary["walls"]:
            flag = " - SILENT past the mask domain" if w["silent"] else ""
            lines.append(f"- `{w['verb']}` / `{w['profile']}`: completes at **{w['accepted_objects']}** "
                         f"objects in one function, first refusal at **{w['rejected_objects']}**, "
                         f"{w['probes']} probes{flag}")
            if w["last_message"]:
                lines.append(f"  - first refusal said: `{w['last_message'][:120]}`")
        lines.append("")
    if summary.get("tree_walls"):
        lines += ["Tree function-axis wall (bisection over tree functions; 2 objects per function "
                  "plus main; both bracket ends probed on this tree, not assumed):", ""]
        for w in summary["tree_walls"]:
            if w["bracketed"]:
                lines.append(f"- `{w['verb']}` / `{w['profile']}`: completes at "
                             f"**{w['accepted_functions']}** functions ({w['accepted_objects']} objects), "
                             f"first refusal at **{w['refused_functions']}** functions "
                             f"({w['refused_objects']} objects), {w['probes']} probes")
            else:
                lines.append(f"- `{w['verb']}` / `{w['profile']}`: **not bracketed** - {w.get('reason')}, "
                             f"{w['probes']} probes")
            if w.get("refusal_message"):
                lines.append(f"  - first refusal said: `{w['refusal_message'][:120]}`")
        lines.append("")
    if summary.get("owner_fact_walls"):
        lines += ["Owner-fact budget wall (bisection over round-trips in one main(), per golda tier; "
                  "both bracket ends probed, first refusal carried verbatim):", ""]
        for w in summary["owner_fact_walls"]:
            if w["bracketed"]:
                lines.append(f"- form `{w['form']}` tier `{w['tier']}`: completes at "
                             f"**{w['accepted_trips']}** round-trips, first refusal at "
                             f"**{w['refused_trips']}**, {w['probes']} probes")
            else:
                lines.append(f"- form `{w['form']}` tier `{w['tier']}`: **not bracketed** - {w.get('reason')}, "
                             f"{w['probes']} probes")
            if w.get("refusal_message"):
                lines.append(f"  - first refusal said: `{w['refusal_message'][:120]}`")
        lines.append("")
    if summary["flaky"]:
        lines += ["Flaky cells, outcome differs across repeats and therefore not averaged: "
                  + "; ".join(summary["flaky"]), ""]
    lines += ["Growth of the accepted region, per series. `fit` is least squares over every completed "
              "rung and is the number to use; the two-endpoint ratio is kept only for comparison with "
              "the first published run. Where the fit's max residual is comparable to its slope the "
              "region is too small, or repeats too few, to support a slope claim at all - that is a "
              "measurement result, not a defect.", ""]
    for key, v in sorted(summary["per_object"].items()):
        lines.append(f"- `{key}`: {v['accepted_rungs']} accepted rungs "
                     f"({v['from_objects']} -> {v['to_objects']} objects), "
                     f"fit {v.get('ms_per_object_fit')} ms/object (r2 {v.get('ms_fit_r2')}, "
                     f"max resid {v.get('ms_fit_max_resid_ms')} ms), "
                     f"{v.get('kib_per_object_fit')} KiB/object (r2 {v.get('rss_fit_r2')}, "
                     f"max resid {v.get('rss_fit_max_resid_kib')} KiB); "
                     f"endpoint {v['ms_per_1k_objects']} ms/1k objects, {v['kib_per_object']} KiB/object, "
                     f"wall x{v['wall_ratio']}, rss x{v['rss_ratio']}"
                     + (f"; refused at {v['refused_at_objects']} objects costing "
                        f"{v['refused_wall_ms']} ms / {v['refused_peak_kib']} KiB"
                        if "refused_at_objects" in v else ""))
    if not summary["per_object"]:
        lines.append("- no shape/verb pair has two completed rungs, so no slope can be published yet")
    if summary["diagnosed"]:
        lines += ["", "Diagnosed (rejected) cells, with what the refusal cost:", "",
                  "| objects | shape | verb | outcome | E-codes | wall_ms | cpu_ms | peak_kib |",
                  "| --- | --- | --- | --- | --- | --- | --- | --- |"]
        for e in summary["diagnosed"]:
            lines.append(f"| {e['objects']} | {e['shape']} | {e['verb']} | `{e['outcome']}` | "
                         f"{', '.join(e['codes']) or '-'} | {e['wall_ms']} | {e['cpu_ms']} | {e['peak_kib']} |")
    lines += ["", "### Method", "",
              "One compiler process per cell, reaped with `os.wait4`, so `cpu_ms` is ru_utime+ru_stime "
              "and `peak_kib` is ru_maxrss of that process only. Wall time is monotonic around the "
              "wrapper. A cell over the wall budget is killed as a process group and recorded as "
              "`timeout` - never averaged into a pass, never reported as a failure of the model. "
              "The median of `--repeats` repeats is reported per cell; the identity of the input is the "
              "sha256 of the generated source, recorded in `contour.json` row by row.", "",
              "Gates: G1 a dense rung above the recorded mask domain must be diagnosed (a silent accept "
              "means the place mask aliased object 0); G2 a non-zero exit without an E-coded diagnostic is "
              "not a measurement; G3 a panic, abort signal, or exit 101 fails closed because resource "
              "exhaustion must be a diagnosed error and not a proof; G4 zero objects or an unrecorded "
              "rusage means the probe is broken.", "", "```",
              "R2_SCALE_VERDICT " + json.dumps(dict(
                  dense_accepted=summary["dense_accepted"], dense_diagnosed=summary["dense_diagnosed"],
                  spread_accepted=summary["spread_accepted"], spread_diagnosed=summary["spread_diagnosed"],
                  mask_domain=summary["mask_domain"], flaky=len(summary["flaky"]),
                  gate_failures=len(failures)), sort_keys=True),
              "R2_SCALE_GROWTH_FIT " + json.dumps(summary["per_object"], sort_keys=True)]
    for f in failures:
        lines.append("R2_SCALE_GATE_FAIL " + f)
    lines.append("R2_SCALE_CONTOUR " + ("FAIL" if failures else "PASS"))
    lines.append("```")
    return "\n".join(lines) + "\n"


# ------------------------------------------------------------------ gate self-test
FAKE = """#!/bin/sh
# Fake compiler with a known behaviour; used only to prove the contour gates fire.
src=""
for a in "$@"; do case "$a" in *.gld) src="$a";; esac; done
objects=$(grep -c "black_box(" "$src" 2>/dev/null || echo 0)
{BEHAVIOUR}
"""

MODELS = {
    # diagnoses above the mask domain: exactly what R2 requires of the real compiler
    "good": """if [ "$objects" -gt 128 ]; then
  echo "error[E0901]: byte initialization in ladder: memory-place budget exceeded" >&2
  exit 1
fi
exit 0""",
    # silently accepts an oversize place mask: the failure G1 exists to catch
    "silent": "exit 0",
    # aborts instead of diagnosing resource exhaustion: the failure G3 exists to catch
    "panic": """if [ "$objects" -gt 128 ]; then
  echo "thread 'main' panicked at src/sir_lifetime.rs:368: index out of bounds" >&2
  exit 101
fi
exit 0""",
    # fails without ever naming a diagnostic: the failure G2 exists to catch
    "mystery": """if [ "$objects" -gt 128 ]; then exit 1; fi
exit 0""",
    # exceeds the wall budget: recorded as timeout, never averaged into a pass
    "slow": """if [ "$objects" -gt 128 ]; then sleep 30; fi
exit 0""",
}

# Which gate families each fake behaviour must trigger, and only those. Counts are not pinned:
# a violating rung produces one finding per repeat, which is the point of repeating cells.
EXPECT = {"good": set(), "silent": {"G1 silent wrap"}, "panic": {"G3 undiagnosed exhaustion"},
          "mystery": {"G2 unexplained failure"}, "slow": set()}


def selftest() -> int:
    """Exercise the contour gates against fake compilers with known behaviour.

    A measurement harness whose failure detection has never been exercised is not a gate:
    this proves G1 (silent wrap), G2 (unexplained failure) and G3 (undiagnosed exhaustion)
    fire, and that a compliant compiler produces no findings at all.
    """
    domains = json.loads(INVENTORY.read_text())["mask_domains"] if INVENTORY.exists() else [128]
    domain = max(domains) if domains else 128
    with tempfile.TemporaryDirectory(prefix="golda-r2-selftest-") as d:
        tmp = Path(d)
        bad = 0
        for name, body in MODELS.items():
            exe = tmp / f"golda-{name}"
            exe.write_text(FAKE.replace("{BEHAVIOUR}", body))
            exe.chmod(0o755)
            budget = 3.0 if name == "slow" else 30.0
            table = []
            for rung in (127, domain + 72):
                source = gen.emit(rung, "dense")
                for repeat in range(2):
                    row = measure(exe, dict(rung=rung, shape="dense", verb="build", profile="release"),
                                  source, budget, dict(os.environ))
                    row["repeat"] = repeat
                    table.append(row)
            summary = summarize(table, domains)
            failures = gate(table, summary)
            kinds = {f.split(":")[0] for f in failures}
            want = EXPECT[name]
            ok = kinds == want
            print(f"R2_SCALE_SELFTEST model={name} rows={len(table)} "
                  f"outcomes={sorted({r['outcome'] for r in table})} "
                  f"gates={','.join(sorted(kinds)) or '-'} expected={','.join(sorted(want)) or '-'} "
                  + ("OK" if ok else "MISMATCH"), flush=True)
            if failures:
                print("  sample: " + failures[0][:180])
            bad += 0 if ok else 1
        print(f"R2_SCALE_SELFTEST mismatches={bad}")
        return 1 if bad else 0


def main() -> int:
    if len(sys.argv) > 1 and sys.argv[1] == "--child":
        return child_main(sys.argv[2:])
    if len(sys.argv) > 1 and sys.argv[1] == "--selftest":
        return selftest()

    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--output", default="tmp_bench/r2")
    ap.add_argument("--cargo", default=os.environ.get("CARGO", "cargo"))
    ap.add_argument("--rungs", default="127,1000,16000,64000")
    ap.add_argument("--sub-rungs", default="8,16,24,32,40,48,56,64,72,88,100,112,127",
                    help="dense control rungs below the recorded wall; without them the accepted-region "
                         "slope cannot be measured, because every ladder rung above the wall is rejected")
    ap.add_argument("--shapes", default="dense,spread,tree")
    ap.add_argument("--verbs", default="build,check")
    ap.add_argument("--profiles", default="release")
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--budget", type=float, default=240.0, help="wall seconds per cell before kill")
    ap.add_argument("--annotate", action="store_true", help="emit ::notice:: CI markup")
    ap.add_argument("--annotate-limit", type=int, default=8,
                    help="max ::notice:: groups (GitHub records at most 10 annotations per step)")
    ap.add_argument("--no-build", action="store_true", help="require prebuilt target/<profile>/golda")
    ap.add_argument("--target-dir", default=str(ROOT / "target"),
                    help="where <profile>/golda is looked up; overridable so a test can point the "
                         "contour at a stand-in compiler without touching the real target dir")
    ap.add_argument("--probes", type=int, default=14, help="bisection probes per verb/profile to locate the wall")
    ap.add_argument("--bisect-hi", type=int, default=4096, help="upper bound of the wall search (objects)")
    ap.add_argument("--tree-wall", action="store_true",
                    help="also bisect the tree shape's function-axis wall (E0905), bracket probed")
    ap.add_argument("--tree-wall-lo", type=int, default=8001,
                    help="accepted bracket end, tree functions incl. main (16000 objects)")
    ap.add_argument("--tree-wall-hi", type=int, default=32001,
                    help="refused bracket end, tree functions incl. main (64000 objects)")
    ap.add_argument("--owner-fact", action="store_true",
                    help="also bisect owner round-trips to the E0901 owner-fact budget per tier/form")
    ap.add_argument("--owner-fact-tiers", default="0,1,2,3",
                    help="golda -O tiers for the owner-fact bisection (comma separated)")
    ap.add_argument("--owner-fact-forms", default="one,two",
                    help="owner_trip forms to bisect (comma separated)")
    ap.add_argument("--owner-fact-hi", type=int, default=200,
                    help="refused bracket end, round-trips in main (probed, not assumed)")
    ap.add_argument("--owner-a3", action="store_true",
                    help="also bisect the A3-shaped form (two owners rebound through one helper in one main)")
    ap.add_argument("--no-bisect", action="store_true", help="skip the wall bisection")
    ap.add_argument("--head", default=os.environ.get("GIT_HEAD", ""))
    ap.add_argument("--branch-head", default=os.environ.get("GIT_BRANCH_HEAD", ""),
                    help="the branch commit under test; on pull_request runs the checkout is the "
                         "synthetic merge ref, so both are recorded rather than conflated")
    args = ap.parse_args()

    out = Path(args.output).resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env.setdefault("RUSTFLAGS", "-C linker=cc -C linker-features=-lld")
    env.setdefault("RUST_MIN_STACK", "16777216")

    rungs = [int(x) for x in args.rungs.split(",") if x.strip()]
    sub_rungs = [int(x) for x in args.sub_rungs.split(",") if x.strip()]
    shapes = args.shapes.split(",")
    verbs = args.verbs.split(",")
    profiles = args.profiles.split(",")
    head = args.head or subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT,
                                       capture_output=True, text=True).stdout.strip()
    branch_head = args.branch_head or head

    ladder = json.loads(LADDER_LEDGER.read_text())["ladder"] if LADDER_LEDGER.exists() else []
    known = {(r["rung"], r["shape"]): r for r in ladder}
    inventory = json.loads(INVENTORY.read_text()) if INVENTORY.exists() else {"mask_domains": [],
                                                                             "fingerprint": "absent"}

    exes = {}
    for profile in profiles:
        exe = Path(args.target_dir) / profile / "golda"
        if not exe.exists():
            if args.no_build:
                print(f"MISSING_BINARY {exe}", file=sys.stderr)
                return 2
            print(f"building {profile} compiler ...", flush=True)
            flags = ["--release"] if profile == "release" else []
            if subprocess.run([args.cargo, "build", *flags, "--bin", "golda"], cwd=ROOT, env=env).returncode:
                return 1
        exes[profile] = exe

    table, started = [], time.monotonic_ns()
    plan = [dict(rung=r, shape=s, verb=v, profile=p) for r in rungs for s in shapes
            for v in verbs for p in profiles]
    plan += [dict(rung=r, shape="dense", verb=v, profile=p) for r in sub_rungs
             for v in verbs for p in profiles]
    for cell in plan:
        cell["rung"] = int(cell["rung"])
        source = gen.emit(cell["rung"], cell["shape"])
        pinned = known.get((cell["rung"], cell["shape"]))
        if pinned and pinned.get("objects") == cell["rung"] and pinned["sha256"] != digest(source):
            print(f"R2_SCALE_GATE_FAIL G4 generator drift: {cell} sha {digest(source)[:12]} != "
                  f"ledger {pinned['sha256'][:12]}", file=sys.stderr)
            return 1
        for repeat in range(max(1, args.repeats)):
            row = measure(exes[cell["profile"]], cell, source, args.budget, env)
            row["repeat"] = repeat
            table.append(row)
            print(f"R2_SCALE_CELL rung={row['rung']} shape={row['shape']} verb={row['verb']} "
                  f"profile={row['profile']} repeat={repeat} objects={row['objects']} rc={row['outcome']} "
                  f"codes={','.join(row['codes']) or '-'} wall_ms={row['wall_ms']} cpu_ms={row['cpu_ms']} "
                  f"peak_kib={row['peak_kib']} bytes={row['source_bytes']} sha={row['source_sha256'][:12]} "
                  f"msg=\"{row['message'][:90]}\"", flush=True)
            (out / "contour.json").write_text(json.dumps(dict(
                schema="golda.r2.scale-contour.v1", head=head, branch_head=branch_head,
            budget_seconds=args.budget,
                repeats=args.repeats, elapsed_s=round((time.monotonic_ns() - started) / 1e9, 1),
                inventory_fingerprint=inventory["fingerprint"],
                inventory_counts=inventory.get("counts"), rows=table), indent=2) + "\n")

    walls = []
    if not args.no_bisect:
        domain = max(inventory["mask_domains"]) if inventory["mask_domains"] else 128
        for verb in verbs:
            for profile in profiles:
                walls.append(locate(exes[profile], verb, profile, args.budget, env, domain,
                                    1, args.bisect_hi, args.probes, table))
    summary = summarize(table, inventory["mask_domains"])
    summary["walls"] = walls
    tree_walls = []
    if args.tree_wall:
        for verb in verbs:
            for profile in profiles:
                tree_walls.append(locate_tree(exes[profile], verb, profile, args.budget, env,
                                              args.tree_wall_lo, args.tree_wall_hi, args.probes, table))
    summary["tree_walls"] = tree_walls
    owner_walls = []
    if args.owner_fact:
        exe = exes[profiles[0]]
        for form in args.owner_fact_forms.split(","):
            form = form.strip()
            if not form:
                continue
            for tier in args.owner_fact_tiers.split(","):
                tier = tier.strip()
                if tier:
                    owner_walls.append(locate_owner_fact(exe, int(tier), form, args.owner_fact_hi,
                                                         args.probes, args.budget, env))
    if args.owner_a3:
        exe = exes[profiles[0]]
        for tier in args.owner_fact_tiers.split(","):
            tier = tier.strip()
            if tier:
                owner_walls.append(locate_owner_fact(exe, int(tier), "a3", args.owner_fact_hi,
                                                     args.probes, args.budget, env))
    summary["owner_fact_walls"] = owner_walls
    failures = gate(table, summary)
    receipt = dict(schema="golda.r2.scale-contour-summary.v1", head=head, branch_head=branch_head,
                   method=("one compiler process per cell; wall time monotonic; cpu and peak RSS from "
                           "os.wait4 rusage of that process; objects counted from black_box declarations "
                           "in the generated source (sha256 recorded per cell); median of repeats; a cell "
                           "over the wall budget is recorded as timeout and never averaged into a pass"),
                   budget_seconds=args.budget, repeats=args.repeats,
                   inventory_fingerprint=inventory["fingerprint"],
                   wrap_gate_totals=wrap.load().get("totals", {}), **summary)
    (out / "contour-summary.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print("R2_SCALE_VERDICT " + json.dumps(dict(
        dense_accepted=summary["dense_accepted"], dense_diagnosed=summary["dense_diagnosed"],
        spread_accepted=summary["spread_accepted"], spread_diagnosed=summary["spread_diagnosed"],
        mask_domain=summary["mask_domain"], flaky=len(summary["flaky"]),
        walls=[{k: w[k] for k in ("verb", "profile", "accepted_objects", "rejected_objects", "silent")}
                for w in summary.get("walls", [])],
        gate_failures=len(failures)), sort_keys=True))
    print("R2_SCALE_WALLS " + json.dumps(summary.get("walls", []), sort_keys=True))
    print("R2_TREE_WALLS " + json.dumps(summary.get("tree_walls", []), sort_keys=True))
    print("R2_OWNER_FACT_WALLS " + json.dumps(summary.get("owner_fact_walls", []), sort_keys=True))
    print("R2_SCALE_GROWTH_FIT " + json.dumps(summary["per_object"], sort_keys=True))
    print(f"R2_SCALE_RECEIPTS {out / 'contour.json'} rows={len(table)}")

    body = markdown(summary, table, head, args.budget, args.repeats, inventory, failures)
    if branch_head != head:
        body = body.replace(f"head `{head[:7]}`", f"head `{head[:7]}` (merge ref), branch head `{branch_head[:7]}`", 1)
    (out / "contour.md").write_text(body)
    if args.annotate:
        # The sandbox driving this slice has no toolchain and cannot read Actions logs or job
        # artifacts off the blob host, so the digits must be reachable through the checks API or
        # they cannot be published at all. GitHub records at most 10 annotations per step, so the
        # records are grouped into a few multi-line notices (newlines travel as %0A) instead of one
        # notice per row, and the grouping is by shape so a truncated read still shows complete
        # families rather than an arbitrary slice.
        ladder_rows = [e for e in summary["ladder"] if not e.get("probe")]
        shape_rank = {"dense": 0, "spread": 1, "tree": 2}
        ladder_rows.sort(key=lambda e: (shape_rank.get(e["shape"], 9),
                                        0 if e["rung"] in gen.LADDER else 1, e["verb"], e["rung"]))

        def cell(e):
            return (f"R2_SCALE_CELL rung={e['rung']} shape={e['shape']} verb={e['verb']} "
                    f"profile={e['profile']} objects={e['objects']} rc={e['outcome']} "
                    f"codes={','.join(e['codes']) or '-'} wall_ms={e['wall_ms']} "
                    f"cpu_ms={e['cpu_ms']} peak_kib={e['peak_kib']} bytes={e.get('source_bytes', 0)} "
                    f"said={(e['messages'][0] if e['messages'] else '-')[:120]}")

        groups = []
        groups.append(("R2_SCALE_SUMMARY", ["R2_SCALE_VERDICT " + json.dumps(dict(
            dense_accepted=summary["dense_accepted"], dense_diagnosed=summary["dense_diagnosed"],
            spread_accepted=[e["rung"] for e in ladder_rows if e["shape"] == "spread"
                             and e["outcome"] == "0" and e["verb"] == "build"],
            tree_accepted=[e["rung"] for e in ladder_rows if e["shape"] == "tree"
                           and e["outcome"] == "0" and e["verb"] == "build"],
            mask_domain=summary["mask_domain"], flaky=len(summary["flaky"]),
            gate_failures=len(failures)), sort_keys=True),
            "R2_SCALE_GROWTH_FIT " + json.dumps(summary["per_object"], sort_keys=True)]
            + [f"R2_SCALE_WALL verb={w['verb']} profile={w['profile']} accepted_objects={w['accepted_objects']} "
               f"refused_objects={w['rejected_objects']} probes={w['probes']} "
               f"silent_beyond_domain={w['silent']} said={w['last_message'][:120] or '-'}"
               for w in summary.get("walls", [])]))
        for shape in ("dense", "spread", "tree") + tuple(sorted({e["shape"] for e in ladder_rows} - {"dense", "spread", "tree"})):
            rows = [e for e in ladder_rows if e["shape"] == shape]
            if rows:
                groups.append((f"R2_SCALE_CELLS_{shape}", [cell(e) for e in rows]))
        if summary.get("tree_walls"):
            groups.append(("R2_SCALE_TREE_WALL", [
                f"R2_TREE_WALL verb={w['verb']} profile={w['profile']} "
                f"accepted_functions={w['accepted_functions']} refused_functions={w['refused_functions']} "
                f"accepted_objects={w['accepted_objects']} refused_objects={w['refused_objects']} "
                f"probes={w['probes']} bracketed={w['bracketed']} "
                f"codes={','.join(w.get('refusal_codes') or []) or '-'} "
                f"said={(w.get('refusal_message') or '-')[:120]}" for w in summary["tree_walls"]]))
        if summary.get("owner_fact_walls"):
            groups.append(("R2_SCALE_OWNER_FACT", [
                f"R2_OWNER_FACT form={w['form']} tier={w['tier']} accepted_trips={w['accepted_trips']} "
                f"refused_trips={w['refused_trips']} probes={w['probes']} bracketed={w['bracketed']} "
                f"codes={','.join(w.get('refusal_codes') or []) or '-'} "
                f"said={(w.get('refusal_message') or '-')[:120]}" for w in summary["owner_fact_walls"]]))
        # GitHub truncates an annotation message at ~4096 chars (measured on slice-2 run
        # 53287723986, where one uncapped ranges group was cut mid-line and the spread@32000 ranges
        # were lost). Range records are therefore chunked under a byte budget, and anything that
        # does not fit the per-step annotation limit is reported as omitted, never dropped silently.
        range_records = [
            f"R2_SCALE_REPEAT_RANGE rung={e['rung']} shape={e['shape']} verb={e['verb']} "
            f"profile={e['profile']} repeats={e['repeats']} outcome={e['outcome']} "
            f"wall_ms_median={e['wall_ms']} wall_ms_min={e['wall_ms_min']} wall_ms_max={e['wall_ms_max']} "
            f"peak_kib_median={e['peak_kib']} peak_kib_min={e['peak_kib_min']} "
            f"peak_kib_max={e['peak_kib_max']}"
            for e in ladder_rows if e.get("repeats", 1) >= 2]
        if range_records:
            chunks, cur, size = [], [], 0
            for rec in range_records:
                if size + len(rec) + 1 > 3200 and cur:
                    chunks.append(cur)
                    cur, size = [], 0
                cur.append(rec)
                size += len(rec) + 1
            if cur:
                chunks.append(cur)
            # Reserve one slot for the omission marker when the records cannot all fit, exactly
            # like the failures slot reserved above: before this, slots==0 left `sent` empty and
            # the marker had nowhere to be written, so the omission vanished silently - the exact
            # failure mode the marker exists to prevent. The reserved slot is spent on its own
            # group only when no chunk fit at all; with chunks sent, the marker rides the last one.
            avail = max(0, args.annotate_limit - len(groups) - (1 if failures else 0))
            total_records = sum(len(c) for c in chunks)
            fits_all = sum(len(c) for c in chunks[:avail]) >= total_records
            sent = chunks[:avail if fits_all else max(0, avail - 1)]
            omitted = total_records - sum(len(c) for c in sent)
            for i, chunk in enumerate(sent):
                title = "R2_SCALE_REPEAT_RANGES" if i == 0 else f"R2_SCALE_REPEAT_RANGES_{i + 1}"
                groups.append((title, chunk))
            if omitted:
                marker = f"R2_SCALE_RANGES_OMITTED lines={omitted} (annotation budget exhausted)"
                if sent:
                    groups[-1][1].append(marker)
                elif avail >= 1:
                    groups.append(("R2_SCALE_RANGES_OMITTED", [marker]))
                else:
                    # annotate_limit was already exhausted before the ranges: no group slot exists
                    # to spend, so the marker rides the SUMMARY group, which always emits first.
                    groups[0][1].append(marker)
        if failures:
            groups.append(("R2_SCALE_GATE_FAILURES", ["R2_SCALE_GATE_FAIL " + f for f in failures]))
        emitted = 0
        for title, records in groups:
            if emitted >= args.annotate_limit:
                print(f"::warning::R2 scale contour: annotation limit {args.annotate_limit} reached, "
                      f"{len(groups) - emitted} groups only in the job summary and artifact")
                break
            body = ("\n" + "\n".join(records)).replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
            print(f"::notice::{title}{body}")
            emitted += 1

    for f in failures:
        print("R2_SCALE_GATE_FAIL " + f, file=sys.stderr)
    (out / "contour-verdict.txt").write_text("\n".join("R2_SCALE_GATE_FAIL " + f for f in failures) + "\n")
    print("R2_SCALE_CONTOUR " + ("FAIL" if failures else "PASS"))
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
