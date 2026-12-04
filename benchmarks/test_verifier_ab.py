"""Deterministic tests of the A/B report harness, not performance measurements."""
import csv
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('verifier_ab.py').resolve()


class VerifierABTests(unittest.TestCase):
    def executable(self, root, name, latency, case='fixture', fail=False):
        path = root / name
        path.write_text('#!/usr/bin/env python3\nimport os\n' +
                        ('raise SystemExit(9)\n' if fail else
                         f'print("case,iterations,samples,p50_ns,p95_ns")\n'
                         f'print("{case}," + os.environ["BENCH_ITERS"] + "," + os.environ["BENCH_SAMPLES"] + ",{latency},{latency * 2}")\n'))
        path.chmod(0o700)
        return path

    def run_report(self, a, b, output):
        return subprocess.run([sys.executable, str(SCRIPT), '--baseline', str(a), '--candidate', str(b),
                               '--output', str(output), '--pairs', '3', '--iterations', '10', '--samples', '3'],
                              capture_output=True, text=True, cwd=SCRIPT.parent.parent)

    def test_exact_paired_delta_order_and_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            a = self.executable(root, 'baseline', 100)
            b = self.executable(root, 'candidate', 80)
            result = self.run_report(a, b, root / 'report')
            self.assertEqual(result.returncode, 0, result.stderr)
            with (root / 'report/summary.csv').open() as file:
                row = next(csv.DictReader(file))
            self.assertAlmostEqual(float(row['paired_p50_delta_pct']), -20.0)
            self.assertAlmostEqual(float(row['paired_p95_delta_pct']), -20.0)
            with (root / 'report/raw.csv').open() as file:
                rows = list(csv.DictReader(file))
            self.assertEqual([r['version'] for r in rows], ['baseline', 'candidate', 'candidate', 'baseline', 'baseline', 'candidate'])
            manifest = json.loads((root / 'report/manifest.json').read_text())
            self.assertNotEqual(manifest['executables']['baseline']['sha256'], manifest['executables']['candidate']['sha256'])

    def test_different_cases_do_not_form_a_pair(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = self.run_report(self.executable(root, 'a', 100), self.executable(root, 'b', 80, case='other'), root / 'report')
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((root / 'report/summary.csv').exists())

    def test_failed_process_does_not_become_a_speedup(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = self.run_report(self.executable(root, 'a', 100), self.executable(root, 'b', 80, fail=True), root / 'report')
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((root / 'report/summary.csv').exists())


if __name__ == '__main__':
    unittest.main()
