#!/usr/bin/env python3
"""Compare first-fit allocation with an independent per-word occupancy model.

python3 tests/allocator_freelist_model.py /path/to/golda
"""
import os, random, subprocess, sys, tempfile
from pathlib import Path

compiler=str(Path(sys.argv[1]).resolve(strict=True))
rng=random.Random(123721)
for case in range(20):
    capacity,slots=16,6
    occupied=[False]*capacity
    generations=[0]*slots
    live={}
    seq=['fn main()->int{',f'let mut s:[int;{2+4*slots}]=[0;{2+4*slots}]',f'let mut data:[int;{capacity}]=[0;{capacity}]',f'assert(std.heap.freelist_init(&mut s,{capacity},{slots})==0)']
    for step in range(32):
        if not live or rng.randrange(3):
            n=rng.randint(1,7)
            free_slots=[i for i in range(slots) if i not in live]
            start=next((i for i in range(capacity-n+1) if not any(occupied[i:i+n])),None)
            if start is None or not free_slots:
                seq.append(f'assert(std.heap.freelist_alloc(&mut s,black_box({n}))==-12)')
            else:
                slot=free_slots[0];generations[slot]+=1
                ticket=generations[slot]*slots+slot
                live[slot]=(ticket,start,n)
                occupied[start:start+n]=[True]*n
                seq.extend([f'assert(std.heap.freelist_alloc(&mut s,black_box({n}))=={ticket})',f'assert(s[{2+slot*4}]=={start})',f'assert(std.heap.freelist_write(&s,&mut data,{ticket},0,{ticket})==0)'])
        else:
            slot=rng.choice(list(live))
            ticket,start,n=live.pop(slot)
            occupied[start:start+n]=[False]*n
            seq.extend([f'assert(std.heap.freelist_free(&mut s,{ticket})==0)',f'assert(std.heap.freelist_read_or(&s,&data,{ticket},0,-1)==-1)'])
        for ticket,_,_ in live.values():
            seq.append(f'assert(std.heap.freelist_read_or(&s,&data,{ticket},0,-1)=={ticket})')
    seq.append('return 0}')
    with tempfile.NamedTemporaryFile('w',suffix='.gld',delete=False) as f:
        f.write('\n'.join(seq));name=f.name
    try:
        for tier in (0,3):
            p=subprocess.run([compiler,'run',f'-O{tier}',name],capture_output=True,text=True,timeout=60)
            if p.returncode: raise RuntimeError(f'case {case} O{tier}: {p.stderr}')
    finally: os.unlink(name)
print('20 deterministic first-fit occupancy-model traces x O0/O3 passed')
