#!/usr/bin/env python3
"""Independent tree/word model for buddy resize, run with /path/to/golda."""
import random, subprocess, sys, tempfile
from pathlib import Path

compiler=str(Path(sys.argv[1]).resolve(strict=True))
rng=random.Random(903137)
N=8

def span(node):
    width=1
    while node>=width*2-1: width*=2
    size=N//width
    return (node-(width-1))*size,size

def accessible(flags,node):
    while node:
        node=(node-1)//2
        if flags[node]!=1: return False
    return True

def allocate(flags,gens,n):
    size=1
    while size<n: size*=2
    candidate=size
    while candidate<=N:
        width=N//candidate
        for node in range(width-1,width*2-1):
            if flags[node]==0 and accessible(flags,node):
                current=node;remaining=candidate
                while remaining>size:
                    flags[current]=1;current=current*2+1;remaining//=2
                flags[current]=2;gens[current]+=1
                return gens[current]*15+current
        candidate*=2
    return -12

def free(flags,ticket):
    node=ticket%15;flags[node]=0
    while node:
        parent=(node-1)//2;left=parent*2+1
        if flags[parent]!=1 or flags[left]!=0 or flags[left+1]!=0: break
        flags[parent]=0;node=parent

def resize(flags,gens,ticket,n):
    node=ticket%15;start,old=span(node)
    if n<=old:return ticket
    goal=1
    while goal<n:goal*=2
    if goal<=N and start%goal==0:
        used=[]
        for i,f in enumerate(flags):
            if f==2 and i!=node:
                begin,size=span(i);used.extend(range(begin,begin+size))
        if not any(start<=i<start+goal for i in used):
            cur=node
            while span(cur)[1]<goal:
                flags[cur]=0;cur=(cur-1)//2
            flags[cur]=2;gens[cur]+=1
            return gens[cur]*15+cur
    new=allocate(flags,gens,n) if n<=N else -12
    if new>=0: free(flags,ticket)
    return new

for case in range(16):
    flags=[0]*15;gens=[0]*15
    lines=['fn main()->int {','let a=std.mem.buddy_pool_allocator()',
           'let mut s:[int;40]=[0;40]',
           'assert(std.mem.region_init(a,&mut s,8)==0)']
    live=[]
    for index in range(4):
        ticket=allocate(flags,gens,2);live.append(ticket)
        lines += [f'let t{index}=std.mem.region_alloc(a,&mut s,2)',
                  f'assert(t{index}=={ticket})',
                  f'assert(std.mem.region_write(a,&mut s,t{index},0,{100+index})==0)']
    chosen=case%4
    for index in range(4):
        if index!=chosen and (case>>index)&1:
            free(flags,live[index]);live[index]=None
            lines.append(f'assert(std.mem.region_free(a,&mut s,t{index})==0)')
    target=rng.choice([3,4,5,8,9])
    result=resize(flags,gens,live[chosen],target)
    lines += [f'let r=std.mem.region_resize(a,&mut s,t{chosen},black_box({target}))',
              f'assert(r=={result})']
    current=f't{chosen}' if result<0 else 'r'
    lines += [f'assert(std.mem.region_read_or(a,&s,{current},0,-1)=={100+chosen})']
    if result>=0:live[chosen]=result
    for index,ticket in enumerate(live):
        if ticket is not None:
            ref=current if index==chosen else f't{index}'
            lines += [f'assert(std.mem.region_read_or(a,&s,{ref},0,-1)=={100+index})',
                      f'assert(std.mem.region_free(a,&mut s,{ref})==0)']
    lines+=['return 0','}']
    with tempfile.TemporaryDirectory(prefix='golda-buddy-resize-model-') as temp:
        source=Path(temp)/'test.gld';source.write_text('\n'.join(lines))
        for tier in (0,3):
            p=subprocess.run([compiler,'run',f'-O{tier}',str(source)],capture_output=True,text=True,timeout=90)
            if p.returncode: raise RuntimeError(f'case={case} O{tier}: {p.stdout}\n{p.stderr}\n{source.read_text()}')
print('16 deterministic buddy resize tree/occupancy cases x O0/O3 passed')
