#!/usr/bin/env python3
"""Deterministic independent occupancy model of region reset and free words."""
import random, subprocess, sys, tempfile
from pathlib import Path
compiler=str(Path(sys.argv[1]).resolve(strict=True))
rng=random.Random(119903)
for policy,capacity,length in [('fixed',4,19),('buddy',8,40),('arena',8,28),('freelist',8,27)]:
    for case in range(6):
        words=[rng.choice([1,2]) for _ in range(3)]
        if policy=='fixed': words=[2,2,2]
        occupied=sum(words)
        assert occupied<=8
        ctor={'fixed':'std.mem.fixed_pool_allocator(2)','buddy':'std.mem.buddy_pool_allocator()',
              'arena':'std.mem.arena_allocator()','freelist':'std.mem.freelist_allocator()'}[policy]
        lines=['fn main()->int {',f'let a={ctor}',f'let mut s:[int;{length}]=[0;{length}]',
               f'assert(std.mem.region_init(a,&mut s,{capacity})==0)',
               'assert(std.mem.region_capacity(a,&s)==8)']
        total=0
        for i,n in enumerate(words):
            total+=n
            lines += [f'let x{i}=std.mem.region_alloc(a,&mut s,{n})',f'assert(x{i}>=0)',
                      f'assert(std.mem.region_free_words(a,&s)=={8-total})',
                      f'assert(std.mem.region_write(a,&mut s,x{i},0,{i+10})==0)']
        lines += ['assert(std.mem.region_reset(a,&mut s)==0)',
                  'assert(std.mem.region_free_words(a,&s)==8)']
        for i in range(3): lines.append(f'assert(std.mem.region_size(a,&s,x{i})==-1)')
        lines += ['let y=std.mem.region_alloc(a,&mut s,2)',
                  'assert(y>=0 and y!=x0 and y!=x1 and y!=x2)',
                  'assert(std.mem.region_free(a,&mut s,y)==0)',
                  'return 0','}']
        with tempfile.TemporaryDirectory(prefix='golda-reset-model-') as temp:
            source=Path(temp)/'case.gld';source.write_text('\n'.join(lines))
            for tier in (0,3):
                result=subprocess.run([compiler,'run',f'-O{tier}',str(source)],capture_output=True,text=True,timeout=90)
                if result.returncode:raise RuntimeError(f'{policy} {case} O{tier}: {result.stdout}\n{result.stderr}\n{source.read_text()}')
print('24 deterministic region reset occupancy cases x O0/O3 passed')
