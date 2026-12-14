#!/usr/bin/env python3
"""Tests for the measurement harness; no Golda compiler is needed."""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import egraph_ab as bench


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux resource semantics")
class Measurements(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tool = bench.find_time()
        cls.divisor = bench.calibrate_rss(cls.tool)

    def test_output_exit_rss_and_calibration(self):
        command = [sys.executable, "-c", "import sys; x=bytearray(32*1024*1024); print('ok'); print('err',file=sys.stderr); sys.exit(7)"]
        elapsed, result = bench.timed(command, time_tool=self.tool, rss_divisor=self.divisor)
        self.assertGreater(elapsed, 0)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (7, b"ok\n", b"err\n"))
        self.assertGreater(result.max_rss_kib, 32 * 1024)
        self.assertLess(result.max_rss_kib, 200 * 1024)

    def test_timeout_kills_and_reaps(self):
        with self.assertRaises(subprocess.TimeoutExpired):
            bench.timed([sys.executable, "-c", "import time; time.sleep(10)"], .05, self.tool, self.divisor)

    def test_perf_ipc_parser_and_failure_are_checked(self):
        with tempfile.TemporaryDirectory() as temp:
            perf = Path(temp) / "perf"
            perf.write_text("#!/usr/bin/env python3\nimport pathlib, subprocess, sys\na=sys.argv\npathlib.Path(a[a.index('-o')+1]).write_text('200,,cycles,0,100.00\\n400,,instructions,0,100.00\\n')\nr=subprocess.run(a[a.index('--')+1:])\nsys.exit(r.returncode)\n")
            perf.chmod(0o755)
            ipc, output = bench.with_ipc(str(perf), ["/bin/echo", "hello"], self.tool, self.divisor)
            self.assertEqual(ipc, 2.0)
            self.assertEqual(output.stdout, b"hello\n")
            with self.assertRaises(RuntimeError):
                bench.with_ipc(str(perf), ["/bin/false"], self.tool, self.divisor)

    def test_cli_pairs_samples_and_rejects_output_mismatch(self):
        with tempfile.TemporaryDirectory() as temp:
            before, after = Path(temp) / "before", Path(temp) / "after"
            def compiler(path, message):
                path.write_text("#!/usr/bin/env python3\nimport pathlib, sys\np=pathlib.Path(sys.argv[sys.argv.index('-o')+1])\np.write_text(%r)\np.chmod(0o755)\n" % ("#!/bin/sh\necho " + message + "\n"))
                path.chmod(0o755)
            compiler(before, "same")
            compiler(after, "same")
            command = [sys.executable, str(Path(bench.__file__)), "--before", str(before), "--after", str(after), "--samples", "3", "--stress", "both"]
            result = subprocess.run(command, capture_output=True, check=True)
            data = json.loads(result.stdout)
            self.assertEqual(len(data["cases"]), 5)
            for case in data["cases"]:
                for kind in ("before", "after"):
                    self.assertEqual(len(case[kind]["samples"]["compile_ns"]), 3)
                    self.assertEqual(len(case[kind]["samples"]["compile_rss_kib"]), 3)
            compiler(after, "different")
            failed = subprocess.run(command, capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn(b"incorrect or inconsistent runtime result", failed.stderr)


if __name__ == "__main__":
    unittest.main()
