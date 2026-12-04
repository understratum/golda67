#!/usr/bin/env python3
"""Paired, interleaved full-verifier microbenchmarks; stdlib only.

Build/copy each example executable from its corresponding source version first.
Both executables must use the SAME lifetime_bench harness/fixtures, with mandatory
checks enabled. This script does not build a baseline or disable safety checks.
Large/raw outputs belong in ignored tmp_bench/, not Git.
"""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', required=True, type=Path)
    parser.add_argument('--candidate', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--pairs', type=int, default=7)
    parser.add_argument('--iterations', type=int, default=3000)
    parser.add_argument('--samples', type=int, default=21)
    parser.add_argument('--cpu', type=int)
    args = parser.parse_args()
    if args.pairs < 3 or args.iterations < 10 or args.samples < 3:
        parser.error('need at least 3 pairs, 10 iterations and 3 samples')
    if args.cpu is not None and (not hasattr(os, 'sched_getaffinity') or args.cpu not in os.sched_getaffinity(0)):
        parser.error('selected CPU is not in the allowed affinity set')
    args.output.mkdir(parents=True, exist_ok=False)
    binaries = {'baseline': args.baseline.resolve(), 'candidate': args.candidate.resolve()}
    manifest = {
        'executables': {k: {'path': str(v), 'sha256': digest(v)} for k, v in binaries.items()},
        'platform': platform.platform(), 'cpu': args.cpu,
        'allowed_cpus': sorted(os.sched_getaffinity(0)) if hasattr(os, 'sched_getaffinity') else None,
        'pairs': args.pairs, 'iterations': args.iterations, 'samples': args.samples,
        'order': 'AB on even pair indices; BA on odd pair indices',
        'scope': 'full verify_program only; not whole-pipeline compilation or native runtime',
        'harness_sha256': digest('examples/lifetime_bench.rs'),
    }
    (args.output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    env = dict(os.environ, BENCH_ITERS=str(args.iterations), BENCH_SAMPLES=str(args.samples))
    def pin():
        os.sched_setaffinity(0, {args.cpu})
    measurements = {}
    fields = ['pair', 'order', 'version', 'case', 'iterations', 'samples', 'p50_ns', 'p95_ns']
    with (args.output / 'raw.csv').open('w', newline='') as out:
        writer = csv.DictWriter(out, fieldnames=fields)
        writer.writeheader()
        for pair in range(args.pairs):
            order = ['baseline', 'candidate'] if pair % 2 == 0 else ['candidate', 'baseline']
            for position, version in enumerate(order):
                run = subprocess.run([str(binaries[version])], env=env, check=True, capture_output=True,
                                     text=True, preexec_fn=pin if args.cpu is not None else None)
                rows = list(csv.DictReader(io.StringIO(run.stdout)))
                if not rows or len({r['case'] for r in rows}) != len(rows):
                    raise RuntimeError('empty or duplicate benchmark cases')
                parsed = {r['case']: {k: int(r[k]) for k in ('iterations', 'samples', 'p50_ns', 'p95_ns')} for r in rows}
                if any(r['samples'] != args.samples or r['iterations'] < 1 or r['p50_ns'] <= 0 or r['p95_ns'] <= 0 for r in parsed.values()):
                    raise RuntimeError('benchmark settings do not match requested repetitions')
                if measurements:
                    reference = next(iter(measurements.values()))
                    if parsed.keys() != reference.keys() or any((r['iterations'], r['samples']) != (reference[k]['iterations'], reference[k]['samples']) for k, r in parsed.items()):
                        raise RuntimeError('baseline/candidate fixture settings differ')
                measurements[pair, version] = parsed
                for name, row in parsed.items():
                    writer.writerow(dict(pair=pair, order=position, version=version, case=name, **row))
                out.flush()
                print(f'pair {pair + 1}/{args.pairs}: {version}', flush=True)
    summary = []
    for name in measurements[0, 'baseline']:
        row = {'case': name}
        for quantile in ('p50', 'p95'):
            a = [measurements[i, 'baseline'][name][quantile + '_ns'] for i in range(args.pairs)]
            b = [measurements[i, 'candidate'][name][quantile + '_ns'] for i in range(args.pairs)]
            delta = [(y / x - 1) * 100 for x, y in zip(a, b)]
            row.update({f'baseline_{quantile}_ns': statistics.median(a), f'candidate_{quantile}_ns': statistics.median(b),
                        f'paired_{quantile}_delta_pct': statistics.median(delta),
                        f'paired_{quantile}_min_pct': min(delta), f'paired_{quantile}_max_pct': max(delta)})
        summary.append(row)
    with (args.output / 'summary.csv').open('w', newline='') as out:
        writer = csv.DictWriter(out, fieldnames=list(summary[0]))
        writer.writeheader()
        writer.writerows(summary)
    lines = ['| Fixture | B0 p50 ns | B1 p50 ns | Paired p50 delta | Paired p95 delta |',
             '|---|---:|---:|---:|---:|']
    for row in summary:
        lines.append(f"| {row['case']} | {row['baseline_p50_ns']:.0f} | {row['candidate_p50_ns']:.0f} | {row['paired_p50_delta_pct']:+.1f}% | {row['paired_p95_delta_pct']:+.1f}% |")
    lines += ['', 'Delta = median of within-pair B1/B0 - 1, not a ratio of independently selected best runs.',
              'Process p50/p95 are quantiles of repeated sample timings, not individual-call latency.',
              'Pair min/max ranges are in summary.csv; they are not confidence intervals.',
              'This microbenchmark does not establish roadmap whole-pipeline/RSS performance gates.']
    report = '\n'.join(lines) + '\n'
    (args.output / 'summary.md').write_text(report)
    print(report)


if __name__ == '__main__':
    main()
