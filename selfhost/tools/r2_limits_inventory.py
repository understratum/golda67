#!/usr/bin/env python3
"""R2 slice 1 (A7): deterministic inventory of the fixed limits the B0 core carries today.

Reads only the repository sources, so the numbers are reproducible without a Rust
toolchain and without a runner: every bound is recorded as {file, line, kind, name,
value, unit, consequence, evidence}. Nothing here is inferred from a comment - a row
exists only if the literal is in the cited line range, which `r2_scale_contour_tests`
re-checks against the committed JSON on every cargo test run.

Three families, in the order the R2 plan names them ("фиксированные masks на 127
объектов", "таблицы", "бюджеты"):

  mask    - object/owner/index sets stored in a fixed-width word (u128/u64/u32/u8).
            A mask site is only safe while its index domain is bounded elsewhere;
            an unbounded index into a fixed word is a silent wrap, so each row also
            records whether a bound was found near the site.
  table   - a fixed-size array/struct/const that caps the number of objects
            (collection slots, descriptor tables, import tables, grammar cells).
  budget  - an explicit resource ceiling whose breach raises a diagnostic
            ("... budget exceeded", "... limit exceeded", `> N`, `>= N` guards).

Usage:
  python3 selfhost/tools/r2_limits_inventory.py [--write] [--check] [--json OUT]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LEDGER = ROOT / "selfhost" / "r2" / "limits-inventory.json"

# ---------------------------------------------------------------- mask families
# `1u128 << i` / `1u64 << i` / `u64::MAX << i`: the width is the object domain.
SHIFT = re.compile(r"(1u(8|16|32|64|128)\s*<<|u(8|16|32|64|128)::MAX\s*<<|<<\s*(object|slot|place|bit|index|idx|i)\b)")
TRAILING = re.compile(r"\.(trailing_zeros|leading_zeros|count_ones)\(")
# A bound that keeps an index inside the word: `object < 128`, `% 64`, `>= 128` reject.
BOUND = re.compile(r"(<\s*128|<=\s*127|>\s*127|>=\s*128|%\s*64|<\s*64|<=\s*63|>\s*63|>=\s*64|checked_shl|u128::from|usize::try_from|assert!\(.*<\s*128|try_from\()")

# ------------------------------------------------------------------ table families
FIXED_ARRAY = re.compile(r"(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*:\s*\[\s*(?P<ty>[A-Za-z_][A-Za-z0-9_()\[\] ]*?)\s*;\s*(?P<n>\d{1,6})\s*\]")
FIXED_CONST = re.compile(r"const\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*:\s*usize\s*=\s*(?P<n>\d{1,6})\s*;")
FIXED_STRUCT = re.compile(r"struct\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*\{[^}]*?\[\s*[A-Za-z_][A-Za-z0-9_()\[\] ]*?\s*;\s*(?P<n>\d{1,6})\s*\]")

# ---------------------------------------------------------------- budget families
BUDGET_DIAG = re.compile(r"(?P<msg>[A-Za-z0-9_ ./-]*(?:budget|limit)[A-Za-z0-9_ .-]*exceeded)")
BOUND_GUARD = re.compile(r"(?:>=|>)\s*(?P<n>\d{1,9})(?:\*(?:1024|K|M))?(?:usize|u64|u32|u128|i64)?")
MB = re.compile(r"(?P<n>\d+)\s*\*\s*1024\s*\*\s*1024")

RUST_SOURCES = sorted((ROOT / "src").glob("*.rs")) + sorted((ROOT / "tests").glob("*.rs"))
GOLDA_SOURCES = sorted((ROOT / "runtime").rglob("*.gld")) + sorted((ROOT / "selfhost").rglob("*.gld"))


def rel(path: Path) -> str:
    return path.relative_to(ROOT).as_posix()


def mask_rows() -> list[dict]:
    """Fixed-width word sites in the compiler core (src/*.rs: a word width is a Rust-level
    fact and the object domain it implies is what caps the B0 model today)."""
    rows = []
    for path in RUST_SOURCES:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        for number, line in enumerate(lines, 1):
            if not SHIFT.search(line):
                continue
            widths = {int(g) for m in SHIFT.finditer(line) for g in m.groups() if g and g.isdigit()}
            # An identifier-indexed shift has no literal width here: fall back to the
            # widest word the site mentions, else 64, and let bounded_evidence decide.
            domain = max(widths, default=64)
            # A bound counts only if it is on the site line or within three lines of it;
            # an unbounded index into a fixed word is exactly the silent wrap the R2 gates
            # must refuse to accept.
            window = " ".join(lines[max(0, number - 4):number + 3])
            rows.append(dict(
                family="mask", group="rust", file=rel(path), line=number, domain=domain,
                bounded_evidence=bool(BOUND.search(window)), code=line.strip()[:150],
            ))
    return rows


def table_rows() -> list[dict]:
    rows = []
    for group, files in (("rust", RUST_SOURCES), ("gld", GOLDA_SOURCES)):
        for path in files:
            text = path.read_text(encoding="utf-8", errors="replace")
            lines = text.splitlines()
            for pattern in (FIXED_ARRAY, FIXED_CONST):
                for m in pattern.finditer(text):
                    n = int(m.group("n"))
                    # Only limit-shaped capacities: fixed arrays/consts below 16 are data
                    # layout, not a scale ceiling.
                    if n < 16 or n > 8_388_608:
                        continue
                    line = text[:m.start()].count("\n") + 1
                    rows.append(dict(
                        family="table", group=group, file=rel(path), line=line, kind=pattern.pattern,
                        name=m.group("name"), capacity=n, code=lines[line - 1].strip()[:150],
                    ))
    # Deduplicate: one row per (file, name, capacity); keep the smallest line number.
    seen: dict[tuple, dict] = {}
    for row in rows:
        key = (row["file"], row["name"], row["capacity"])
        if key not in seen or row["line"] < seen[key]["line"]:
            seen[key] = row
    rows = list(seen.values())
    for row in rows:
        row.pop("kind", None)
    return sorted(rows, key=lambda r: (r["file"], r["line"]))


def budget_rows() -> list[dict]:
    rows = []
    for group, files in (("rust", RUST_SOURCES), ("gld", GOLDA_SOURCES)):
        for path in files:
            lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
            for number, line in enumerate(lines, 1):
                diag = BUDGET_DIAG.search(line)
                if not diag:
                    continue
                # The guard usually sits on the same line (or the previous one).
                window = " ".join(lines[max(0, number - 3):number])
                sizes = []
                for m in MB.finditer(window):
                    sizes.append(int(m.group("n")) * 1024 * 1024)
                for m in BOUND_GUARD.finditer(window):
                    raw = m.group("n")
                    value = int(raw)
                    if value <= 1:
                        continue
                    sizes.append(value)
                rows.append(dict(
                    family="budget", group=group, file=rel(path), line=number,
                    diagnostic=diag.group("msg").strip(), values=sorted(set(sizes))[:6],
                    code=line.strip()[:150],
                ))
    return rows


def build() -> dict:
    mask, table, budget = mask_rows(), table_rows(), budget_rows()
    unbounded = [r for r in mask if not r["bounded_evidence"]]
    capacities: dict[int, int] = {}
    for row in table:
        capacities[row["capacity"]] = capacities.get(row["capacity"], 0) + 1
    # Split every count by tree zone. Without it the headline numbers read as if they described the
    # shipped model, while about half of the capacity-16 rows are test fixtures: #289 added
    # `const GRID: [u64; 16]` in tests/r2_arith_u64_tests.rs and the capacity-16 count went up by one
    # without the compiler gaining anything. The split is computed here so the report cannot drift
    # away from it.
    def zone(rows):
        b0 = sum(1 for r in rows if not r["file"].startswith("tests/"))
        return dict(b0=b0, tests=len(rows) - b0)

    cap16 = [r for r in table if r["capacity"] == 16]
    headline = dict(
        zones=dict(b0="src/, runtime/, selfhost/", tests="tests/ fixtures, not shipped limits"),
        mask_by_zone=zone(mask), table_by_zone=zone(table), budget_by_zone=zone(budget),
        capacity16_by_zone=zone(cap16),
        mask_word_domains=sorted({r["domain"] for r in mask}),
        widest_object_domain=max((r["domain"] for r in mask), default=0),
        mask_sites=len(mask), mask_sites_unproven=len(unbounded),
        capacity_hist=dict(sorted(capacities.items(), key=lambda kv: -kv[1])[:8]),
        fixed_collections_at_16=capacities.get(16, 0),
        named_budgets=sorted({r["diagnostic"] for r in budget})[:24],
    )
    return dict(
        schema="golda.r2.limits-inventory.v1",
        method=(
            "Static scan of src/*.rs, runtime/**/*.gld and selfhost/**/*.gld. mask rows are fixed-width "
            "word sites (`1u128 << i`, `u64::MAX << i`, index shifts) recorded with the word width = the "
            "object domain and whether a bound was found within 3 lines; table rows are fixed-size arrays "
            "and usize consts = object capacity; budget rows are diagnostics whose text contains "
            "budget/limit + exceeded, recorded with every numeric guard on the site or the line above. "
            "Numbers are capacities and widths, not measurements of runtime cost. The runtime side is the "
            "contour harness selfhost/tools/r2_scale_contour.py (CI job r2-scale-contour), which turns these "
            "capacities into observed outcomes on the 127/1k/16k/64k ladder from "
            "selfhost/tools/r2_scale_gen.py; the gate of record for unproven fixed-width indices is "
            "selfhost/tools/r2_wrap_gates.py with selfhost/r2/wrap-gates.json."
        ),
        counts=dict(mask=len(mask), table=len(table), budget=len(budget), mask_unbounded=len(unbounded)),
        headline=headline,
        mask_domains=sorted({r["domain"] for r in mask}),
        smallest_table_capacities=sorted({r["capacity"] for r in table})[:12],
        rows=mask + table + budget,
    )


def fingerprint(inventory: dict) -> str:
    stable = json.dumps(
        [dict(family=r["family"], file=r["file"], name=r.get("name") or r.get("diagnostic") or r["code"][:40],
              value=r.get("capacity") or r.get("domain") or r.get("values"), bounded=r.get("bounded_evidence"))
         for r in sorted(inventory["rows"], key=lambda r: (r["family"], r["file"], r["line"]))],
        sort_keys=True,
    )
    return hashlib.sha256(stable.encode()).hexdigest()[:16]


def markdown(inventory: dict) -> str:
    h = inventory["headline"]
    out = [f"# R2 limits inventory (B0 core, generated)\n",
           f"schema: `{inventory['schema']}`  fingerprint: `{fingerprint(inventory)}`  "
           f"rows: mask {inventory['counts']['mask']} / table {inventory['counts']['table']} / "
           f"budget {inventory['counts']['budget']}\n",
           "\n" + inventory["method"] + "\n",
           "\n## Headline\n",
           f"- fixed mask word domains: **{', '.join(str(d) for d in h['mask_word_domains'])}** "
           f"(objects/bytes addressable per word); widest object domain **{h['widest_object_domain']}**",
           f"- by tree zone (`b0` = src/ + runtime/ + selfhost/, `tests` = tests/ fixtures): mask "
           f"{h['mask_by_zone']['b0']} b0 + {h['mask_by_zone']['tests']} tests; table "
           f"{h['table_by_zone']['b0']} b0 + {h['table_by_zone']['tests']} tests; budget "
           f"{h['budget_by_zone']['b0']} b0 + {h['budget_by_zone']['tests']} tests",
           f"- mask sites {h['mask_sites']}, of which **{h['mask_sites_unproven']}** have no bound within "
           f"3 lines (the ±6-line window used by `r2_wrap_gates.py` is the gate of record)",
           f"- fixed capacity histogram (capacity: sites): "
           f"{', '.join(f'{k}: {v}' for k, v in h['capacity_hist'].items())}",
           f"- **{h['fixed_collections_at_16']}** fixed-size collections of 16 elements = "
           f"{h['capacity16_by_zone']['b0']} in b0 sources + {h['capacity16_by_zone']['tests']} in tests/ "
           f"fixtures (the R1-GROW row: `ArrayList.items: [int; 16]` and friends; only the b0 half is a "
           f"claim about shipped limits)",
           f"- named budget diagnostics ({len(h['named_budgets'])} shown of {inventory['counts']['budget']}): "
           f"{'; '.join(h['named_budgets'][:12])}", ""]
    out.append("\n## Mask sites without a nearby bound (silent-wrap candidates)\n")
    out.append("| file | line | word width = object domain | site |\n| --- | --- | --- | --- |")
    for r in inventory["rows"]:
        if r["family"] == "mask" and not r["bounded_evidence"]:
            out.append(f"| `{r['file']}` | {r['line']} | {r['domain']} | `{r['code'][:90]}` |")
    out.append("\n## Fixed capacities (tables)\n")
    out.append("| file | line | name | capacity |\n| --- | --- | --- | --- |")
    for r in inventory["rows"]:
        if r["family"] == "table":
            out.append(f"| `{r['file']}` | {r['line']} | `{r['name']}` | {r['capacity']} |")
    out.append("\n## Budget diagnostics (measured ceilings)\n")
    out.append("| file | line | diagnostic | guard values |\n| --- | --- | --- | --- |")
    for r in inventory["rows"]:
        if r["family"] == "budget":
            out.append(f"| `{r['file']}` | {r['line']} | {r['diagnostic']} | {', '.join(str(v) for v in r['values']) or '-'} |")
    return "\n".join(out) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--write", action="store_true", help="write the JSON ledger")
    ap.add_argument("--markdown", help="also write a human-readable table here")
    ap.add_argument("--check", action="store_true", help="fail if the committed ledger differs")
    ap.add_argument("--json", default=str(LEDGER))
    args = ap.parse_args()

    inventory = build()
    inventory["fingerprint"] = fingerprint(inventory)
    payload = json.dumps(inventory, indent=2, sort_keys=True) + "\n"
    target = Path(args.json)
    if args.check:
        if not target.exists():
            print(f"::error::LIMITS_LEDGER_MISSING: {target}")
            return 2
        if target.read_text() != payload:
            # Say *what* moved: a stale ledger on a runner with no toolchain is otherwise
            # undiagnosable, and "re-run --write" is not an explanation of the difference.
            committed = target.read_text().splitlines()
            fresh = payload.splitlines()
            print(f"LIMITS_LEDGER_STALE rows_committed={len(committed)} rows_regenerated={len(fresh)}",
                  file=sys.stderr)
            shown = 0
            for i, (a, b) in enumerate(zip(committed, fresh)):
                if a != b:
                    print(f"::error::LIMITS_DIFF line {i + 1}: committed={a.strip()[:160]} "
                          f"regenerated={b.strip()[:160]}", file=sys.stderr)
                    shown += 1
                    if shown >= 3:
                        break
            if shown == 0:
                print("::error::LIMITS_DIFF only trailing lines differ", file=sys.stderr)
            print("LIMITS_LEDGER_STALE: re-run r2_limits_inventory.py --write", file=sys.stderr)
            return 1
        print(f"LIMITS_LEDGER current ({inventory['counts']})")
        return 0
    if args.write:
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(payload)
        print(f"LIMITS_LEDGER {target} rows={len(inventory['rows'])} {inventory['counts']}")
    if args.markdown:
        Path(args.markdown).write_text(markdown(inventory))
        print(f"LIMITS_MARKDOWN {args.markdown}")
    if not args.write and not args.markdown:
        print(payload)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
