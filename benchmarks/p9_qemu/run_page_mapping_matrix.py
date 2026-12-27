#!/usr/bin/env python3
"""P9 execution matrix: page_mapping.gld on linux-aarch64 and linux-riscv64, O0..O3.

Builds each combination with the golda binary and runs the standalone ELF in the
Unicorn harness (unicorn_linux_svc.py, same directory). Every run must exit 0 with
no fault and no unsupported syscall. Exit 102 is the runtime helper's bad-status
trap, which is what this matrix guards against.

Evidence level: EMULATION (Unicorn), not QEMU and not real hardware.

Usage: run_page_mapping_matrix.py [path/to/golda]
  default golda binary: $GOLDA, else ./target/release/golda
Needs: pip install unicorn (2.x).  Exit status: 0 if all 8 runs pass, else 1.
"""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCE = HERE / "page_mapping.gld"
HARNESS = HERE / "unicorn_linux_svc.py"
TARGETS = [("linux-aarch64", "aarch64"), ("linux-riscv64", "riscv64")]
TIERS = ["O0", "O1", "O2", "O3"]


def main(argv):
    golda = argv[1] if len(argv) > 1 else os.environ.get("GOLDA", "./target/release/golda")
    failures = 0
    with tempfile.TemporaryDirectory() as tmp:
        for target, arch in TARGETS:
            for tier in TIERS:
                out = Path(tmp) / f"page_mapping_{arch}_{tier}.elf"
                build = subprocess.run(
                    [golda, "build", f"-{tier}", "--target", target, str(SOURCE), "-o", str(out)],
                    capture_output=True, text=True,
                )
                if build.returncode != 0:
                    print(f"{target} {tier}: BUILD FAILED rc={build.returncode}\n{build.stderr}")
                    failures += 1
                    continue
                run = subprocess.run(
                    [sys.executable, str(HARNESS), arch, str(out)],
                    capture_output=True, text=True, timeout=600,
                )
                summary = [l for l in run.stdout.splitlines() if l.startswith("SYSCALLS=")]
                ok = run.returncode == 0 and "EXIT=0 FAULT=None" in run.stdout
                print(f"{target} {tier}: {'PASS' if ok else 'FAIL'} {summary[0] if summary else run.stdout[-200:]}")
                if not ok:
                    failures += 1
    total = len(TARGETS) * len(TIERS)
    print(f"TOTAL cases={total} fails={failures}")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
