#!/usr/bin/env python3
"""Summarize safety_pipeline_bench CSV files; Python stdlib only.

Bootstrap whole worker-round pairs, NOT the correlated warm iterations.
Intervals are exploratory on a shared/unpinned host, not a release gate.
Usage: python3 benchmarks/safety_pipeline_report.py tmp_bench/pipeline_ab_final*.csv

Two modes:
- A/B (a `baseline` revision is present): the historical paired-delta table,
  unchanged.
- Absolute (no baseline revision): one revision only; prints absolute
  p50/p95 over worker-round medians instead of raising, so a single-revision
  baseline can be recorded reproducibly.

Both modes append a counters table when the CSV carries the bench's counter
columns: VerificationStats (functions/expressions/statements/cfg_terms/
signature_lookups/max_pending) taken from `BuildArtifact.verification_stats`
(the verified revision's own stats, as returned by the compile API), and
incremental cache hits from `SuperoptReport.incremental_cache_hits`. CSVs without counter columns get an
explicit "n/a" gap note instead of invented numbers.
"""
import collections
import csv
import random
import statistics
import sys

COUNTER_FIELDS = (
    "stats_functions", "stats_expressions", "stats_statements",
    "stats_cfg_terms", "stats_signature_lookups", "stats_max_pending",
)


def _range_text(values):
    """Single value, or an honest min-max range when counters vary."""
    lo, hi = min(values), max(values)
    return str(lo) if lo == hi else "%d\u2013%d" % (lo, hi)


def _latency(samples):
    samples = sorted(samples)
    return "%.2f/%.2f" % (statistics.median(samples) / 1000,
                          samples[(95 * len(samples) + 99) // 100 - 1] / 1000)


def main(paths):
    groups = collections.defaultdict(lambda: collections.defaultdict(list))
    rss = collections.defaultdict(lambda: collections.defaultdict(list))
    counters = collections.defaultdict(list)   # (revision, case, tier) -> [tuples]
    cache_hits = collections.defaultdict(list)  # (revision, case, tier, state) -> [int]
    for batch, path in enumerate(paths):
        with open(path, encoding="utf-8") as source:
            for row in csv.DictReader(source):
                key = row["case"], row["tier"], row["state"]
                groups[key][row["revision"], batch, int(row["round"])].append(int(row["pipeline_ns"]))
                if row["process_peak_rss_kib"]:
                    rss[key][row["revision"]].append(int(row["process_peak_rss_kib"]))
                if row.get("stats_functions"):
                    counters[(row["revision"], row["case"], row["tier"])].append(tuple(
                        int(row[field]) for field in COUNTER_FIELDS))
                    cache_hits[(row["revision"], row["case"], row["tier"], row["state"])].append(
                        int(row["cache_hits"]))
    revisions = {revision for rounds in groups.values() for revision, _, _ in rounds}
    if "baseline" in revisions:
        _print_ab(groups, rss)
    else:
        _print_absolute(groups, rss)
    _print_counters(counters, cache_hits)


def _print_ab(groups, rss):
    rng = random.Random(0x53414645)
    print("| Case | Tier | State | B1 p50/p95 µs | B2 p50/p95 µs | Paired Δ% [95% bootstrap CI] | Max RSS B1/B2 KiB |")
    print("|---|---|---|---:|---:|---|---:|")
    for key, rounds in sorted(groups.items()):
        pairs = sorted((batch, index) for revision, batch, index in rounds if revision == "baseline")
        baseline = [statistics.median(rounds["baseline", batch, index]) for batch, index in pairs]
        candidate = [statistics.median(rounds["candidate", batch, index]) for batch, index in pairs]
        changes = [100 * (b / a - 1) for a, b in zip(baseline, candidate)]
        boot = sorted(statistics.median(rng.choices(changes, k=len(changes))) for _ in range(10000))
        def memory(revision):
            values = rss[key][revision]
            return str(max(values)) if values else "n/a"
        print("| %s | %s | %s | %s | %s | %+.1f [%+.1f, %+.1f] | %s/%s |" % (
            *key, _latency(baseline), _latency(candidate), statistics.median(changes), boot[249], boot[9749],
            memory("baseline"), memory("candidate")))


def _print_absolute(groups, rss):
    # Single revision, no baseline executable: absolute p50/p95 over
    # worker-round medians (warm iterations within a worker are correlated
    # and are NOT independent samples). No paired delta is claimed.
    print("Single-revision run (no baseline): absolute values over worker-round medians.")
    print("| Case | Tier | State | p50/p95 µs | Worker samples | Max RSS KiB |")
    print("|---|---|---|---:|---:|---:|")
    for key, rounds in sorted(groups.items()):
        medians = [statistics.median(values) for values in rounds.values()]
        # One revision in this mode; if several somehow appear, merge by
        # taking each (batch, round) pair's median across revisions.
        if len({revision for revision, _, _ in rounds}) > 1:
            by_pair = collections.defaultdict(list)
            for (revision, batch, index), values in rounds.items():
                by_pair[batch, index].append(statistics.median(values))
            medians = [statistics.median(values) for values in by_pair.values()]
        rss_values = [value for values in rss[key].values() for value in values]
        print("| %s | %s | %s | %s | %d | %s |" % (
            *key, _latency(medians), len(medians),
            str(max(rss_values)) if rss_values else "n/a"))


def _print_counters(counters, cache_hits):
    if not counters:
        print("Counters: n/a \u2014 CSV has no stats_*/cache_hits columns "
              "(pre-counter bench output); no values are invented.")
        return
    print("Counters: VerificationStats from BuildArtifact.verification_stats "
          "(the verified revision's stats as returned by the compile API) and "
          "SuperoptReport.incremental_cache_hits.")
    print("| Revision | Case | Tier | Functions | Expressions | Statements | CFG terms | Signature lookups | Max pending | Cache hits cold | Cache hits warm |")
    print("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for (revision, case, tier), samples in sorted(counters.items()):
        fields = [_range_text([sample[i] for sample in samples]) for i in range(len(COUNTER_FIELDS))]
        hits = []
        for state in ("cold", "warm"):
            values = cache_hits.get((revision, case, tier, state), [])
            hits.append(_range_text(values) if values else "n/a")
        print("| %s | %s | %s | %s |" % (revision, case, tier, " | ".join(fields + hits)))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    main(sys.argv[1:])
