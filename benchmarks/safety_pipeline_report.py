#!/usr/bin/env python3
"""Summarize safety_pipeline_bench CSV files; Python stdlib only.

Bootstrap whole worker-round pairs, NOT the correlated warm iterations.
Intervals are exploratory on a shared/unpinned host, not a release gate.
Usage: python3 benchmarks/safety_pipeline_report.py tmp_bench/pipeline_ab_final*.csv
"""
import collections
import csv
import random
import statistics
import sys


def main(paths):
    groups = collections.defaultdict(lambda: collections.defaultdict(list))
    rss = collections.defaultdict(lambda: collections.defaultdict(list))
    for batch, path in enumerate(paths):
        with open(path, encoding="utf-8") as source:
            for row in csv.DictReader(source):
                key = row["case"], row["tier"], row["state"]
                groups[key][row["revision"], batch, int(row["round"])].append(int(row["pipeline_ns"]))
                if row["process_peak_rss_kib"]:
                    rss[key][row["revision"]].append(int(row["process_peak_rss_kib"]))
    rng = random.Random(0x53414645)
    print("| Case | Tier | State | B1 p50/p95 µs | B2 p50/p95 µs | Paired Δ% [95% bootstrap CI] | Max RSS B1/B2 KiB |")
    print("|---|---|---|---:|---:|---|---|")
    for key, rounds in sorted(groups.items()):
        pairs = sorted((batch, index) for revision, batch, index in rounds if revision == "baseline")
        if not pairs:
            raise ValueError("A/B report requires a baseline executable")
        baseline = [statistics.median(rounds["baseline", batch, index]) for batch, index in pairs]
        candidate = [statistics.median(rounds["candidate", batch, index]) for batch, index in pairs]
        changes = [100 * (b / a - 1) for a, b in zip(baseline, candidate)]
        boot = sorted(statistics.median(rng.choices(changes, k=len(changes))) for _ in range(10000))
        def latency(samples):
            samples = sorted(samples)
            return "%.2f/%.2f" % (statistics.median(samples) / 1000, samples[(95 * len(samples) + 99) // 100 - 1] / 1000)
        def memory(revision):
            values = rss[key][revision]
            return str(max(values)) if values else "n/a"
        print("| %s | %s | %s | %s | %s | %+.1f [%+.1f, %+.1f] | %s/%s |" % (
            *key, latency(baseline), latency(candidate), statistics.median(changes), boot[249], boot[9749],
            memory("baseline"), memory("candidate")))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    main(sys.argv[1:])
