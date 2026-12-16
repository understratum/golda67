#!/usr/bin/env python3
"""Compare two prebuilt Golda allocator benchmarks; no compiler/network needed.

Example: python3 benchmarks/allocator_zeroed_ab.py .local/before .local/after
The binaries must be built from allocator_zeroed_reuse.gld at the same tier.
"""
import statistics
import subprocess
import sys
import time
from pathlib import Path

if len(sys.argv) != 3:
    raise SystemExit('usage: allocator_zeroed_ab.py BEFORE AFTER')
binaries = [str(Path(name).resolve(strict=True)) for name in sys.argv[1:]]
results = [[], []]
# Two warmup rounds; alternate order thereafter to reduce systematic bias.
for i in range(14):
    for j in ([0, 1] if i % 2 == 0 else [1, 0]):
        start = time.perf_counter()
        result = subprocess.run([binaries[j]], capture_output=True, check=True)
        elapsed = time.perf_counter() - start
        if result.stdout or result.stderr:
            raise RuntimeError(f'unexpected output from {binaries[j]}')
        if i >= 2:
            results[j].append(elapsed)
for name, samples in zip(('before', 'after'), results):
    print(f'{name}: median {statistics.median(samples):.6f}s; samples: ' +
          ', '.join(f'{x:.6f}' for x in samples))
before, after = map(statistics.median, results)
print(f'change: {(after / before - 1) * 100:+.1f}%')
