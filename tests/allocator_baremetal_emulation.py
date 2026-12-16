#!/usr/bin/env python3
"""Execute the word-offset arena on emulated x86; not a physical boot or Windows.

PYTHONPATH=/path/to/unicorn python3 tests/allocator_baremetal_emulation.py /path/to/golda
"""
import subprocess
import sys
import tempfile
from pathlib import Path
from optimizer_baremetal_emulation import run_baremetal, run_windows_emulated

compiler=Path(sys.argv[1]).resolve(strict=True)
sources=[Path(__file__).with_name(name).resolve() for name in ('word_arena.gld','word_pool.gld','ticket_pool.gld','buddy_pool.gld','allocator_pool_dispatch.gld','ticket_arena.gld','allocator_region.gld','freelist.gld','allocator_resize.gld','buddy_resize.gld','allocator_reset.gld','allocator_zeroed.gld','allocator_clear.gld')]
with tempfile.TemporaryDirectory(prefix='golda-arena-') as temp:
    for source in sources:
        for target,run in [('baremetal',run_baremetal),('windows-x86_64',run_windows_emulated)]:
            for tier in range(4):
                out=Path(temp)/f'{source.stem}-{target}-{tier}'
                subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target',target,'-o',str(out)],check=True,capture_output=True,timeout=60)
                result=run(out.read_bytes())
                if result!=(0,b''): raise AssertionError(f'{source.name} {target} O{tier}: {result!r}')
                print(f'{source.name} {target} O{tier}: ok')
