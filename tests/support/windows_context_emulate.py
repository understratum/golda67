"""Temporary B0 PE/Win64 argv/environment CPU shim, NOT native Windows evidence.
Requires Unicorn 2.1.4. No production dependency. Explicit failure schedule,
strict Unicode oracle, high HANDLEs, ABI poisoning, resource/side-effect checks.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys
from unicorn import Uc, UC_ARCH_X86, UC_MODE_64, UC_HOOK_CODE, UC_HOOK_INSN
from unicorn.x86_const import *


def run(image, expected, extra_args=None):
    uc = Uc(UC_ARCH_X86, UC_MODE_64)
    u16 = lambda p: struct.unpack_from('<H', image, p)[0]
    u32 = lambda p: struct.unpack_from('<I', image, p)[0]
    u64 = lambda p: struct.unpack_from('<Q', image, p)[0]
    pe = u32(0x3c)
    assert image[:2] == b'MZ' and image[pe:pe+4] == b'PE\0\0'
    assert u16(pe+4) == 0x8664 and u16(pe+24) == 0x20b
    opt = pe+24
    base, size = u64(opt+24), u32(opt+56)
    assert base % 4096 == 0 and 0 < size < 512*1024*1024
    uc.mem_map(base, (size+4095) & ~4095)
    uc.mem_write(base, image[:u32(opt+60)])
    for i in range(u16(pe+6)):
        at = opt+u16(pe+20)+i*40
        vs, va, raw_size, raw_at = (u32(at+n) for n in (8,12,16,20))
        assert va+max(vs,raw_size) <= size and raw_at+raw_size <= len(image)
        uc.mem_write(base+va, image[raw_at:raw_at+raw_size])
    stack = 0x2000000000
    uc.mem_map(stack, 4*1024*1024)
    uc.reg_write(UC_X86_REG_RSP, stack+4*1024*1024-8)
    api = 0x7000000000
    uc.mem_map(api, 4096)
    uc.mem_write(api, b'\xc3'*4096)
    read32 = lambda p: struct.unpack('<I', uc.mem_read(p,4))[0]
    read64 = lambda p: struct.unpack('<Q', uc.mem_read(p,8))[0]
    def string(p):
        out = bytearray()
        for _ in range(256):
            ch = uc.mem_read(p,1)[0]
            if ch == 0: return out.decode('ascii')
            out.append(ch); p += 1
        raise AssertionError('unterminated import')
    desc = base+u32(opt+120)
    assert string(base+read32(desc+12)) == 'KERNEL32.dll'
    ilt, iat = base+read32(desc), base+read32(desc+16)
    hooks = {}
    index = 0
    while read64(ilt+index*8):
        name = string(base+read64(ilt+index*8)+2)
        hooks[api+index*16] = name
        uc.mem_write(iat+index*8, struct.pack('<Q', api+index*16))
        index += 1
        assert index <= 32
    assert {'VirtualAlloc','VirtualFree','ExitProcess'} <= set(hooks.values())
    import subprocess
    case = expected['case']
    args = ['probe space.exe','','space value','quote"inside',r'back\slash','ключ 😀']
    if extra_args is not None: args = [args[0],*extra_args]
    command = subprocess.list2cmdline(args)
    entries = ['GOLDA_CASE=значение 😀','EMPTY=','EQUALS=one=two']
    if case == 'empty': command = '';entries = []
    if case == 'grammar':
        command = ' \tprobe "" "a b" ab" c"d "quote""here" a'+'\\'*3+'"b a\\b "unclosed value'
    if case == 'environment': entries = ['=C:=C:\\cwd','A=first','A=second','a=lower','EMPTY=','NOEQUALS','ключ=😀']
    if case in ('arg_invalid_utf16','arg_cleanup_fatal'): command = 'ok \ud800'
    if case in ('env_invalid_utf16','env_cleanup_fatal'): entries = ['OK=first','BAD=\udfff']
    if case == 'arg_too_large': command = 'x'*32767
    if case == 'env_too_large': entries = ['X='+'x'*1048576]
    if case == 'env_too_many': entries = ['X=']*65537
    if case == 'large_environment': entries = ['LONG='+'Z'*70000]
    if case == 'large_arguments': command = 'probe '+'x '*11999+'x'
    command_bytes = command.encode('utf-16-le',errors='surrogatepass')+b'\0\0'
    block_bytes = ('\0'.join(entries)+'\0\0').encode('utf-16-le',errors='surrogatepass')
    cmdptr,envptr = 0x4000000000,0x4100000000
    uc.mem_map(cmdptr,(len(command_bytes)+4095)&~4095);uc.mem_write(cmdptr,command_bytes)
    uc.mem_map(envptr,(len(block_bytes)+4095)&~4095);uc.mem_write(envptr,block_bytes)
    allocations = {}
    next_address = 0x3000000000
    stats = dict(allocations=0,frees=0,api_calls=0,conversions=0,env_gets=0,env_frees=0,command_gets=0,syscalls=0,faults=0)
    streams = {1:bytearray(),2:bytearray()}
    exit_code,last_error,env_live = None,0,False
    def syscall(uc,data):
        stats['syscalls'] += 1
        raise AssertionError('Linux syscall in Windows PE')
    uc.hook_add(UC_HOOK_INSN,syscall,None,1,0,UC_X86_INS_SYSCALL)
    def fail(error):
        nonlocal last_error
        last_error = error;stats['faults'] += 1;return 0
    def code(uc,address,length,data):
        nonlocal next_address,exit_code,last_error,env_live
        if address not in hooks: return
        name = hooks[address];rsp = uc.reg_read(UC_X86_REG_RSP)
        assert rsp%16 == 8,(name,'Win64 alignment')
        rcx,rdx,r8,r9 = (uc.reg_read(r) for r in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9))
        stats['api_calls'] += 1;result = 0
        if name == 'GetCommandLineW':
            stats['command_gets'] += 1
            result = fail(999) if case == 'arg_source_failed' else cmdptr
        elif name == 'GetEnvironmentStringsW':
            stats['env_gets'] += 1;assert not env_live
            if case == 'env_source_failed': result = fail(8)
            else: result = envptr;env_live = True
        elif name == 'FreeEnvironmentStringsW':
            assert env_live and rcx == envptr
            if case == 'env_free_fatal': result = fail(87)
            else: env_live = False;stats['env_frees'] += 1;result = 1
        elif name == 'VirtualAlloc':
            assert rcx == 0 and rdx in (1048576,8388608) and r8 == 0x3000 and r9 == 4
            if case in ('arg_oom','env_oom'): result = fail(8)
            else:
                result = next_address;next_address += rdx+4096
                uc.mem_map(result,rdx);allocations[result] = rdx;stats['allocations'] += 1
        elif name == 'VirtualFree':
            assert rcx in allocations and rdx == 0 and r8 == 0x8000
            if case in ('arg_cleanup_fatal','env_cleanup_fatal'): result = fail(87)
            else: uc.mem_unmap(rcx,allocations.pop(rcx));stats['frees'] += 1;result = 1
        elif name == 'WideCharToMultiByte':
            assert rcx == 65001 and rdx == 0x80 and r9 > 0
            dest,capacity,default,used = (read64(rsp+n) for n in (40,48,56,64))
            assert default == used == 0 and capacity == r9*3+1
            assert any(p <= dest and dest+capacity <= p+n for p,n in allocations.items())
            if case == 'convert_failed': result = fail(87)
            elif case == 'overreported': result = capacity;stats['faults'] += 1
            else:
                try: converted = bytes(uc.mem_read(r8,r9*2)).decode('utf-16-le',errors='strict').encode('utf-8')
                except UnicodeError: result = fail(1113)
                else:
                    assert len(converted) < capacity
                    uc.mem_write(dest,converted);result = len(converted);stats['conversions'] += 1
        elif name == 'GetLastError': result = last_error
        elif name == 'GetStdHandle': result = {0xfffffff5:1,0xfffffff4:2}[rcx&0xffffffff]
        elif name == 'WriteFile':
            assert rcx in streams and read64(rsp+40) == 0
            streams[rcx].extend(uc.mem_read(rdx,r8));uc.mem_write(r9,struct.pack('<I',r8));result = 1
        elif name == 'ExitProcess': exit_code = rcx&0xffffffff;uc.emu_stop();return
        else: raise AssertionError('unexpected API '+name)
        uc.mem_write(rsp+8,b'\xa5'*32)
        for reg in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9,UC_X86_REG_R10,UC_X86_REG_R11): uc.reg_write(reg,0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0,UC_X86_REG_XMM1,UC_X86_REG_XMM2,UC_X86_REG_XMM3,UC_X86_REG_XMM4,UC_X86_REG_XMM5): uc.reg_write(reg,0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX,result)
    uc.hook_add(UC_HOOK_CODE,code)
    uc.emu_start(base+u32(opt+16),0,count=60000000)
    assert exit_code == expected['exit'],(expected['name'],exit_code,bytes(streams[2]))
    stdout = b'windows context probe ok\n' if case == 'success' else (''.join(arg+'\n' for arg in args[1:])).encode('utf-8') if case == 'enumerate' else b''
    assert bytes(streams[1]) == stdout,(case,'stdout',bytes(streams[1]),stdout)
    assert not streams[2],case
    if exit_code == 0: assert not env_live,(case,'environment buffer leak')
    # Successful snapshots intentionally remain immutable to process exit.
    wanted = 0 if case == 'negative' or any(part in case for part in ('invalid','oom','failed','too_','overreported')) else 2 if case in ('success','empty','enumerate') else 1
    if exit_code == 0:
        assert len(allocations) == wanted,(case,'snapshot accounting',allocations,wanted)
        assert stats['command_gets'] <= 1 and stats['env_gets'] <= 1,(case,'initialization retried')
        assert stats['env_gets'] == stats['env_frees'] or case == 'env_source_failed'
    if case == 'negative': assert stats['api_calls'] == 1 # ExitProcess only
    stats.update(exit=exit_code,remaining_snapshots=len(allocations),remaining_environment_buffer=env_live)
    return stats


def main():
    import random
    directory = Path(sys.argv[1] if len(sys.argv)>1 else 'tmp_bench/windows_context/images')
    manifest = json.loads((directory/'manifest.json').read_text())
    assert manifest['schema'] == 'golda.windows-context.images.v1' and len(manifest['records']) == 176
    records = []
    for expected in manifest['records']:
        assert Path(expected['file']).name == expected['file']
        path = directory/expected['file'];record = dict(expected,sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats'] = run(path.read_bytes(),expected);record['passed'] = True;records.append(record)
        print('PASS',expected['name'],record['stats'],flush=True)
    rng = random.Random(0x61726776)
    vectors = [[ ''.join(rng.choice('ab \\"\tключ😀') for _ in range(rng.randrange(0,25))) for _ in range(5)] for _ in range(64)]
    # Independent CPython MSVC quoting encoder vs assembly decoder; exact bytes,
    # not error/error agreement. Uniform argv[0] rule tested by explicit fixture.
    for name in ['enumerate-O0-normal','enumerate-O3-diagnostic']:
        expected = next(r for r in manifest['records'] if r['name']==name)
        image = (directory/expected['file']).read_bytes()
        for vector in vectors: run(image,expected,vector)
    receipt = dict(schema='golda.windows-context.emulation.v1',native_windows=False,
        coverage='x86 CPU + instrumented Win64 shims, NOT actual Windows',
        record_native_field='eligibility only; no native execution',
        manifest_sha256=hashlib.sha256((directory/'manifest.json').read_bytes()).hexdigest(),
        records=records,quoting_vectors=64,quoting_executions=128,passed=True)
    (directory.parent/'emulation.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('TOTAL',len(records),'PE + 128 independent quoting executions PASS; native Windows pending',flush=True)

if __name__ == '__main__': main()
