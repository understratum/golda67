"""Temporary B0 PE/Win64 path metadata/no-replace publication CPU shim, NOT native Windows evidence.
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
    case = expected['case']
    allocations, handles, files = {}, {}, {}
    next_address, next_handle = 0x3000000000, 0x100000003
    stdout_handle, stderr_handle, stdin_handle = 0x100000001, 0x200000002, 0x300000000
    streams = {stdout_handle:bytearray(), stderr_handle:bytearray()}
    directories, reparses, identities = set(), {}, {}
    for name in ('record.bin','source','dest'):
        files[name] = bytearray([0,90,255,13,10,71])
    directories.add('target')
    if case == 'identity':
        files['same.bin'] = bytearray([0,90,255,13,10,71])
        files['alias.bin'] = files['same.bin']
        files['other.bin'] = bytearray(files['same.bin'])
    if case in ('junction','broken_junction'):
        reparses['link'] = (0xa0000003, 'target')
        if case == 'junction': files['target/keep.bin'] = bytearray(b'untouched')
        else: directories.remove('target')
    if case == 'large_record': reparses['record.bin'] = (0x80000099, None)
    stdin = bytearray()
    output_pointer = None
    query_calls, convert_calls = 0, 0
    initial_files = {k:bytes(v) for k,v in files.items()}
    def exists(path): return path in files or path in directories or path in reparses
    def attributes(path): return 0x410 if path in reparses and case != 'large_record' else 0x420 if path in reparses else 0x10 if path in directories else 0x20
    def identity(path):
        if path not in identities: identities[path] = 0xfedcba9801234567 + (0 if path == 'alias.bin' else len(identities))
        return identities[path]
    exit_code, last_error = None, 0
    stats = dict(allocations=0,frees=0,opens=0,closes=0,reads=0,writes=0,
                 api_calls=0,mutations=0,syscalls=0,max_handles=0,faults=0,conversions=0,max_io=0)
    def syscall(uc, data):
        stats['syscalls'] += 1
        raise AssertionError('Linux syscall in Windows image')
    uc.hook_add(UC_HOOK_INSN,syscall,None,1,0,UC_X86_INS_SYSCALL)
    def fail(error):
        nonlocal last_error
        last_error = error
        stats['faults'] += 1
        return 0
    def wide(p):
        data = bytearray()
        for i in range(32767):
            pair = bytes(uc.mem_read(p+i*2,2))
            if pair == b'\0\0': return data.decode('utf-16-le',errors='strict')
            data.extend(pair)
        raise AssertionError('unterminated UTF-16 path')
    def code(uc,address,length,data):
        nonlocal next_address,next_handle,last_error,exit_code,output_pointer,query_calls,convert_calls
        if address not in hooks: return
        name = hooks[address]
        rsp = uc.reg_read(UC_X86_REG_RSP)
        assert rsp % 16 == 8, (name,'Win64 stack alignment')
        rcx,rdx,r8,r9 = (uc.reg_read(r) for r in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9))
        stats['api_calls'] += 1
        result = 0
        if name == 'MultiByteToWideChar':
            assert rcx == 65001 and rdx == 8 and 0 < r9 <= 131068
            dest, capacity = read64(rsp+40),read64(rsp+48)
            try: converted = bytes(uc.mem_read(r8,r9)).decode('utf-8',errors='strict').encode('utf-16-le')
            except UnicodeError: result = fail(1113)
            else:
                assert b'\0' not in bytes(uc.mem_read(r8,r9))
                stats['conversions'] += 1
                if not dest:
                    query_calls += 1
                    assert capacity == 0
                    if case == 'path_too_long': result = 32767;stats['faults'] += 1
                    elif case == 'second_query_failed' and query_calls == 2: result = fail(1113)
                    else: result = len(converted)//2
                else:
                    convert_calls += 1
                    assert capacity == len(converted)//2
                    assert any(start <= dest and dest+len(converted)+2 <= start+extent for start,extent in allocations.items())
                    if case == 'second_convert_failed' and convert_calls == 2: result = fail(1113)
                    elif case == 'convert_mismatch': result = len(converted)//2-1;stats['faults'] += 1
                    else: uc.mem_write(dest,converted);result = len(converted)//2
        elif name == 'VirtualAlloc':
            assert rcx == 0 and rdx in (65536,131072) and r8 == 0x3000 and r9 == 4
            if case == 'alloc_refused': result = fail(8)
            else:
                result = next_address; next_address += 262144
                uc.mem_map(result,rdx);allocations[result] = rdx;stats['allocations'] += 1
        elif name == 'VirtualFree':
            assert rcx in allocations and rdx == 0 and r8 == 0x8000
            if case == 'free_fatal': result = fail(87)
            else:
                uc.mem_unmap(rcx,allocations.pop(rcx));stats['frees'] += 1;result = 1
        elif name == 'CreateDirectoryW':
            path = wide(rcx)
            # dwFlagsAndAttributes must be zero: a POSIX mode forwarded here would
            # arrive as FILE_ATTRIBUTE_* bits (0o700 -> DIRECTORY|ARCHIVE), which the
            # provider masks out instead of translating.
            assert rdx == 0, 'POSIX mode leaked into dwFlagsAndAttributes'
            if case == 'mkdir_denied': result = fail(5)
            elif exists(path): result = fail(183)
            else: directories.add(path);identity(path);stats['mutations'] += 1;result = 1
        elif name in ('DeleteFileW','RemoveDirectoryW'):
            path = wide(rcx)
            if case == 'remove_nonempty': result = fail(145)
            elif not exists(path): result = fail(2)
            elif name == 'RemoveDirectoryW' and any(k.startswith(path+'/') for k in files): result = fail(145)
            elif path in reparses: del reparses[path];stats['mutations'] += 1;result = 1
            elif name == 'RemoveDirectoryW' and path in directories: directories.remove(path);stats['mutations'] += 1;result = 1
            elif name == 'DeleteFileW' and path in files: del files[path];stats['mutations'] += 1;result = 1
            else: result = fail(5)
        elif name == 'lstrcmpiW':
            # Case-insensitive wide compare, the branch __rt_host_rename_new uses to
            # refuse a self-rename: only equality matters to the caller, so 0/1 is
            # enough and no last-error is consumed on this path.
            a, b = wide(rcx).lower(), wide(rdx).lower()
            result = 0 if a == b else 1
        elif name == 'MoveFileExW':
            source,dest = wide(rcx),wide(rdx)
            assert r8 == 0, 'replace/cross-volume-copy flags are forbidden'
            assert not handles, 'publication must close its owned staging fd before rename'
            errors = dict(rename_denied=5,rename_conflict=183,cross_device=17,rename_unknown=9999)
            if case in errors: result = fail(errors[case])
            elif not exists(source): result = fail(2)
            elif exists(dest): result = fail(183)
            else:
                if source in reparses: reparses[dest] = reparses.pop(source)
                elif source in files: files[dest] = files.pop(source)
                else: directories.remove(source);directories.add(dest)
                identities[dest] = identity(source)
                stats['mutations'] += 1;result = 1
        elif name == 'CreateFileW':
            path = wide(rcx)
            disposition, flags, template = (read64(rsp+n) for n in (40,48,56))
            assert r8 == 7 and r9 == 0 and template == 0
            metadata = flags == 0x02200000
            assert (metadata and rdx == 0x80 and disposition == 3) or (flags == 0x80 and (rdx,disposition) in ((0x80000000,3),(0x40000000,2),(0x40000000,1)))
            if case in ('free_fatal','close_fatal'): output_pointer = uc.reg_read(UC_X86_REG_R13)
            if case == 'open_failed': fail(2);result = 0xffffffffffffffff
            elif disposition == 1 and exists(path): fail(80);result = 0xffffffffffffffff
            elif disposition == 3 and not exists(path): fail(2);result = 0xffffffffffffffff
            else:
                if disposition in (1,2): files[path] = bytearray();stats['mutations'] += 1
                identity(path)
                result = next_handle; next_handle += 1
                handles[result] = [path,0,rdx]
                stats['opens'] += 1;stats['max_handles'] = max(stats['max_handles'],len(handles))
        elif name == 'CloseHandle':
            assert rcx in handles
            if case == 'close_fatal': result = fail(6)
            else: del handles[rcx];stats['closes'] += 1;result = 1
        elif name == 'GetFileType':
            assert rcx in handles
            if case == 'gettype_failed': result = fail(6)
            else: result = 3 if case == 'non_disk' else 1
        elif name == 'GetFileInformationByHandle':
            assert rcx in handles
            path = handles[rcx][0]
            size = 5368709137 if case == 'large_record' else 1<<63 if case == 'size_overflow' else len(files.get(path,[]))
            if case == 'size_overflow': stats['faults'] += 1
            index = identity(path)
            links = 2 if path in ('same.bin','alias.bin') else 1
            # Poison attributes here to check the separate TagInfo result is used.
            raw = struct.pack('<IQQQIIIIII',0xdead,0xffffffffffffffff,0x0102030405060708,0x8877665544332211,0x89abcdef,size>>32,size&0xffffffff,links,index>>32,index&0xffffffff)
            uc.mem_write(rdx,raw)
            result = fail(5) if case == 'info_partial_failure' else 1
        elif name == 'GetFileInformationByHandleEx':
            assert rcx in handles and rdx == 9 and r9 == 8
            path = handles[rcx][0]
            tag = reparses[path][0] if path in reparses else 0
            uc.mem_write(r8,struct.pack('<II',attributes(path),tag))
            result = fail(50) if case == 'tag_partial_failure' else 1
        elif name == 'GetLastError': result = last_error
        elif name == 'GetStdHandle':
            result = {0xfffffff6:stdin_handle,0xfffffff5:stdout_handle,0xfffffff4:stderr_handle}[rcx & 0xffffffff]
        elif name in ('ReadFile','WriteFile'):
            assert read64(rsp+40) == 0 and 0 < r8 <= 65536
            stats['max_io'] = max(stats['max_io'],r8)
            writing = name == 'WriteFile'
            stats['writes' if writing else 'reads'] += 1
            assert rcx in handles or rcx in streams or rcx == stdin_handle
            if writing and case == 'write_failed': result = fail(112)
            elif writing and case == 'write_zero': result = 1;uc.mem_write(r9,struct.pack('<I',0));stats['faults'] += 1
            elif writing and case == 'write_overreported': result = 1;uc.mem_write(r9,struct.pack('<I',r8+1));stats['faults'] += 1
            elif not writing and case in ('read_failed','read_broken_pipe','read_eof'):
                result = fail({'read_failed':995,'read_broken_pipe':109,'read_eof':38}[case])
            else:
                count = min(r8,2) if case == 'partial' else r8
                if writing:
                    payload = bytes(uc.mem_read(rdx,count))
                    if rcx in streams: streams[rcx].extend(payload)
                    else:
                        path,offset,access = handles[rcx];assert access == 0x40000000
                        files[path][offset:offset+count] = payload;handles[rcx][1] += count
                else:
                    if rcx == stdin_handle: payload = bytes(stdin[:count]);del stdin[:count]
                    else:
                        path,offset,access = handles[rcx];assert access == 0x80000000
                        payload = bytes(files[path][offset:offset+count]);handles[rcx][1] += len(payload)
                    count = len(payload)
                    if payload: uc.mem_write(rdx,payload)
                uc.mem_write(r9,struct.pack('<I',count));result = 1
        elif name == 'ExitProcess':
            exit_code = rcx & 0xffffffff;uc.emu_stop();return
        else: raise AssertionError('unexpected API '+name)
        # Win64 foreign callee may destroy ALL volatile GPRs/SIMD and home slots.
        uc.mem_write(rsp+8,b'\xa5'*32)
        for reg in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9,UC_X86_REG_R10,UC_X86_REG_R11):
            uc.reg_write(reg,0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0,UC_X86_REG_XMM1,UC_X86_REG_XMM2,UC_X86_REG_XMM3,UC_X86_REG_XMM4,UC_X86_REG_XMM5):
            uc.reg_write(reg,0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX,result)
    uc.hook_add(UC_HOOK_CODE,code)
    uc.emu_start(base+u32(opt+16),0,count=30000000)
    assert exit_code == expected['exit'], (expected['name'],exit_code,expected['exit'],bytes(streams[stderr_handle]))
    expected_stdout = b'windows path probe ok\n' if case == 'success' else struct.pack('<4sIIIQqIIQQQII',b'GWP1',72,0x20,0x89abcdef,0xfedcba9801234567,6,2,1,0xffffffffffffffff,0x0102030405060708,0x8877665544332211,0,1) if case == 'identity' else b''
    assert bytes(streams[stdout_handle]) == expected_stdout,(case,'stdout',bytes(streams[stdout_handle]))
    assert not streams[stderr_handle],case
    if case in ('free_fatal','close_fatal'):
        assert output_pointer is not None
        assert bytes(uc.mem_read(output_pointer-1,74)) == b'G'*74, 'output published before fatal cleanup'
        assert len(allocations) == 1 and len(handles) == (1 if case == 'close_fatal' else 0)
    else: assert not allocations and not handles,(case,'resource leak',allocations,handles)
    if case == 'success':
        assert files['публикация 😀 dir/готово.bin'] == bytearray([0,90,255,13,10,71])
        assert 'публикация 😀 dir/stage.bin' not in files
        assert 'no-posix-mode' not in directories
    elif case == 'junction':
        assert files['target/keep.bin'] == bytearray(b'untouched') and not reparses
    elif case == 'broken_junction': assert not reparses
    elif case == 'lifecycle': assert 'remove.bin' not in files and 'empty 😀 dir' not in directories
    elif case not in ('identity','large_record'):
        assert {k:bytes(v) for k,v in files.items()} == initial_files
        assert directories == {'target'}
        assert stats['mutations'] == 0
    if case in ('bounds','second_query_failed','path_too_long'): assert stats['allocations'] == 0
    if case == 'alloc_refused': assert stats['opens'] == 0 and stats['allocations'] == 0
    if expected['native'] is False: assert stats['faults'] >= 1 or case == 'large_record' or case == 'non_disk'
    stats.update(exit=exit_code,remaining_mappings=len(allocations),remaining_handles=len(handles))
    return stats


def main():
    directory = Path(sys.argv[1] if len(sys.argv)>1 else 'tmp_bench/windows_path/images')
    manifest = json.loads((directory/'manifest.json').read_text())
    assert manifest['schema'] == 'golda.windows-path.images.v1' and len(manifest['records']) == 208
    assert len({r['name'] for r in manifest['records']}) == 208
    records = []
    for expected in manifest['records']:
        assert Path(expected['file']).name == expected['file']
        path = directory/expected['file']
        record = dict(expected,sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats'] = run(path.read_bytes(),expected);record['passed'] = True;records.append(record)
        print('PASS',expected['name'],record['stats'],flush=True)
    receipt = dict(schema='golda.windows-path.emulation.v1',native_windows=False,
                   coverage='x86 CPU + instrumented Win64 API shims, NOT native OS parity',
                   manifest_sha256=hashlib.sha256((directory/'manifest.json').read_bytes()).hexdigest(),records=records,passed=True)
    (directory.parent/'emulation.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('TOTAL',len(records),'PASS; native Windows acceptance remains pending',flush=True)

if __name__ == '__main__': main()
