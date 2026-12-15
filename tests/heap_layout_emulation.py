#!/usr/bin/env python3
"""Check pure heap-layout code on bare-metal and Windows x86 instruction emulators.

Requires unicorn: PYTHONPATH=/path/to/unicorn python3 tests/heap_layout_emulation.py /path/to/golda
This is not a hardware boot or a real Windows test.
"""
import subprocess
import sys
import tempfile
from pathlib import Path
from optimizer_baremetal_emulation import run_baremetal, run_windows_emulated

compiler=Path(sys.argv[1]).resolve()
source=Path(__file__).with_name('heap_layout.gld').resolve()
with tempfile.TemporaryDirectory() as tmp:
    for target, runner in [('baremetal',run_baremetal),('windows-x86_64',run_windows_emulated)]:
        for tier in range(4):
            out=Path(tmp)/f'{target}-{tier}'
            subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target',target,'-o',str(out)],check=True,capture_output=True,timeout=60)
            result=runner(out.read_bytes())
            if result != (0,b''):
                raise AssertionError(f'{target} O{tier}: {result!r}')
            print(f'{target} O{tier}: ok')
