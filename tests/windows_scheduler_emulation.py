#!/usr/bin/env python3
"""Execute Windows scheduler and serial parallel fallback on Unicorn x86.

PYTHONPATH=/path/to/unicorn python3 tests/windows_scheduler_emulation.py /path/to/golda
This mocks Win32 waits; it is not a real Windows test.
"""
import subprocess, sys, tempfile
from pathlib import Path
from optimizer_baremetal_emulation import run_windows_emulated, run_baremetal

compiler=Path(sys.argv[1]).resolve(strict=True)
poll='''fn main()->int {
let a=std.io.io_future(0)
let b=std.io.io_future(1)
let invalid=std.io.io_future(-1)
let ready=std.sched.io_poll(10)
assert(ready==2)
assert(std.sched.poll(&a)==1 and std.sched.poll(&b)==1 and std.sched.poll(&invalid)==0)
std.sched.free(a)
std.sched.free(b)
std.sched.free(invalid)
return 0
}'''
timeout='''fn main()->int {
let a=std.io.io_future(0)
assert(std.sched.io_poll(2)==0)
assert(std.sched.poll(&a)==0)
std.sched.free(a)
return 0
}'''
compute='''fn main()->int {
let a=std.sched.spawn(3,11)
let cancelled=std.sched.cancel(a)
std.sched.free(cancelled)
let b=std.sched.spawn(black_box(3),22)
let d=std.sched.spawn(black_box(2),33)
let e=std.sched.spawn(black_box(1),44)
let io=std.io.io_future(0)
let n=std.sched.run()
assert(n==5)
assert(std.sched.poll(&io)==0)
assert(std.sched.select2(&b,&d)==0)
assert(std.sched.select3(&b,&d,&e)==0)
assert(std.sched.poll(&b)==1)
assert(std.sched.value(&b)==22)
std.sched.free(b)
std.sched.free(d)
std.sched.free(e)
std.sched.free(io)
let c=std.chan.create()
assert(std.chan.send(&c,99)==1)
assert(std.chan.receive(&c)==99)
let closed=std.chan.close(c)
std.chan.free(closed)
let numbers=[1,2,3,4]
let sum=par_reduce(0..len(numbers),0,+,i=>numbers[i])
assert(sum==10)
return 0
}'''
with tempfile.TemporaryDirectory(prefix='golda-win-sched-') as tmp:
    root=Path(tmp)
    for tier in range(4):
        for name,src in [('ready',poll),('timeout',timeout)]:
            source=root/(name+'.gld'); out=root/(name+'.exe');source.write_text(src)
            subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target','windows-x86_64','-o',str(out)],check=True,capture_output=True)
            counts={'wait':0,'scan':0}
            def wait(handle, ms):
                assert handle==1
                if ms: counts['wait']+=1
                else: counts['scan']+=1
                return 0 if name=='ready' and counts['wait']>=2 else 0x102
            assert run_windows_emulated(out.read_bytes(),wait)==(0,b'')
            assert counts['wait']==2 and counts['scan']>=3,counts
            print(f'{name} Windows O{tier}: ok')

    for tier in range(4):
        source=root/'compute.gld';source.write_text(compute)
        for target,run in [('windows-x86_64',run_windows_emulated),('baremetal',run_baremetal)]:
            out=root/(target+str(tier))
            subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target',target,'-o',str(out)],check=True,capture_output=True)
            assert run(out.read_bytes())==(0,b'')
            print(f'compute {target} O{tier}: ok')

    # The Win32 multi-wait API permits at most 64 unique handles. Here every
    # future aliases the same handle and there are more than 64; the driver
    # must still inspect all tasks instead of issuing an invalid multi-wait.
    many=['fn main()->int {']
    for i in range(70): many.append(f'let f{i}=std.io.io_future(0)')
    many.append('assert(std.sched.io_poll(0)==70)')
    for i in range(70): many.append(f'assert(std.sched.poll(&f{i})==1)\nstd.sched.free(f{i})')
    many.append('return 0}')
    source=root/'many.gld';source.write_text('\n'.join(many))
    for tier in range(4):
        out=root/f'many{tier}.exe'
        subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target','windows-x86_64','-o',str(out)],check=True,capture_output=True)
        count=[0]
        def ready(handle, ms):
            assert handle==1 and ms==0
            count[0]+=1
            return 0
        assert run_windows_emulated(out.read_bytes(),ready)==(0,b'')
        assert count[0]==70,count
        print(f'70 duplicate handles Windows O{tier}: ok')
    invalid='''fn main()->int {
let a=std.io.io_future(0)
assert(std.sched.io_poll(9999)==0)
assert(std.sched.poll(&a)==0)
std.sched.free(a)
return 0
}'''
    source=root/'invalid.gld';source.write_text(invalid)
    for tier in range(4):
        out=root/f'invalid{tier}.exe'
        subprocess.run([str(compiler),'build',f'-O{tier}',str(source),'--target','windows-x86_64','-o',str(out)],check=True,capture_output=True)
        count=[0]
        def failed(_handle, ms):
            assert ms==0
            count[0]+=1
            return 0xffffffff
        assert run_windows_emulated(out.read_bytes(),failed)==(0,b'')
        assert count[0]==1,count
        print(f'failed wait Windows O{tier}: ok')
