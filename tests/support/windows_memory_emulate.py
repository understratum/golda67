"""Temporary B0 x86/Win64 ABI test, NOT Windows execution or a runtime helper.
Requires unicorn==2.1.4. Map independently parsed PE images, hook the small
WinAPI subset, poison volatile registers/shadow space, track live mappings.
Run after cargo test --test windows_memory_tests. Native Windows gate is separate.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys
from unicorn import Uc, UC_ARCH_X86, UC_MODE_64, UC_HOOK_CODE, UC_HOOK_INSN
from unicorn.x86_const import *


def run(image, expected):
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
    allocations = {}
    next_address = 0x3000000000
    stats = dict(allocations=0, allocation_refusals=0, frees=0, api_calls=0,
                 max_live_bytes=0, syscalls=0)
    streams = {1: bytearray(), 2: bytearray()}
    exit_code = None
    def syscall(uc, data):
        stats['syscalls'] += 1
        raise AssertionError('Linux syscall in Windows image')
    uc.hook_add(UC_HOOK_INSN, syscall, None, 1, 0, UC_X86_INS_SYSCALL)
    def code(uc, address, length, data):
        nonlocal next_address, exit_code
        if address not in hooks: return
        name = hooks[address]
        rsp = uc.reg_read(UC_X86_REG_RSP)
        assert rsp % 16 == 8, (name, 'Win64 entry stack misaligned')
        rcx, rdx, r8, r9 = (uc.reg_read(r) for r in
                            (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9))
        stats['api_calls'] += 1
        result = 0
        if name == 'VirtualAlloc':
            assert rcx == 0 and r8 == 0x3000 and r9 == 4 and rdx > 8
            if rdx > 64*1024*1024:
                stats['allocation_refusals'] += 1
            else:
                mapped = (rdx+4095) & ~4095
                result = next_address
                next_address += mapped+4096
                uc.mem_map(result, mapped)
                allocations[result] = mapped
                stats['allocations'] += 1
                stats['max_live_bytes'] = max(stats['max_live_bytes'],sum(allocations.values()))
        elif name == 'VirtualFree':
            assert rdx == 0 and r8 == 0x8000 and rcx in allocations
            uc.mem_unmap(rcx, allocations.pop(rcx))
            stats['frees'] += 1
            result = 1
        elif name == 'ExitProcess':
            exit_code = rcx & 0xffffffff
            uc.emu_stop()
            return
        elif name == 'GetStdHandle':
            result = {0xfffffff5:1,0xfffffff4:2}[rcx & 0xffffffff]
        elif name == 'WriteFile':
            assert rcx in streams and r8 <= 65536 and read64(rsp+40) == 0
            streams[rcx].extend(uc.mem_read(rdx,r8))
            uc.mem_write(r9,struct.pack('<I',r8))
            result = 1
        else:
            raise AssertionError('unexpected API '+name)
        # A conforming foreign callee MAY clobber these. Poisoning detects a
        # helper that accidentally relies on Linux syscall register behavior.
        uc.mem_write(rsp+8,b'\xa5'*32)
        for reg in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9,
                    UC_X86_REG_R10,UC_X86_REG_R11):
            uc.reg_write(reg,0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0,UC_X86_REG_XMM1,UC_X86_REG_XMM2,
                    UC_X86_REG_XMM3,UC_X86_REG_XMM4,UC_X86_REG_XMM5):
            uc.reg_write(reg,0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX,result)
    uc.hook_add(UC_HOOK_CODE,code)
    uc.emu_start(base+u32(opt+16),0,count=10000000)
    assert exit_code == expected['exit'], (expected['name'],exit_code,expected['exit'])
    assert bytes(streams[1]) == expected['stdout'].encode('ascii'), expected['name']
    assert not streams[2], expected['name']
    # Fail-stop images may intentionally leave owners to OS process teardown.
    if exit_code == 0:
        assert not allocations, (expected['name'],'mapping leak',allocations)
    if expected['name'].startswith('success-'):
        assert stats['allocations'] == stats['frees'] == 35
        assert stats['allocation_refusals'] == 1 and stats['max_live_bytes'] > 32*1024*1024
    stats.update(exit=exit_code,remaining_mappings=len(allocations))
    return stats


def main():
    directory = Path(sys.argv[1] if len(sys.argv)>1 else 'tmp_bench/windows_memory/images')
    manifest = json.loads((directory/'manifest.json').read_text())
    assert manifest['schema'] == 'golda.windows-memory.images.v1' and len(manifest['records']) == 56
    records = []
    for expected in manifest['records']:
        assert Path(expected['file']).name == expected['file']
        path = directory/expected['file']
        record = dict(expected,sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats'] = run(path.read_bytes(),expected)
        record['passed'] = True
        records.append(record)
        print('PASS',expected['name'],record['stats'],flush=True)
    receipt = dict(schema='golda.windows-memory.emulation.v1',native_windows=False,
                   coverage='x86 CPU + instrumented Win64 API shims, NOT native OS parity',
                   manifest_sha256=hashlib.sha256((directory/'manifest.json').read_bytes()).hexdigest(),
                   records=records,passed=True)
    (directory.parent/'emulation.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('TOTAL',len(records),'PASS; native Windows acceptance remains pending',flush=True)

if __name__ == '__main__':
    main()
