#!/usr/bin/env python3
"""Compare arena operations to a deterministic independent bump/stack model.

python3 tests/allocator_arena_model.py /path/to/golda
"""
import random,subprocess,tempfile,os,sys
from pathlib import Path
compiler=str(Path(sys.argv[1]).resolve(strict=True))
r=random.Random(82671)
for case in range(12):
    lines=['fn main()->int {','let mut s:[int;19]=[0;19]','let mut data:[int;32]=[0;32]','assert(std.heap.ticket_arena_init(&mut s,32,4)==0)']
    cursor=0; gen=[0]*4; live={}; stack=[]
    for step in range(22):
        action=r.choice(['alloc','alloc','alloc','pop','reset'])
        if action=='alloc':
            size=r.randint(1,8); align=r.choice([1,2,4,8]); start=((cursor+align-1)//align)*align
            slots=[x for x in range(4) if x not in live]
            if start+size>32 or not slots:
                lines.append(f'assert(std.heap.ticket_arena_alloc(&mut s,black_box({size}),black_box({align})) == -12)')
            else:
                slot=slots[0]; gen[slot]+=1; ticket=gen[slot]*4+slot; cursor=start+size; live[slot]=(ticket,start,size);stack.append(slot)
                lines.extend([f'assert(std.heap.ticket_arena_alloc(&mut s,black_box({size}),black_box({align})) == {ticket})',f'assert(std.heap.ticket_arena_write(&s,&mut data,{ticket},0,{ticket}) == 0)'])
        elif action=='pop' and stack:
            slot=r.choice(stack); ticket=live[slot][0]
            if slot!=stack[-1]: lines.append(f'assert(std.heap.ticket_arena_pop(&mut s,{ticket}) == -16)')
            else:
                stack.pop();del live[slot];cursor=max((o+n for _,o,n in live.values()),default=0)
                lines.extend([f'assert(std.heap.ticket_arena_pop(&mut s,{ticket}) == 0)',f'assert(std.heap.ticket_arena_read_or(&s,&data,{ticket},0,-1) == -1)'])
        elif action=='reset':
            lines.append('assert(std.heap.ticket_arena_reset(&mut s)==0)')
            if stack: lines.append(f'assert(std.heap.ticket_arena_read_or(&s,&data,{live[stack[-1]][0]},0,-1)==-1)')
            cursor=0;live={};stack=[]
        lines.append(f'assert(s[1]=={cursor})')
        for ticket,_,_ in live.values(): lines.append(f'assert(std.heap.ticket_arena_read_or(&s,&data,{ticket},0,-1)=={ticket})')
    lines.append('return 0}')
    with tempfile.NamedTemporaryFile('w',suffix='.gld',delete=False) as f: f.write('\n'.join(lines)); name=f.name
    try:
        for tier in (0,3):
            p=subprocess.run([compiler,'run',f'-O{tier}',name],capture_output=True,text=True,timeout=60)
            if p.returncode: raise RuntimeError(f'case {case} O{tier}: {p.stderr}')
    finally: os.unlink(name)
print('12 deterministic model traces x O0/O3 passed')
