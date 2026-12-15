#!/usr/bin/env python3
"""Audit hand-embedded scheduler RUN bytes against reviewed x86 assembly.

Requires GNU as/objcopy only for this optional test, never at build/runtime.
"""
from pathlib import Path
import re, subprocess, tempfile
root=Path(__file__).resolve().parents[2]
source=root/'runtime/host/scheduler_run_x86.s'
rust=(root/'src/async_scheduler_x86.rs').read_text()
match=re.search(r'const RUN: &\[u8\] = &\[(.*?)\];',rust,re.S)
assert match
embedded=bytes(int(n,0) for n in re.findall(r'0x[0-9a-fA-F]+|\b\d+\b',match.group(1)))
with tempfile.TemporaryDirectory(prefix='golda-sched-run-') as d:
    obj=Path(d)/'run.o';binary=Path(d)/'run.bin'
    subprocess.run(['as','--64',str(source),'-o',str(obj)],check=True)
    subprocess.run(['objcopy','-O','binary','-j','.text',str(obj),str(binary)],check=True)
    assert embedded==binary.read_bytes(), 'scheduler RUN encoding does not match assembly'
print('scheduler RUN encoding current')
