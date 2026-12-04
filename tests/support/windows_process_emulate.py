"""Temporary B0 PE/Win64 process launch CPU shim, NOT native Windows evidence.
Requires Unicorn 2.1.4. No production dependency. Explicit failure schedule,
strict UTF-8/UTF-16 oracles, quoted command-line builder checks, HANDLE inherit
checks, resource/side-effect checks.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys
from unicorn import Uc, UC_ARCH_X86, UC_MODE_64, UC_HOOK_CODE, UC_HOOK_INSN, UC_HOOK_MEM_READ_UNMAPPED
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
    uc.mem_map(stack, 16*1024*1024)
    uc.reg_write(UC_X86_REG_RSP, stack+16*1024*1024-8)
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
        assert index <= 40
    assert {'VirtualAlloc','VirtualFree','ExitProcess','CreateProcessW','WaitForSingleObject','GetExitCodeProcess','CloseHandle','MultiByteToWideChar','GetStdHandle','GetLastError'} <= set(hooks.values())
    case = expected['case']
    allocations, handles = {}, {}
    next_address, next_handle = 0x3000000000, 0x100000003
    stdout_handle, stderr_handle = 0x100000001, 0x200000002
    streams = {stdout_handle:bytearray(), stderr_handle:bytearray()}
    fd_table = 0x200
    exit_code, last_error = None, 0
    vf_calls = 0
    child_exit = 0
    created = {}
    stats = dict(allocations=0,frees=0,conversions=0,api_calls=0,creates=0,waits=0,
                 exit_queries=0,closes=0,faults=0,cmd_units=0,max_handles=0)
    def fail(error):
        nonlocal last_error
        last_error = error; stats['faults'] += 1
        return 0
    def wide(p, limit=32767):
        data = bytearray()
        for i in range(limit):
            pair = bytes(uc.mem_read(p+i*2,2))
            if pair == b'\0\0': return data.decode('utf-16-le', errors='strict')
            data.extend(pair)
        raise AssertionError('unterminated UTF-16 string')
    def owned(p, n):
        return any(start <= p and p+n <= start+extent for start, extent in allocations.items())
    def code(uc, address, length, data):
        nonlocal next_address, next_handle, last_error, exit_code, child_exit, vf_calls
        if address not in hooks: return
        name = hooks[address]; rsp = uc.reg_read(UC_X86_REG_RSP)
        assert rsp % 16 == 8, (name, 'Win64 stack alignment')
        rcx, rdx, r8, r9 = (uc.reg_read(r) for r in (UC_X86_REG_RCX, UC_X86_REG_RDX, UC_X86_REG_R8, UC_X86_REG_R9))
        stats['api_calls'] += 1; result = 0
        if name == 'MultiByteToWideChar':
            assert rcx == 65001 and rdx == 8
            dest, capacity = read64(rsp+40), read64(rsp+48)
            try:
                raw = bytes(uc.mem_read(r8, r9))
                converted = raw.decode('utf-8', errors='strict').encode('utf-16-le')
            except UnicodeError as exc:
                result = fail(1113)
            except Exception:
                raise
            else:
                assert b'\0' not in bytes(uc.mem_read(r8, r9))
                stats['conversions'] += 1
                if not dest:
                    assert capacity == 0
                    result = len(converted)//2
                elif case == 'path_convert_failed':
                    result = fail(1113)
                elif case == 'path_convert_mismatch':
                    result = len(converted)//2 - 1; stats['faults'] += 1
                else:
                    assert owned(dest, len(converted)+2) and (capacity == 65536 or capacity == len(converted)//2 + 1)
                    uc.mem_write(dest, converted); result = len(converted)//2
        elif name == 'VirtualAlloc':
            assert rcx == 0 and r8 == 0x3000 and r9 == 4, (rcx,rdx,r8,r9)
            if case == 'alloc_refused':
                result = fail(8)
            else:
                result = next_address; next_address += 0x80000
                size = (rdx + 4095) & ~4095
                uc.mem_map(result, size); allocations[result] = size; stats['allocations'] += 1
        elif name == 'VirtualFree':
            vf_calls += 1
            assert rcx in allocations and rdx == 0 and r8 == 0x8000, (hex(rcx), hex(rdx), hex(r8), allocations.get(rcx))
            if case == 'free_fatal' and vf_calls == 1:
                result = fail(87)
            else:
                uc.mem_unmap(rcx, allocations.pop(rcx)); stats['frees'] += 1; last_error = 9999; result = 1
        elif name == 'GetStdHandle':
            kind = rcx & 0xffffffff
            assert kind in (0xfffffff6, 0xfffffff5, 0xfffffff4)
            result = {0xfffffff6: 0x3000000001, 0xfffffff5: stdout_handle, 0xfffffff4: stderr_handle}[kind]
        elif name == 'CreateProcessW':
            exe = wide(rcx)
            cmd = wide(rdx)
            si = read64(rsp+48)
            pi = read64(rsp+56)
            flags = read32(si+64)
            h_in, h_out, h_err = read64(si+88), read64(si+96), read64(si+104)
            assert read32(si) == 112, 'STARTUPINFOW cb'
            stats['creates'] += 1
            if case == 'create_error':
                result = fail(2)
            elif case == 'path_long':
                result = fail(206)
            else:
                result = next_handle; next_handle += 1
                thread = next_handle; next_handle += 1
                handles[result] = 'process'; handles[thread] = 'thread'
                uc.mem_write(pi, struct.pack('<QQII', result, thread, 0x1234, 0x5678))
                # Simulated child: writes to inherited stdout/stderr HANDLEs,
                # then exits with the configured code.
                if h_out in streams: streams[h_out].extend(b'child-out\n')
                if h_err in streams: streams[h_err].extend(b'child-err\n')
                child_exit = expected.get('child_exit', 0)
                created.update(exe=exe, cmd=cmd, flags=flags, h_in=h_in, h_out=h_out, h_err=h_err)
        elif name == 'WaitForSingleObject':
            assert rcx in handles
            stats['waits'] += 1
            if case == 'wait_error':
                result = fail(5); result = (1<<64)-1
            else:
                result = 0
        elif name == 'GetExitCodeProcess':
            assert rcx in handles
            stats['exit_queries'] += 1
            if case == 'exit_error':
                result = fail(6)
            else:
                result = 1
                code = 0x103 if case == 'still_active' else child_exit
                uc.mem_write(rdx, struct.pack('<I', code))
        elif name == 'CloseHandle':
            assert rcx in handles
            if case == 'close_fatal':
                result = fail(9999)
            else:
                del handles[rcx]; stats['closes'] += 1; last_error = 9999; result = 1
        elif name == 'GetLastError':
            result = last_error
        elif name == 'ExitProcess':
            exit_code = rcx & 0xffffffff; uc.emu_stop(); return
        else:
            raise AssertionError('unexpected API '+name)
        uc.mem_write(rsp+8, b'\xa5'*32)
        for reg in (UC_X86_REG_RCX, UC_X86_REG_RDX, UC_X86_REG_R8, UC_X86_REG_R9, UC_X86_REG_R10, UC_X86_REG_R11):
            uc.reg_write(reg, 0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0, UC_X86_REG_XMM1, UC_X86_REG_XMM2, UC_X86_REG_XMM3, UC_X86_REG_XMM4, UC_X86_REG_XMM5):
            uc.reg_write(reg, 0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX, result)
    def unmapped(uc, access, address, size, value, user_data):
        pc = uc.reg_read(UC_X86_REG_RIP)
        return False
    uc.hook_add(UC_HOOK_MEM_READ_UNMAPPED, unmapped)
    uc.hook_add(UC_HOOK_CODE, code)
    uc.emu_start(base+u32(opt+16), 0, count=100000000)
    assert exit_code == expected['exit'], (expected['name'], exit_code, expected['exit'], bytes(streams[stderr_handle]))
    out = bytes(streams[stdout_handle])
    err = bytes(streams[stderr_handle])
    if case == 'success':
        assert created['exe'] == 'C:\\child.exe', created
        assert created['cmd'] and 'child.exe' in created['cmd'], created
        assert created['flags'] == 0x100, created
        assert created['h_in'] == 0x3000000001 and created['h_out'] == stdout_handle and created['h_err'] == stderr_handle, created
        assert out == b'child-out\n' and err == b'child-err\n'
        assert stats['creates'] == 1 and stats['waits'] == 1 and stats['exit_queries'] == 1
    if case == 'exit_code':
        assert created['cmd'] and 'child.exe' in created['cmd'], created
        assert stats['creates'] == 1
    if case in ('path_invalid','path_long','argv_invalid','argv_long','argv_many','arg_convert_failed','cmd_long','stdin_bad','stdout_bad','stderr_bad','create_error','wait_error','exit_error','still_active'):
        assert not created or case in ('create_error','wait_error','exit_error','still_active'), (case, created)
    if case in ('free_fatal','close_fatal'):
        assert len(allocations) == 1, (case, allocations)
    else:
        assert not allocations, (case, 'allocation leak', allocations)
        assert not handles, (case, 'HANDLE leak', handles)
    stats.update(exit=exit_code, remaining_mappings=len(allocations), remaining_handles=len(handles))
    return stats


def main():
    directory = Path(sys.argv[1] if len(sys.argv) > 1 else 'tmp_bench/windows_process/images')
    manifest = json.loads((directory/'manifest.json').read_text())
    assert manifest['schema'] == 'golda.windows-process.images.v1'
    records = []
    for expected in manifest['records']:
        assert Path(expected['file']).name == expected['file']
        path = directory/expected['file']
        record = dict(expected, sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats'] = run(path.read_bytes(), expected); record['passed'] = True; records.append(record)
        print('PASS', expected['name'], record['stats'], flush=True)
    receipt = dict(schema='golda.windows-process.emulation.v1', native_windows=False,
        coverage='x86 CPU + strict Win64 CreateProcessW/Wait/GetExitCode/HANDLE shims; NOT native Windows',
        images=len(records), passed=sum(1 for r in records if r['passed']),
        sha256=hashlib.sha256(json.dumps(records, sort_keys=True).encode()).hexdigest())
    out = directory/'emulation_receipt.json'
    out.write_text(json.dumps(receipt, indent=2, sort_keys=True)+'\n')
    print(json.dumps(receipt, sort_keys=True))


if __name__ == '__main__':
    main()
