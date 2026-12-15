#!/usr/bin/env python3
"""Deterministic buddy allocator differential test against interval free lists.

python3 tests/allocator_buddy_model.py /path/to/golda
Independent oracle models disjoint free intervals and generations, not tree flags.
"""
import os, random, subprocess, sys, tempfile
from pathlib import Path

compiler=str(Path(sys.argv[1]).resolve(strict=True))
rng=random.Random(51431)
for case in range(18):
    cap=8 if case%2==0 else 16
    nodes=2*cap-1
    free=[(0,cap)]
    generations=[0]*nodes
    live={}
    seq=['fn main()->int{',f'let mut s:[int;{4*cap-1}]=[0;{4*cap-1}]',f'let mut data:[int;{cap}]=[0;{cap}]',f'assert(std.heap.buddy_pool_init(&mut s,{cap})==0)']
    for step in range(36):
        if not live or rng.randrange(3):
            requested=rng.randint(1,cap//2+1)
            rounded=1 << (requested-1).bit_length()
            options=sorted((size,start) for start,size in free if size>=rounded)
            if not options:
                seq.append(f'assert(std.heap.buddy_pool_alloc(&mut s,black_box({requested}))==-12)')
            else:
                size,start=options[0];free.remove((start,size))
                while size>rounded:
                    size//=2
                    free.append((start+size,size))
                node=cap//size-1+start//size
                generations[node]+=1
                ticket=generations[node]*nodes+node
                live[ticket]=(start,size)
                seq.extend([f'assert(std.heap.buddy_pool_alloc(&mut s,black_box({requested}))=={ticket})',f'assert(std.heap.buddy_pool_write(&s,&mut data,{ticket},0,{ticket})==0)'])
        else:
            ticket=rng.choice(list(live))
            start,size=live.pop(ticket)
            seq.extend([f'assert(std.heap.buddy_pool_free(&mut s,{ticket})==0)',f'assert(std.heap.buddy_pool_read_or(&s,&data,{ticket},0,-1)==-1)'])
            while size<cap:
                other=(start^size,size)
                if other not in free: break
                free.remove(other);start=min(start,other[0]);size*=2
            free.append((start,size))
        for ticket in live:
            seq.append(f'assert(std.heap.buddy_pool_read_or(&s,&data,{ticket},0,-1)=={ticket})')
        # Oracle also checks its own model, not implementation metadata.
        covered=[]
        for start,size in free+list(live.values()): covered.extend(range(start,start+size))
        assert sorted(covered)==list(range(cap))
    seq.append('return 0}')
    with tempfile.NamedTemporaryFile('w',suffix='.gld',delete=False) as f:
        f.write('\n'.join(seq));name=f.name
    try:
        for tier in (0,3):
            p=subprocess.run([compiler,'run',f'-O{tier}',name],capture_output=True,text=True,timeout=60)
            if p.returncode: raise RuntimeError(f'case {case} O{tier}: {p.stderr}')
    finally:
        os.unlink(name)
print('18 deterministic buddy interval-model traces x O0/O3 passed')
