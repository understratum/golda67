#!/usr/bin/env python3
"""Agent 7 (self-host track) R1 Windows<->Linux parity comparator and native gate.

Retire Python/Cargo into Golda at R10/R11; no production dependency.

One file, four subcommands:

  native-gate   Windows x86-64 only. Run the R1 parity corpus (compiled for both
                x86-64 targets by tests/support/windows_parity.rs) so every case
                is *executed as a PE image on the real host*, then require a
                complete, green summary. Off Windows this exits 2 with
                NATIVE_WINDOWS_REQUIRED: cross-compiled PE bytes are never
                accepted as native evidence.
  process-gate  Windows x86-64 only. Same fail-closed contract for
                tests/windows_process_tests.rs, which previously ran as a bare
                `cargo test` step with no validation of the manifest, the
                executed image set or the marker count.
  baseline      Copy the locally produced observation file for the current host
                into selfhost/tests/windows/observations-<host>.json so the
                Linux half of the comparison is a committed, reviewable artifact.
  verify-baseline
                Same-host stability check of freshly produced observations
                against the committed baseline, ignoring the keys the model
                declares ABI-conditional. Not a parity claim.
  compare       Apply selfhost/tools/r1_compare_parity_model.json to both halves
                and emit parity-table.md (the PR body table) plus
                parity-compare.json. Unknown is never success: a case present on
                one host only, a key that is emitted by one host and unmodeled,
                a nonzero invariant mask, or a check.* row that is not 1 fails.

`compare --allow-pending-windows` prints the Linux half with every Windows cell
marked PENDING and exits 0 while loudly printing WINDOWS_EVIDENCE_PENDING; it
exists so a PR body can be drafted, and it never reports parity.
"""
import argparse
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
MODEL = ROOT / "selfhost/tools/r1_compare_parity_model.json"
EVIDENCE = ROOT / "tmp_bench/windows_parity"
COMMITTED = ROOT / "selfhost/tests/windows"
SCHEMA = "golda.r1.parity.observations.v1"
NATIVE_TEST = "r1_parity_windows_linux_corpus"
PROCESS_TEST = "native_windows_executes_process_images_and_compares_exit_codes"
PROCESS_MANIFEST = EVIDENCE.parent / "windows_process/images/manifest.json"
IMAGE_COUNT = 160
PARITY_CASES = 39

TRACKED = [
    "selfhost/tests/windows/parity_record.gld",
    "tests/support/windows_parity.rs",
    "tests/windows_process_tests.rs",
    "runtime/host/try_owned_buffer.gld",
    "selfhost/tools/r1_compare_windows_linux.py",
    "selfhost/tools/r1_compare_parity_model.json",
    "Cargo.toml",
    "Cargo.lock",
]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def _digest_or_missing(path):
    """Evidence collection must never be the reason a gate cannot explain itself."""
    try:
        return digest(path)
    except OSError as error:
        print(f"::warning::R1_PARITY_EVIDENCE {Path(path).name}: {error}")
        return f"missing:{error.errno}"


def error_annotation(code, stdout, stderr):
    tail = "\n".join((stdout + "\n" + stderr).strip().splitlines()[-40:])
    return f"::error::R1 Windows parity gate failed (exit {code}):\n{tail}\n"


def windows_host_required():
    return sys.platform == "win32" and platform.machine().lower() in ("amd64", "x86_64")


def run(argv, timeout=2400):
    process = subprocess.run(argv, capture_output=True, text=True, errors="replace", timeout=timeout)
    print(process.stdout, end="")
    print(process.stderr, end="", file=sys.stderr)
    return process


def source_hashes():
    return {p: digest(ROOT / p) for p in TRACKED if (ROOT / p).exists()}


# ---------------------------------------------------------------------------
# observation loading
# ---------------------------------------------------------------------------
def load_observations(path):
    """Return {(case, tier): {key: [values]}} plus per-case exit codes."""
    doc = json.loads(Path(path).read_text())
    if doc.get("schema") != SCHEMA:
        raise SystemExit(f"PARITY_SCHEMA: {path} is not {SCHEMA}")
    table, exits, errors, disks = {}, {}, {}, {}
    for record in doc.get("records", []):
        key = (record["id"], int(record["tier"]))
        pairs = {}
        text = bytes.fromhex(record.get("stdout", "")).decode("utf-8", "replace")
        for chunk in text.split(";"):
            if not chunk or "=" not in chunk:
                continue
            name, _, value = chunk.partition("=")
            pairs.setdefault(name, []).append(value)
        table[key] = pairs
        disks[key] = sorted(bytes.fromhex(name).decode("utf-8", "replace")
                            for name, _size in record.get("disk", []))
        exits[record["id"]] = int(record["exit"])
        if record.get("error"):
            errors[record["id"]] = record["error"]
    return table, exits, errors, disks, doc.get("host", "unknown")


def signum(value):
    try:
        number = int(value)
    except ValueError:
        return "?"
    return 0 if number == 0 else (1 if number > 0 else -1)


def matches(patterns, key):
    return any(fnmatch.fnmatch(key, pattern) for pattern in patterns)


def rule_for(model_case, key):
    conditional = matches(model_case.get("conditional_checks", []), key)
    alternative = any(matches(group, key) for group in model_case.get("alternatives", []))
    if key.startswith("check."):
        return ("conditional-pass" if conditional or alternative else "must-pass"), (group_of(model_case, key) if alternative else None)
    for key_list, rule in (("free", "free"), ("one_sided", "one_sided"), ("polarity", "polarity")):
        for pattern in model_case.get(key_list, []):
            if fnmatch.fnmatch(key, pattern):
                return rule, pattern
    for pattern, allowed in model_case.get("host_values", {}).items():
        if fnmatch.fnmatch(key, pattern):
            return "host_values", allowed
    return "equal", None


def group_of(model_case, key):
    for group in model_case.get("alternatives", []):
        if fnmatch.fnmatch(key, group[0]) or key in group:
            return group
    return []


def compare(model, linux, windows, linux_exits, windows_exits, linux_errors, windows_errors,
            linux_disks, windows_disks):
    violations, rows, defect_rows, silent, notes = [], [], set(), set(), []
    cases = sorted({case for case, _ in linux} | {case for case, _ in windows})
    defects = model.get("expected_defects", {})
    for case in cases:
        spec = model["cases"].get(case)
        if spec is None:
            violations.append(f"{case}: case is not in the parity model (fail closed)")
            continue
        defect = defects.get(case)
        defect_keys = set(defect.get("keys", [])) if isinstance(defect, dict) else set()
        for tier in (0, 2):
            left, right = linux.get((case, tier)), windows.get((case, tier))
            if left is None or right is None:
                side = "linux" if left is None else "windows"
                violations.append(f"{case} O{tier}: no observation record on {side}")
                continue
            keys = sorted(set(left) | set(right))
            for key in keys:
                rule, allowed = rule_for(spec, key)
                lvals, rvals = left.get(key), right.get(key)
                if rule == "conditional-pass":
                    for side, vals in (("linux", lvals), ("windows", rvals)):
                        if vals is not None and any(v != "1" for v in vals):
                            violations.append(f"{case} O{tier}: {key}={','.join(vals)} on {side} (invariant broken)")
                    continue
                if rule == "must-pass":
                    for side, vals in (("linux", lvals), ("windows", rvals)):
                        if vals is None:
                            if defect and side == "windows":
                                continue
                            violations.append(f"{case} O{tier}: {key} never emitted on {side}")
                        elif any(v != "1" for v in vals):
                            if defect and side == "windows":
                                defect_rows.add(f"{case}/{key}")
                                continue
                            violations.append(f"{case} O{tier}: {key}={','.join(vals)} on {side} (invariant broken)")
                    continue
                if rule == "one_sided":
                    if lvals is not None and rvals is not None and lvals != rvals:
                        violations.append(f"{case} O{tier}: {key} emitted by both hosts with different values")
                elif rule == "free":
                    if lvals is None and rvals is None:
                        violations.append(f"{case} O{tier}: {key} emitted by neither host")
                elif lvals is None or rvals is None:
                    missing = "linux" if lvals is None else "windows"
                    present = "windows" if lvals is None else "linux"
                    if defect and missing == "windows" and not right:
                        # A registered defect that killed the image also destroyed its
                        # buffered stdout: one known-defect row per tier, not a violation
                        # per key. Unregistered cases still fail closed above.
                        defect_rows.add(f"{case}/O{tier}:crashed-before-flush")
                        silent.add((case, tier))
                        continue
                    violations.append(f"{case} O{tier}: {key} emitted only by {present} under rule {rule}")
                elif rule == "equal" and lvals != rvals:
                    if defect and key in defect_keys:
                        defect_rows.add(f"{case}/{key}")
                        continue
                    violations.append(f"{case} O{tier}: {key} {lvals} != {rvals}")
                elif rule == "polarity" and {signum(v) for v in lvals} != {signum(v) for v in rvals}:
                    if defect and key in defect_keys:
                        defect_rows.add(f"{case}/{key}")
                        continue
                    violations.append(f"{case} O{tier}: {key} sign differs {lvals} vs {rvals}")
                elif rule == "host_values":
                    for side, vals in (("linux", lvals), ("windows", rvals)):
                        allowed_side = [str(v) for v in allowed[side]]
                        if any(v not in allowed_side for v in vals):
                            violations.append(f"{case} O{tier}: {key}={','.join(vals)} outside documented {side} set {allowed_side}")
            for group in spec.get("alternatives", []):
                covered = any(k in left or k in right for k in group)
                if not covered:
                    violations.append(f"{case} O{tier}: none of the alternative invariants {group} was evaluated")
            if spec.get("disk_names") != "free" and left and right and not defect:
                ldisk, rdisk = linux_disks.get((case, tier), []), windows_disks.get((case, tier), [])
                if ldisk != rdisk:
                    violations.append(f"{case} O{tier}: working directory contents differ {ldisk} vs {rdisk}")
            for side, exits, errs in (("linux", linux_exits, linux_errors), ("windows", windows_exits, windows_errors)):
                if case not in errs:
                    continue
                if side == "windows" and defect:
                    # The gate already accounts for a registered defect mask; the
                    # comparator must not double-report it as an unexplained error.
                    defect_rows.add(f"{case}/record-error")
                    continue
                violations.append(f"{case}: {side} record error: {errs[case]}")
            rows.append(dict(case=case, zone=spec["zone"], tier=tier, keys=len(keys)))
    for case, tier in sorted(silent):
        notes.append(
            f"{case} O{tier}: windows produced no emitted values - the native image died before the "
            "stdout buffer was flushed (registered defect; the crash itself is the evidence)")
    stale = [case for case in defects if case not in cases]
    for case in stale:
        violations.append(f"{case}: registered as an expected defect but never executed")
    if not defect_rows and defects and not stale:
        for case in defects:
            if windows_exits.get(case, 0) == 0:
                violations.append(
                    f"{case}: registered defect no longer reproduces on Windows - remove it from the model")
    unrun = [case for case in model["cases"] if case not in cases]
    for case in unrun:
        violations.append(f"{case}: listed in the parity model but never executed")
    for note in notes:
        print("::notice::R1_PARITY_CRASH_ECLIPSE " + note[:460])
    return violations, rows + [dict(kind="known-defect", keys=sorted(defect_rows))]


def table_markdown(model, linux, windows, linux_exits, windows_exits, linux_host, windows_host, pending_windows):
    """Three tables: per-case coverage, the relaxed-key ledger, the status codes."""
    cases = sorted({key[0] for key in linux} | {key[0] for key in windows})
    win_cell = "PENDING" if pending_windows else None
    zone_of = lambda case: model["cases"].get(case, {}).get("zone", "unmodeled")
    header = ("| zone | case | emitted keys | invariants | data equal | data relaxed | child exit mask |\n"
              "| --- | --- | --- | --- | --- | --- | --- |")
    rows_a, rows_b = [header], []
    for case in cases:
        spec = model["cases"].get(case, {})
        left, right = linux.get((case, 0), {}), ({} if pending_windows else windows.get((case, 0), {}))
        keys = sorted(set(left) | set(right))
        strict, relaxed, invariants = [], [], 0
        for key in keys:
            rule, allowed = rule_for(spec, key)
            if key.startswith("check."):
                invariants += 1
            elif rule == "equal":
                strict.append(key)
            else:
                relaxed.append((key, rule, allowed))
        exit_cell = f"linux {linux_exits.get(case, '?')}" + (
            f" / {win_cell}" if pending_windows else f" / windows {windows_exits.get(case, '?')}")
        rows_a.append(
            f"| {zone_of(case)} | `{case}` | {len(keys)} | {invariants} | {len(strict)} | {len(relaxed)} | {exit_cell} |"
        )
        for key, rule, allowed in relaxed:
            if key.startswith("check."):
                continue
            lvals, rvals = left.get(key), right.get(key)
            detail = "documented set " + str(allowed) if rule == "host_values" else rule
            reason = "; ".join(spec.get("reason", []))
            rows_b.append(
                f"| {zone_of(case)} | `{case}` | `{key}` | "
                f"`{','.join(lvals) if lvals else 'not emitted'}` | "
                + (("PENDING" if win_cell == "PENDING" else f"`{','.join(rvals) if rvals else 'not emitted'}`"))
                + f" | {detail} | {reason} |"
            )
    table_a = "\n".join(rows_a)
    table_b = ("| zone | case | key | Linux value | Windows value | rule | documented reason |\n"
               "| --- | --- | --- | --- | --- | --- | --- |\n" + "\n".join(rows_b[1:]) + "\n")
    table_c = ("| boundary | primitive | Linux | Windows | relation |\n"
               "| --- | --- | --- | --- | --- |\n")
    for entry in model.get("status_codes", []):
        windows_cell = entry["windows"] if not pending_windows else entry["windows"] + " (pending native)"
        table_c += (f"| {entry['boundary']} | `{entry['primitive']}` | {entry['linux']} | "
                    f"{windows_cell} | {entry['relation']} |\n")
    notes = "\n".join(f"- **{name}**: {text}" for name, text in model.get("reasons", {}).items())
    return (
        f"## A. corpus coverage ({linux_host} executed; windows {'pending native evidence' if pending_windows else windows_host + ' executed'})\n\n"
        + table_a + "\n\n"
        "## B. keys that are deliberately not equal across hosts\n\n" + table_b + "\n\n"
        "## C. primitives and normalized status codes\n\n" + table_c + "\n\n"
        "## D. documented divergence reasons\n\n" + notes + "\n"
    )


def cmd_compare(args):
    model = json.loads(MODEL.read_text())
    linux_path = Path(args.linux) if args.linux else COMMITTED / "observations-linux.json"
    if not linux_path.exists():
        print(f"PARITY_BASELINE_MISSING: {linux_path}", file=sys.stderr)
        return 2
    linux, linux_exits, linux_errors, linux_disks, linux_host = load_observations(linux_path)
    windows_path = Path(args.windows) if args.windows else EVIDENCE / "windows-all.json"
    pending = not windows_path.exists()
    if pending and not args.allow_pending_windows:
        print(f"PARITY_WINDOWS_MISSING: {windows_path} (native Windows evidence required)", file=sys.stderr)
        return 2
    if pending:
        windows, windows_exits, windows_errors, windows_disks, windows_host = {}, {}, {}, {}, "pending"
        violations = []
    else:
        windows, windows_exits, windows_errors, windows_disks, windows_host = load_observations(windows_path)
        violations, _ = compare(model, linux, windows, linux_exits, windows_exits, linux_errors,
                                windows_errors, linux_disks, windows_disks)
    out = Path(args.out) if args.out else EVIDENCE
    out.mkdir(parents=True, exist_ok=True)
    markdown = table_markdown(model, linux, windows, linux_exits, windows_exits, linux_host, windows_host, pending)
    (out / "parity-table.md").write_text(markdown)
    summary = dict(
        schema="golda.r1.parity.compare.v1",
        model=MODEL.relative_to(ROOT).as_posix(),
        linux=dict(host=linux_host, cases=len({k[0] for k in linux}), records=len(linux)),
        windows=dict(host=windows_host, cases=len({k[0] for k in windows}), records=len(windows),
                     status="PENDING" if pending else "executed"),
        violations=violations,
        passed=not violations and not pending,
    )
    (out / "parity-compare.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"R1_PARITY_TABLE {out / 'parity-table.md'}")
    if pending:
        print("WINDOWS_EVIDENCE_PENDING: only the Linux half of the parity table is measured")
        return 0
    if violations:
        for line in violations[:60]:
            print("VIOLATION " + line, file=sys.stderr)
        print(f"R1_PARITY_COMPARE FAIL ({len(violations)} violations)", file=sys.stderr)
        if os.environ.get("GITHUB_ACTIONS") == "true":
            print("::error::R1 Linux<->Windows parity violations: " + str(len(violations)))
            # Job logs are not readable from a review sandbox, so each violation
            # has to arrive as an annotation of its own.
            for line in violations[:24]:
                print("::error::R1_PARITY_VIOLATION " + line[:460])
        return 1
    print(f"R1_PARITY_COMPARE PASS cases={len({k[0] for k in linux})} records={len(linux)}")
    return 0


def cmd_baseline(args):
    host = "windows" if sys.platform == "win32" else "linux"
    source = EVIDENCE / f"{host}-{args.zone}.json"
    if not source.exists():
        print(f"PARITY_EVIDENCE_MISSING: {source} (run `cargo test --test windows_process_tests {NATIVE_TEST}` first)", file=sys.stderr)
        return 2
    target = COMMITTED / f"observations-{host}.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(source.read_bytes())
    print(f"R1_PARITY_BASELINE {target.relative_to(ROOT).as_posix()} sha256={digest(target)}")
    return 0


def cmd_verify_baseline(args):
    """Same-host stability check: fresh observations must reproduce the committed
    baseline for every key the model treats as behaviour (equal / must-pass).
    ABI-conditional keys (extent, raw, fd numbers, listing digests) are excluded
    on purpose, so this never masquerades as cross-host parity."""
    model = json.loads(MODEL.read_text())
    fresh_path = Path(args.fresh)
    committed = Path(args.baseline) if args.baseline else COMMITTED / "observations-linux.json"
    if not committed.is_absolute():
        committed = ROOT / committed
    if not fresh_path.exists() or not committed.exists():
        print(f"PARITY_VERIFY_MISSING: fresh={fresh_path.exists()} baseline={committed.exists()}", file=sys.stderr)
        return 2
    fresh, fresh_exits, fresh_errors, _, fresh_host = load_observations(fresh_path)
    base, base_exits, base_errors, _, base_host = load_observations(committed)
    if fresh_host != base_host:
        print(f"PARITY_VERIFY_HOST: {fresh_host} vs {base_host}", file=sys.stderr)
        return 2
    violations = []
    for key in sorted(set(fresh) | set(base)):
        case = key[0]
        spec = model["cases"].get(case, {})
        left, right = fresh.get(key), base.get(key)
        if left is None or right is None:
            violations.append(f"{case} O{key[1]}: record present on one side only")
            continue
        for name in sorted(set(left) | set(right)):
            rule, _ = rule_for(spec, name)
            if rule in ("free", "one_sided", "host_values", "polarity", "conditional-pass"):
                continue
            if left.get(name) != right.get(name):
                violations.append(f"{case} O{key[1]}: {name} {left.get(name)} != {right.get(name)}")
    for label, errors in (("fresh", fresh_errors), ("baseline", base_errors)):
        for case, detail in errors.items():
            if detail:
                violations.append(f"{case}: {label} record error: {detail}")
    out = Path(args.out) if args.out else EVIDENCE
    out.mkdir(parents=True, exist_ok=True)
    (out / "parity-baseline-verify.json").write_text(json.dumps(dict(
        schema="golda.r1.parity.verify.v1", host=fresh_host,
        cases=len({k[0] for k in fresh}), records=len(fresh),
        baseline=str(committed.relative_to(ROOT)).replace("\\", "/"),
        violations=violations, passed=not violations), indent=2) + "\n")
    if violations:
        for line in violations[:40]:
            print("DRIFT " + line, file=sys.stderr)
        print(f"R1_PARITY_BASELINE_DRIFT ({len(violations)})", file=sys.stderr)
        if os.environ.get("GITHUB_ACTIONS") == "true":
            print("::error::R1 parity observations drifted from the committed baseline")
        return 1
    print(f"R1_PARITY_BASELINE_STABLE host={fresh_host} cases={len({k[0] for k in fresh})} records={len(fresh)}")
    return 0


def cmd_linux_gate(args):
    """Validate the Linux half of the parity corpus, fail closed on the mask.

    The corpus program returns its invariant mask as the process exit status and
    the Unix ABI truncates that status to 8 bits, so a probe numbered >= 8 used to
    fail without leaving any trace in the evidence: the committed baseline at
    5b06314 contains exactly that shape (check.cleanup-dir=0 reported with
    exit 0). Since the corpus now emits mask.total on stdout, this leg can demand
    the truth: mask reported for every record, and zero for every record, because
    the Linux half carries no registered defects - expected_defects is a native
    Windows registry and borrowing it here would hide Linux regressions.

    The step also mirrors the image fingerprints into annotations. Actions
    artifacts and job logs are not reachable from a review sandbox (the blob host
    returns EOF), so the annotations are the only channel by which a reviewer -
    or this agent without a local toolchain - can reproduce the evidence file
    byte for byte after a corpus change.
    """
    os.chdir(ROOT)
    path = EVIDENCE / "linux-all.json"
    doc = json.loads(path.read_text()) if path.exists() else {}
    records = doc.get("records", [])
    per = {}
    for record in records:
        text = bytes.fromhex(record.get("stdout", "")).decode("utf-8", "replace")
        found = re.search(r"mask\.total=(-?\d+);", text)
        per[(record["id"], int(record["tier"]))] = dict(
            image=record.get("image", ""),
            exit=int(record.get("exit", -1)),
            error=record.get("error", ""),
            mask=int(found.group(1)) if found else None,
            stderr=bool(record.get("stderr")),
            stdout=text,
        )
    present = bool(per)
    checks = dict(
        evidence_present=path.exists(),
        manifest_schema=doc.get("schema") == SCHEMA,
        host_linux=doc.get("host") == "linux",
        zone_all=doc.get("zone_filter") == "all",
        record_count=len(records) == PARITY_CASES * 2,
        mask_reported=present and all(row["mask"] is not None for row in per.values()),
        mask_zero=present and all(row["mask"] == 0 for row in per.values()),
        exit_zero=present and all(row["exit"] == 0 for row in per.values()),
        no_record_error=present and all(not row["error"] for row in per.values()),
        no_child_stderr=present and all(not row["stderr"] for row in per.values()),
    )
    rc_file = EVIDENCE / "cargo.rc"
    if rc_file.exists():
        checks["cargo_test_ok"] = rc_file.read_text().strip() == "0"
    print("R1 LINUX CHECKS", json.dumps(checks))
    for name, value in checks.items():
        if not value and os.environ.get("GITHUB_ACTIONS") == "true":
            print(f"::error::R1_LINUX_CHECK {name} is false")
    # A missing mask is one check failure, not one per record: only genuinely
    # broken records get their own annotation, so the log stays readable.
    failing = [(key, row) for key, row in sorted(per.items())
               if (row["mask"] not in (0, None)) or row["exit"] != 0 or row["error"] or row["stderr"]]
    print("::notice::R1_LINUX_MASKS " + json.dumps(
        {f"{case}/O{tier}": row["mask"] for (case, tier), row in sorted(per.items())}, separators=(",", ":")))
    for (case, tier), row in failing[:24]:
        print(f"::error::R1_LINUX_CASE {case} O{tier} mask={row['mask']} exit={row['exit']} "
              f"error={row['error'][:80]}")
        for line in row["stdout"].split(";")[:3]:
            if line:
                print(f"::notice::R1_LINUX_DETAIL {case} O{tier} | {line[:120]}")
    fingerprint_rows = [f"{case}/O{tier}={row['image']}" for (case, tier), row in sorted(per.items())]
    for start in range(0, len(fingerprint_rows), 20):
        print("::notice::R1_LINUX_EVIDENCE " + ",".join(fingerprint_rows[start:start + 20]))
    receipt = dict(
        schema="golda.r1.parity.linux-gate.v1",
        host="linux",
        platform=platform.platform(),
        checks=checks,
        records=[dict(case=case, tier=tier, **{key: value for key, value in row.items() if key != "stdout"})
                 for (case, tier), row in sorted(per.items())],
        passed=all(checks.values()),
    )
    out = EVIDENCE / "linux-gate.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print("R1 LINUX GATE", "PASS" if receipt["passed"] else "FAIL",
          f"records={len(per)} failing={len(failing)}")
    if not receipt["passed"] and os.environ.get("GITHUB_ACTIONS") == "true":
        print(f"::error::R1 Linux gate failed: {json.dumps({k: v for k, v in checks.items() if not v})}")
    return 0 if receipt["passed"] else 1


def cmd_native_gate(args):
    if not windows_host_required():
        print("NATIVE_WINDOWS_REQUIRED: the R1 parity corpus gate needs an actual Windows x86-64 host", file=sys.stderr)
        return 2
    os.chdir(ROOT)
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    before = source_hashes()
    process = run(["cargo", "test", "--test", "windows_process_tests", NATIVE_TEST, "--", "--exact", "--nocapture"])
    summary = re.search(
        r"R1_PARITY_SUMMARY host=(\w+) zone=(\w+) total=(\d+) passed=(\d+) failed=(\d+)", process.stdout)
    passes = re.findall(r"^R1_PARITY_PASS (\S+) zone=(\S+)$", process.stdout, re.M)
    fails = re.findall(r"^R1_PARITY_FAIL (\S+) (.*)$", process.stdout, re.M)
    model = json.loads(MODEL.read_text())
    defects = model.get("expected_defects", {})
    observed = {}
    for name, detail in fails:
        mask = re.search(r"mask=(-?\d+)", detail)
        observed[name] = int(mask.group(1)) if mask else -1
    # Emitted probe values of the failing cases. Actions artifacts are not always
    # downloadable from a review sandbox, so the annotations carry diagnostics.
    details: dict[str, list[str]] = {}
    for name, line in re.findall(r"^R1_PARITY_DETAIL (\S+) \| (.*)$", process.stdout, re.M):
        details.setdefault(name, []).append(line)
    checks = dict(
        exit_zero=process.returncode == 0 if not defects else True,
        defect_set_exact=set(observed) == set(defects),
        no_new_failures=set(observed) <= set(defects),
        no_defect_regressed=not (set(defects) - set(observed)),
        harness_reported=bool(summary),
        host_windows=bool(summary) and summary.group(1) == "windows",
        zone_all=bool(summary) and summary.group(2) == "all",
        expected_case_count=bool(summary) and int(summary.group(3)) == PARITY_CASES,
        # Every case must be accounted for: passed + failed == corpus size, and
        # the failed set must be exactly the registered native defects.
        all_accounted=bool(summary) and int(summary.group(4)) + int(summary.group(5)) == PARITY_CASES,
        passed_count=bool(summary) and int(summary.group(4)) == PARITY_CASES - len(defects),
        summary_matches_lines=bool(summary) and int(summary.group(4)) == len(passes)
        and int(summary.group(5)) == len(fails),
        markers=len(passes) + len(fails) == PARITY_CASES,
        no_failures=not (set(dict(passes)) & observed.keys()),
        test_result_ok=("test result: ok. 1 passed; 0 failed; 0 ignored" in process.stdout)
        or (bool(defects) and "test result: FAILED. 0 passed; 1 failed" in process.stdout),
        evidence_exists=(EVIDENCE / "windows-all.json").exists(),
        stable_sources=before == source_hashes(),
    )
    receipt = dict(
        schema="golda.r1.parity.native.v1",
        native_windows=True,
        scope=(f"{PARITY_CASES} cross-host Golda cases from tests/support/windows_parity.rs, each compiled "
               "for linux-x86_64 and windows-x86-64 and executed as a PE image on this host; invariants are "
               "checked inside the child (exit mask) and emitted as key=value rows. Not full Windows driver "
               "parity, and not a substitute for the shim suites."),
        platform=platform.platform(), machine=platform.machine(),
        argv=["cargo", "test", "--test", "windows_process_tests", NATIVE_TEST, "--", "--exact", "--nocapture"],
        rustc=subprocess.run(["rustc", "-Vv"], capture_output=True, text=True, check=True).stdout,
        checks=checks, source_hashes=before,
        cases=[dict(id=name, zone=zone) for name, zone in passes],
        failures=[dict(id=name, detail=detail.strip(), mask=observed.get(name)) for name, detail in fails],
        known_defects={
            name: dict(mask=observed.get(name), owner=spec.get("owner"), finding=spec.get("finding"),
                       handoff=spec.get("handoff", ""))
            for name, spec in defects.items()
        },
        evidence_sha256={},
        passed=all(checks.values()),
    )
    for name in ("windows-all.json", "native.json"):
        path = EVIDENCE / name
        if path.exists():
            receipt["evidence_sha256"][name] = _digest_or_missing(path)
    (EVIDENCE / "native.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print("R1 PARITY NATIVE", "PASS" if receipt["passed"] else "FAIL", json.dumps(checks))
    # A green gate must still state what it tolerated: the registry is a claim about
    # runtime behaviour, so the measured mask per registered defect is reported whether
    # or not the leg passed. Without this, a passing run leaves no evidence that the
    # defects reproduced rather than silently disappeared.
    print("::notice::R1_PARITY_DEFECT_MASKS " + json.dumps(
        {name: observed.get(name) for name in sorted(defects)}, separators=(",", ":")))
    # Full measured mask table, printed whether or not the leg passed. A defect entry
    # is dropped from the registry when its fix lands, so the registry no longer names
    # the case that was just repaired; without this line a green run would carry no
    # positive native measurement of that case. Every executed case appears: 0 means
    # the invariant mask of the image measured on THIS host.
    all_masks = {name: 0 for name, _zone in passes}
    all_masks.update(observed)
    print("::notice::R1_PARITY_ALL_MASKS " + json.dumps(
        {name: all_masks[name] for name in sorted(all_masks)}, separators=(",", ":")))
    if receipt["passed"]:
        for name in sorted(defects):
            print(f"::notice::R1_PARITY_KNOWN_DEFECT {name} mask={observed.get(name)}: "
                  "registered defect reproduced on this host; owner and handoff in the parity model")
    if not receipt["passed"]:
        # One annotation per broken case: the Actions log host is not always
        # reachable from a review sandbox, but the annotations API is.
        for item in receipt["failures"][:24]:
            kind = "R1_PARITY_KNOWN_DEFECT" if item["id"] in defects else "R1_PARITY_CASE"
            prefix = "::error::" if kind == "R1_PARITY_CASE" else "::notice::"
            print(f"{prefix}{kind} {item['id']} mask={item['mask']}: {item['detail'][:180]}")
            for line in details.get(item["id"], [])[:12]:
                print(f"::notice::R1_PARITY_DETAIL {item['id']} | {line[:460]}")
        for name, value in checks.items():
            if not value:
                print(f"::error::R1_PARITY_CHECK {name} is false")
        print(error_annotation(process.returncode, process.stdout, process.stderr))
    return 0 if receipt["passed"] else 1


def cmd_process_gate(args):
    if not windows_host_required():
        print("NATIVE_WINDOWS_REQUIRED: the process gate needs an actual Windows x86-64 host", file=sys.stderr)
        return 2
    os.chdir(ROOT)
    out = EVIDENCE.parent / "windows_process"
    out.mkdir(parents=True, exist_ok=True)
    before = source_hashes()
    argv = ["cargo", "test", "--test", "windows_process_tests", PROCESS_TEST, "--", "--exact", "--nocapture"]
    process = run(argv)
    manifest_path = out / "images/manifest.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
    records = manifest.get("records", [])
    names = [r.get("name") for r in records]
    native = {name for r, name in zip(records, names) if r.get("native") is True}
    markers = re.findall(r"\bWINDOWS_PROCESS_NATIVE_PASS (\S+)$", process.stdout, re.M)
    v1 = set(re.findall(r"^WINDOWS_PROCESS_V1 (\S+) ", process.stdout, re.M))
    v2 = set(re.findall(r"^WINDOWS_PROCESS_V2 (\S+) ", process.stdout, re.M))
    checks = dict(
        exit_zero=process.returncode == 0,
        test_result_ok="test result: ok. 1 passed; 0 failed; 0 ignored" in process.stdout,
        manifest_schema=manifest.get("schema") == "golda.windows-process.images.v1",
        native_target=manifest.get("native_windows_host") is True,
        exact_images=len(names) == IMAGE_COUNT == len(set(names)),
        native_images_declared=bool(native),
        every_native_image=set(markers) == native and len(markers) == len(native) and all(
            r.get("case") in ("success", "exit_code") for r in records if r.get("native")),
        ladder_v1=v1 == native,
        ladder_v2=v2 == native,
        exit_contracts=all(int(r.get("exit", -1)) in (0, 42) and int(r.get("child_exit", -1)) in (0, 42)
                           for r in records if r.get("native")),
        stable_sources=before == source_hashes(),
    )
    print("WINDOWS PROCESS NATIVE CHECKS", json.dumps(checks))
    for name, value in checks.items():
        if not value and os.environ.get("GITHUB_ACTIONS") == "true":
            print(f"::error::WINDOWS_PROCESS_CHECK {name} is false")
    receipt = dict(
        schema="golda.windows-process.native.v1",
        native_windows=True,
        scope=(f"{len(native)} native process images executed on this Windows host with a real child image "
               "installed per case, plus the V1/V2 ladder probes; the remaining "
               f"{IMAGE_COUNT - len(native)} fault/cap images are shim-only and are NOT native acceptance. "
               "Not full Windows driver parity."),
        platform=platform.platform(), machine=platform.machine(), argv=argv,
        rustc=subprocess.run(["rustc", "-Vv"], capture_output=True, text=True, check=True).stdout,
        checks=checks, source_hashes=before,
        records=[dict(r, sha256=_digest_or_missing(out / "images" / r.get("file", "")))
                 for r in records if r.get("native")],
        passed=all(checks.values()),
    )
    (out / "native.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print("WINDOWS PROCESS NATIVE", "PASS" if receipt["passed"] else "FAIL", json.dumps(checks))
    if not receipt["passed"]:
        for name, value in checks.items():
            if not value:
                print(f"::error::WINDOWS_PROCESS_CHECK {name} is false")
        print(error_annotation(process.returncode, process.stdout, process.stderr))
    return 0 if receipt["passed"] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    compare = sub.add_parser("compare")
    compare.add_argument("--linux")
    compare.add_argument("--windows")
    compare.add_argument("--out")
    compare.add_argument("--allow-pending-windows", action="store_true")
    compare.set_defaults(func=cmd_compare)
    baseline = sub.add_parser("baseline")
    baseline.add_argument("--zone", default="all")
    baseline.set_defaults(func=cmd_baseline)
    verify = sub.add_parser("verify-baseline")
    verify.add_argument("--fresh", default=str(EVIDENCE / "linux-all.json"))
    verify.add_argument("--baseline")
    verify.add_argument("--out")
    verify.set_defaults(func=cmd_verify_baseline)
    linux = sub.add_parser("linux-gate")
    linux.set_defaults(func=cmd_linux_gate)
    native = sub.add_parser("native-gate")
    native.set_defaults(func=cmd_native_gate)
    process = sub.add_parser("process-gate")
    process.set_defaults(func=cmd_process_gate)
    args = parser.parse_args()
    try:
        return args.func(args)
    except SystemExit:
        raise
    except BaseException as error:  # noqa: BLE001 - a gate must always explain itself
        import traceback

        tail = traceback.format_exc().strip().splitlines()[-3:]
        print(f"::error::R1_GATE_EXCEPTION {type(error).__name__}: {error}", file=sys.stderr)
        print(" | ".join(tail), file=sys.stderr)
        return 3


if __name__ == "__main__":
    raise SystemExit(main())
