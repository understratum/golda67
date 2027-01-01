#!/usr/bin/env python3
"""R2 slice 1 (A7): fail-closed gates on silent wrap of counters and indices.

Why this gate exists (docs/GOLDA_FULL_REWRITE_PLAN.md, section R2: "гейты ... fail-closed на
молчаливый wrap счётчиков/индексов"): in a release build `1u128 << 128` does not panic, it
evaluates to `1u128 << 0`.  Every place/owner/byte mask in the B0 model is built by shifting a
fixed-width word by an index that comes from an `enumerate()` over a *growing* collection, so
the first input that exceeds the word's domain does not get a diagnostic - it silently aliases
object 0 and the verifier then proves the wrong thing.  A silent alias is worse than a crash:
the model reports success.

Gate W1 (hard, CI-blocking):
  For each `1uN << <expr>` / `uN::MAX << <expr>` site in the scanned Rust sources, the shift
  index must have a *local* proof of staying inside the word: an explicit bound (`< N`,
  `>= N` reject, `checked_shl`, `try_from`, `assert!`, `debug_assert!`), a modulo/AND fold, or a
  producer that cannot exceed the width (`trailing_zeros`, `leading_zeros`, `count_ones`, a
  literal, a bounded range like `0..2`).  Sites without local proof are violations and fail the
  build unless pinned in selfhost/r2/wrap-gates.json with a non-empty reason.  Pinning a site
  records the debt; it does not hide it, and the ledger's `totals.unproven` is the number the
  next slice has to drive down.

Gate W2 (hard, CI-blocking):
  The set of fixed-width mask families the inventory
  (selfhost/tools/r2_limits_inventory.py) observes must equal the set recorded in the gate
  ledger, so a new fixed-width word cannot be introduced without saying so here.

Gate W3 (self-test, hard):
  The detector is run against synthetic sources with known answers, because a gate that cannot
  demonstrate it fires is decoration.  --selftest proves it flags an unproven index and accepts
  a bounded one, for widths 8/64/128.

Usage:
  python3 selfhost/tools/r2_wrap_gates.py            # check (exit 1 = violations)
  python3 selfhost/tools/r2_wrap_gates.py --write    # pin the current unproven sites
  python3 selfhost/tools/r2_wrap_gates.py --selftest # detector fires on synthetic input
  python3 selfhost/tools/r2_wrap_gates.py --json     # machine-readable findings
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LEDGER = ROOT / "selfhost" / "r2" / "wrap-gates.json"
INVENTORY = ROOT / "selfhost" / "r2" / "limits-inventory.json"

SITE = re.compile(r"(?P<word>1u(?P<w1>8|16|32|64|128)|u(?P<w2>8|16|32|64|128)::MAX)\s*<<\s*")


def read_operand(text: str) -> str:
    """The shift-amount operand at the start of `text`: stops at a top-level space/comma/semi
    and at a closing paren that has no opener, so `3 }` -> `3`, `(sib >> 6)` -> `(sib >> 6)`."""
    text = text.strip()
    depth = 0
    for i, ch in enumerate(text):
        if ch in "([":
            depth += 1
        elif ch in ")]":
            if depth == 0:
                return text[:i]
            depth -= 1
        elif depth == 0 and ch in " ,;":
            return text[:i]
    return text[:80]
# Local evidence that the shift index cannot leave the word.
PROOF = re.compile(
    r"checked_shl|debug_assert|assert!|try_from|%\s*\d+|&\s*\(?\s*\d+\s*\)?\s*[-&)]|trailing_zeros"
    r"|leading_zeros|count_ones|checked_sub|checked_add|\.min\(|for\s+\w+\s+in\s+0\.\.\d"
)
LITERAL_INDEX = re.compile(r"^(\d+)\b")
SCAN_DEFAULT = ["src"]


def judge(lines: list[str], label: str) -> list[dict]:
    """Classify every fixed-width shift site in `lines` by whether the index is locally proven."""
    rows = []
    for number, line in enumerate(lines, 1):
        for m in SITE.finditer(line):
            width = int(m.group("w1") or m.group("w2"))
            rhs = read_operand(line[m.end():])
            literal = LITERAL_INDEX.match(rhs)
            if literal and literal.group(1) == rhs:
                bounded, proof = int(rhs) < width, "literal index"
            else:
                window = " ".join(lines[max(0, number - 7):number + 2])
                bounded = bool(PROOF.search(window)) or bool(re.search(
                    rf"(>=?\s*{width}\b)|(<\s*{width}\b)|(%\s*{width}\b)", line))
                proof = "local bound" if bounded else "none"
            rows.append(dict(file=label, line=number, width=width, index=rhs, proof=proof,
                             bounded=bounded, code=re.sub(r"\s+", " ", line.strip())[:120]))
    return rows


def scan(roots: list[str]) -> list[dict]:
    """Every fixed-width shift site in `roots`, with whether its index is locally proven."""
    rows = []
    for name in roots:
        base = ROOT / name
        files = sorted(base.glob("*.rs")) if base.is_dir() else ([base] if base.exists() else [])
        for path in files:
            label = path.relative_to(ROOT).as_posix() if path.is_relative_to(ROOT) else str(path)
            rows += judge(path.read_text(encoding="utf-8", errors="replace").splitlines(), label)
    return rows


def key(row: dict) -> str:
    """Content-stable identity: a moved line keeps its waiver, an edited one does not."""
    digest = hashlib.sha1(row["code"].encode()).hexdigest()[:8]
    return f"{row['file']}#{row['width']}#{row['index'][:20]}#{digest}"


def load(path: Path = LEDGER) -> dict:
    if not path.exists():
        return dict(schema="golda.r2.wrap-gates.v1", mask_domains=[], waivers=[])
    return json.loads(path.read_text())


def check_from_rows(rows: list[dict], ledger_path: Path) -> tuple[dict, int]:
    unproven = [r for r in rows if not r["bounded"]]
    ledger = load(ledger_path)
    waivers = {w["site"]: w for w in ledger.get("waivers", [])}
    violated = {key(r) for r in unproven}
    findings = dict(
        sites=len(rows), unproven=len(unproven), pinned=len(waivers),
        new=sorted(violated - set(waivers)),
        stale=sorted(set(waivers) - violated),
        weak_reasons=sorted(s for s, w in waivers.items() if len(str(w.get("reason", "")).strip()) < 40),
        domain_drift=sorted(set(ledger.get("mask_domains", []))
                            ^ set(json.loads(INVENTORY.read_text())["mask_domains"])) if INVENTORY.exists() else [],
    )
    # Fail closed: an un-pinned site, a waiver without a real reason, a mask-domain family the
    # inventory and the ledger disagree about, or a missing ledger while violations exist.
    hard = bool(findings["new"]) or bool(findings["weak_reasons"]) or bool(findings["domain_drift"]) \
        or (bool(unproven) and not waivers)
    return findings, (1 if hard else 0)


# ------------------------------------------------------------------ W3 self-test
CASES = [
    ("bounded_literal", "fn a() -> u64 { 1u64 << 3 }\n", False),
    ("bounded_trailing_zeros", "fn a(x: u128) -> u128 { let i = x.trailing_zeros(); 1u128 << i }\n", False),
    ("bounded_modulo", "fn a(i: usize) -> u64 { 1u64 << (i % 64) }\n", False),
    ("bounded_guard", "fn a(i: usize) -> u128 { if i >= 128 { return 0; } 1u128 << i }\n", False),
    ("unproven_index", "fn a(v: &[u64]) -> u128 { for (i, x) in v.iter().enumerate() { let m = 1u128 << i; } }\n", True),
    ("unproven_narrow", "fn a(lane: usize) -> u8 { 1u8 << lane }\n", True),
    ("unproven_word_max", "fn a(bit: usize) -> u32 { u32::MAX << bit }\n", True),
]


def selftest() -> int:
    with tempfile.TemporaryDirectory(prefix="golda-wrap-selftest-") as d:
        tmp = Path(d) / "src"
        tmp.mkdir()
        for name, source, _ in CASES:
            (tmp / f"{name}.rs").write_text(source)
        global ROOT  # scan() resolves through ROOT; point it at the fixture tree only
        rows = []
        for path in sorted(tmp.glob("*.rs")):
            rows += judge(path.read_text().splitlines(), path.name)
        failures = []
        for name, _, expect_violation in CASES:
            mine = [r for r in rows if r["file"] == f"{name}.rs"]
            got = any(not r["bounded"] for r in mine)
            found = len(mine)
            print(f"WRAP_SELFTEST {name} sites={found} flagged={got} expected={expect_violation} "
                  + ("OK" if got == expect_violation and found >= 1 else "MISMATCH"))
            if found < 1 or got != expect_violation:
                failures.append(name)
        # The ledger round-trip must be able to fail too: an empty ledger over violating
        # sources is a violation, never a silent pass.
        with tempfile.TemporaryDirectory(prefix="golda-wrap-ledger-") as empty:
            findings, rc = check_from_rows(rows, Path(empty) / "absent.json")
            print(f"WRAP_SELFTEST empty_ledger_fails={bool(findings['new']) and rc == 1}")
            if not (findings["new"] and rc == 1):
                failures.append("empty_ledger")
        print(f"WRAP_SELFTEST sites_total={len(rows)} mismatches={len(failures)}")
        return 1 if failures else 0


REASONS = {
    "src/sir_byte_masks.rs": ("B0 byte-mask object index enumerates Layout.ranges, whose length is bounded "
        "only by the u128 place mask of the same function, which nothing proves locally; aliases object 0 "
        "past 128 places. R2 slice 2 replaces it with the scalable bitset."),
    "src/sir_lifetime.rs": ("B0 place/owner mask index enumerates function locals and cells; the 128-object "
        "domain is what R2 slice 1 measures and slice 2 replaces. No local bound exists today, so this is "
        "pinned debt rather than a silent pass."),
    "src/sir_memory_contracts.rs": ("B0 memory-cell index enumerates memory.cells, bounded by the "
        "4096-aggregate budget rather than by the word width, so an oversize function can alias cell 0."),
    "src/sir_regions.rs": ("B0 region fact index enumerates parameters (2*i+1 / 2*i+2); the count is bounded "
        "by the local count, not by the u128 domain."),
    "src/sir_loan_memory.rs": ("Unit-test module exercising an explicit cell index; not a production path, "
        "kept visible so the gate cannot be quietly widened."),
    "src/frontend.rs": ("B0 scalar-set index over a bit run; the run length is a lexer/typing fact rather "
        "than a locally proven bound, so it is pinned and re-checked by the R2 gate work."),
    "src/trust.rs": ("B0 lane/domain mask built from a width expression; no local proof that the expression "
        "stays under the word width."),
    "src/stdlib.rs": ("B0 catalogue mask over element indices; bounded by the catalog table itself, not "
        "locally proven."),
    "src/memory_oracle.rs": ("B0 oracle mask over width-derived byte counts; the derivation is not locally "
        "proven against the word width."),
}
FALLBACK = ("Pre-R2 B0 site: the shift index has no local bound against the word width, so an "
            "oversize input aliases bit 0 instead of diagnosing. Pinned as measured debt; the "
            "count may only shrink.")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--write", action="store_true", help="pin the current unproven sites as waivers")
    ap.add_argument("--json", action="store_true", help="dump findings as JSON")
    ap.add_argument("--selftest", action="store_true", help="verify the detector fires")
    ap.add_argument("--root", action="append", choices=None, default=None, metavar="DIR",
                    help="source root to scan (repeatable, default: src)")
    ap.add_argument("--ledger", default=str(LEDGER))
    args = ap.parse_args()

    if args.selftest:
        return selftest()

    roots = args.root or SCAN_DEFAULT
    ledger_path = Path(args.ledger)
    rows = scan(roots)
    unproven = [r for r in rows if not r["bounded"]]

    if args.write:
        inventory = json.loads(INVENTORY.read_text()) if INVENTORY.exists() else {"mask_domains": []}
        known = {w["site"]: w for w in load(ledger_path).get("waivers", [])}
        waivers = []
        for row in unproven:
            site = key(row)
            prior = known.get(site, {})
            waivers.append(dict(
                site=site, file=row["file"], line=row["line"], width=row["width"], index=row["index"],
                domain=row["width"], code=row["code"],
                reason=prior.get("reason") or REASONS.get(row["file"], FALLBACK),
                owner=prior.get("owner", "A7 / R2 slice 2"),
            ))
        ledger_path.parent.mkdir(parents=True, exist_ok=True)
        ledger_path.write_text(json.dumps(dict(
            schema="golda.r2.wrap-gates.v1",
            meaning="Pinned silent-wrap debt: fixed-width word shifts whose index has no local "
                    "bound. New un-pinned sites fail CI; this count may only shrink.",
            mask_domains=inventory["mask_domains"],
            scanned_roots=roots,
            totals=dict(sites=len(rows), unproven=len(unproven)),
            waivers=sorted(waivers, key=lambda w: w["site"]),
        ), indent=2) + "\n")
        print(f"WRAP_LEDGER {ledger_path.relative_to(ROOT) if ledger_path.is_relative_to(ROOT) else ledger_path}"
              f" sites={len(rows)} unproven={len(unproven)}")
        return 0

    findings, rc = check_from_rows(rows, ledger_path)
    if args.json:
        print(json.dumps(findings, indent=2))
    else:
        print(f"WRAP_GATE sites_scanned={findings['sites']} unproven={findings['unproven']} "
              f"pinned={findings['pinned']} new={len(findings['new'])} stale={len(findings['stale'])} "
              f"weak_reasons={len(findings['weak_reasons'])} domain_drift={len(findings['domain_drift'])}")
        for site in findings["new"][:40]:
            print(f"WRAP_UNPINNED {site}")
        for site in findings["weak_reasons"][:10]:
            print(f"WRAP_WEAK_REASON {site}")
        for d in findings["domain_drift"]:
            print(f"WRAP_DOMAIN_DRIFT mask width {d} is in the inventory but not the gate ledger (or vice versa)")
        for site in findings["stale"][:10]:
            print(f"WRAP_STALE_NOTE {site} (now proven; drop the waiver)")
        print("WRAP_GATE " + ("FAIL" if rc else "PASS"))
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
