#!/usr/bin/env python3
"""Check first-fit resize against an independent word occupancy model.

Run: python3 tests/allocator_resize_model.py /path/to/golda
"""
import random
import subprocess
import sys
import tempfile
from pathlib import Path

compiler = str(Path(sys.argv[1]).resolve(strict=True))
rng = random.Random(905134)
for case in range(16):
    capacity, slots = 12, 4
    old_size = rng.randrange(1, 5)
    blocker_size = rng.randrange(1, 4)
    new_size = rng.randrange(old_size + 1, 15)
    has_blocker = bool(case % 2)
    occupied = [False] * capacity
    occupied[:old_size] = [True] * old_size
    if has_blocker:
        occupied[old_size:old_size + blocker_size] = [True] * blocker_size
    can_grow = (new_size <= capacity and
                not any(occupied[old_size:new_size]))
    free_slot = 2 if has_blocker else 1
    moved = None
    if not can_grow and new_size <= capacity:
        moved = next((start for start in range(capacity - new_size + 1)
                      if not any(occupied[start:start + new_size])), None)
    result = 4 if can_grow else (4 + free_slot if moved is not None else -12)
    lines = [
        'fn main()->int {',
        f'let mut s:[int;{3 + slots * 4 + capacity}]=[0;{3 + slots * 4 + capacity}]',
        'let a=std.mem.freelist_allocator()',
        f'assert(std.mem.region_init(a,&mut s,{capacity})==0)',
        f'let t=std.mem.region_alloc(a,&mut s,{old_size})',
        'assert(t==4)',
        'assert(std.mem.region_write(a,&mut s,t,0,73)==0)',
    ]
    if has_blocker:
        lines += [f'let b=std.mem.region_alloc(a,&mut s,{blocker_size})',
                  'assert(b==5)',
                  'assert(std.mem.region_write(a,&mut s,b,0,99)==0)']
    lines += [f'let r=std.mem.region_resize(a,&mut s,t,black_box({new_size}))',
              f'assert(r=={result})']
    current = 't' if result < 0 else 'r'
    lines += [f'assert(std.mem.region_read_or(a,&s,{current},0,-1)==73)',
              f'assert(std.mem.region_size(a,&s,{current})=={old_size if result < 0 else new_size})']
    if has_blocker:
        lines += ['assert(std.mem.region_read_or(a,&s,b,0,-1)==99)',
                  'assert(std.mem.region_free(a,&mut s,b)==0)']
    lines += [f'assert(std.mem.region_free(a,&mut s,{current})==0)', 'return 0', '}']
    with tempfile.TemporaryDirectory(prefix='golda-resize-model-') as directory:
        source = Path(directory) / 'test.gld'
        source.write_text('\n'.join(lines))
        for tier in (0, 3):
            process = subprocess.run([compiler, 'run', f'-O{tier}', str(source)],
                                     capture_output=True, text=True, timeout=90)
            if process.returncode:
                raise RuntimeError(f'case={case} O{tier} result={result}: '
                                   f'{process.stdout}\n{process.stderr}\n{source.read_text()}')
print('16 deterministic first-fit resize occupancy-model cases x O0/O3 passed')
