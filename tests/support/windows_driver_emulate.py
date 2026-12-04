"""Temporary B0 PE/Win64 integrated R1 project-driver acceptance shim.
NOT native Windows evidence. Requires Unicorn 2.1.4. No production dependency.
Runs the self-hosted Windows project driver PE against an instrumented virtual
filesystem + Win64 API shims: multi-file project read, allocate/grow/free,
write executable, run child, collect status/stdout/stderr. Explicit failure
schedule, strict UTF-8/UTF-16 oracles, GWM1 identity metadata, resource checks.
"""
import base64
import hashlib
import json
from pathlib import Path
import struct
import subprocess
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
        assert index <= 48
    needed = {'VirtualAlloc','VirtualFree','ExitProcess','GetStdHandle','CreateFileW',
              'ReadFile','WriteFile','CloseHandle','GetLastError','MultiByteToWideChar',
              'GetCommandLineW','GetFileInformationByHandle','GetFileType',
              'SetFilePointerEx','SetFileInformationByHandle','CreateProcessW',
              'WaitForSingleObject','GetExitCodeProcess','DeleteFileW','MoveFileExW',
              'CreateDirectoryW','RemoveDirectoryW','CreateFileA','QueryPerformanceCounter',
              'WideCharToMultiByte','GetFileInformationByHandleEx','GetEnvironmentStringsW',
              'FreeEnvironmentStringsW'}
    assert needed <= set(hooks.values()), needed - set(hooks.values())
    case = expected['case']
    # ---- virtual filesystem ----
    files = {}       # path -> bytearray
    dirs = set()     # directory paths
    meta = {}        # path -> (volume_serial, file_index, links)
    next_index = 0x1000
    dup_identity = set(expected.get('dup_identity', []))
    dup_index = next_index if dup_identity else None
    if dup_identity: next_index += 1
    handles = {}     # HANDLE -> [path, offset, access, is_null]
    next_handle = 0x100000003
    stdout_handle, stderr_handle, stdin_handle = 0x100000001, 0x200000002, 0x300000000
    streams = {stdout_handle:bytearray(), stderr_handle:bytearray()}
    absent = set(expected.get('absent_files', []))
    for path, data in expected.get('files', {}).items():
        if path in absent: continue
        files[path] = bytearray(data)
        meta[path] = (0x89abcdef,
                      dup_index if path in dup_identity else next_index, 1)
        if path not in dup_identity: next_index += 1
    for d in expected.get('dirs', []):
        dirs.add(d)
    allocations = {}
    next_address = 0x3000000000
    exit_code, last_error = None, 0
    child_exit, child_out, child_err = 0, b'', b''
    created = {}
    stats = dict(allocations=0,frees=0,opens=0,closes=0,reads=0,writes=0,
                 api_calls=0,conversions=0,creates=0,waits=0,exit_queries=0,
                 faults=0,max_handles=0,max_io=0,max_path_units=0)
    fault_schedule = expected.get('faults', {})
    fault_counts = {}
    def fail(error):
        nonlocal last_error
        last_error = error; stats['faults'] += 1
        return 0
    def schedule(name, path=None):
        want = fault_schedule.get(name)
        if want is None: return False
        if isinstance(want, dict):
            if 'paths' in want and path not in want['paths']: return False
            skip = want.get('skip', 0)
            limit = want.get('count', 1)
        else:
            skip, limit = 0, want
        fault_counts[name] = fault_counts.get(name, 0) + 1
        return fault_counts[name] > skip and fault_counts[name] <= skip + limit
    def wide(p, limit=32767):
        data = bytearray()
        for i in range(limit):
            pair = bytes(uc.mem_read(p+i*2,2))
            if pair == b'\0\0': return data.decode('utf-16-le', errors='strict')
            data.extend(pair)
        raise AssertionError('unterminated UTF-16 string')
    def path_units(path):
        units = 0; at = 0
        while at < len(path):
            b = ord(path[at])
            if b < 128: at += 1; units += 1
            elif b < 224: at += 2; units += 1
            elif b < 240: at += 3; units += 1
            else: at += 4; units += 2
        return units
    def disk_handle(h):
        return h in handles and not handles[h][3]
    def dir_ok(path):
        parent = path.rsplit('/', 1)[0] if '/' in path else ''
        return parent == '' or parent in dirs
    def code(uc, address, length, data):
        nonlocal next_address, next_handle, last_error, exit_code, next_index
        nonlocal child_exit, child_out, child_err
        if address not in hooks: return
        name = hooks[address]
        rsp = uc.reg_read(UC_X86_REG_RSP)
        assert rsp % 16 == 8, (name, 'Win64 stack alignment')
        rcx, rdx, r8, r9 = (uc.reg_read(r) for r in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9))
        stats['api_calls'] += 1
        result = 0
        if name == 'MultiByteToWideChar':
            assert rcx == 65001 and rdx == 8
            dest, capacity = read64(rsp+40), read64(rsp+48)
            try:
                converted = bytes(uc.mem_read(r8, r9)).decode('utf-8', errors='strict').encode('utf-16-le')
            except UnicodeError:
                result = fail(1113)
            else:
                assert b'\0' not in bytes(uc.mem_read(r8, r9))
                stats['conversions'] += 1
                units = len(converted)//2
                stats['max_path_units'] = max(stats['max_path_units'], units)
                if not dest:
                    assert capacity == 0
                    result = units
                elif schedule('convert'):
                    result = fail(1113)
                else:
                    assert capacity >= units
                    uc.mem_write(dest, converted); result = units
        elif name == 'VirtualAlloc':
            assert rcx == 0 and r8 == 0x3000 and r9 == 4, (hex(rcx),hex(rdx),hex(r8),hex(r9))
            if schedule('alloc'):
                result = fail(8)
            else:
                sz = (rdx + 4095) & ~4095
                result = next_address; next_address += sz
                try:
                    uc.mem_map(result, sz)
                except Exception as error:
                    raise AssertionError('alloc map failed at %#x size %#x: %s (live %s)'
                                         % (result, sz, error, sorted(allocations)))
                allocations[result] = sz; stats['allocations'] += 1
        elif name == 'VirtualFree':
            assert rcx in allocations and rdx == 0 and r8 == 0x8000
            uc.mem_unmap(rcx, allocations.pop(rcx)); stats['frees'] += 1; last_error = 9999; result = 1
        elif name == 'GetCommandLineW':
            result = 0x4000000000
        elif name == 'QueryPerformanceCounter':
            uc.mem_write(rdx, struct.pack('<Q', 1)); result = 1
        elif name == 'CreateFileA':
            path = bytes(uc.mem_read(rcx, 260)).split(b'\0')[0].decode('ascii', errors='replace')
            disposition, flags, template = (read64(rsp+n) for n in (40,48,56))
            assert disposition in (1,2,3,4), (name, hex(rdx), disposition, hex(r8), hex(flags))
            assert rdx in (0x80000000, 0x40000000), (name, hex(rdx), disposition)
            stats['max_path_units'] = max(stats['max_path_units'], path_units(path))
            if schedule('open', path):
                result = 0xffffffffffffffff; fail(2)
            elif schedule('open_exists', path):
                result = 0xffffffffffffffff; fail(183)
            elif disposition == 2 and path in files:
                fail(183); result = 0xffffffffffffffff
            elif disposition == 3 and path not in files:
                fail(2); result = 0xffffffffffffffff
            elif not dir_ok(path):
                fail(2); result = 0xffffffffffffffff
            else:
                if disposition in (1,2,4): files[path] = bytearray()
                if path not in meta:
                    meta[path] = (0x89abcdef,
                                  dup_index if path in dup_identity else next_index, 1)
                    if path not in dup_identity: next_index += 1
                result = next_handle; next_handle += 1
                handles[result] = [path, 0, rdx, False]
                stats['opens'] += 1; stats['max_handles'] = max(stats['max_handles'], len(handles))
        elif name == 'GetFileInformationByHandleEx':
            if schedule('fstat'):
                result = fail(6)
            else:
                assert disk_handle(rcx), 'fstat on non-disk handle'
                path = handles[rcx][0]
                vs, fi, links = meta[path]
                fsize = len(files[path])
                raw = struct.pack('<IQQQIIIIII', 0x20, 0xffffffffffffffff,
                                  0x0102030405060708, 0x8877665544332211,
                                  vs, fsize>>32, fsize&0xffffffff, links,
                                  fi>>32, fi&0xffffffff)
                uc.mem_write(rdx, raw); result = 1
        elif name == 'GetEnvironmentStringsW':
            result = 0
        elif name == 'FreeEnvironmentStringsW':
            result = 1
        elif name == 'WideCharToMultiByte':
            assert rcx == 65001
            limit = r9 if r9 != -1 else 0x4000
            data = bytearray()
            for _ in range(limit):
                pair = bytes(uc.mem_read(r8,2))
                if pair == b'\0\0': break
                data.extend(pair); r8 += 2
            try:
                converted = bytes(data).decode('utf-16-le', errors='strict').encode('utf-8')
            except UnicodeError:
                result = fail(1113)
            else:
                stats['conversions'] += 1
                dest, capacity = read64(rsp+40), read64(rsp+48)
                if not dest:
                    assert capacity == 0
                    result = len(converted)
                else:
                    assert capacity >= len(converted)
                    uc.mem_write(dest, converted)
                    result = len(converted)
        elif name == 'GetStdHandle':
            kind = rcx & 0xffffffff
            assert kind in (0xfffffff6, 0xfffffff5, 0xfffffff4)
            result = {0xfffffff6: stdin_handle, 0xfffffff5: stdout_handle, 0xfffffff4: stderr_handle}[kind]
        elif name == 'CreateFileW':
            path = wide(rcx)
            disposition, flags, template = (read64(rsp+n) for n in (40,48,56))
            assert disposition in (1,2,3,4), (name, hex(rdx), disposition, hex(r8), hex(flags))
            assert rdx in (0x80000000, 0x40000000), (name, hex(rdx), disposition)
            stats['max_path_units'] = max(stats['max_path_units'], path_units(path))
            if path == 'NUL':
                result = next_handle; next_handle += 1
                handles[result] = ['NUL', 0, rdx, True]
                stats['opens'] += 1
            elif schedule('open', path):
                result = 0xffffffffffffffff; fail(2)
            elif schedule('open_exists', path):
                result = 0xffffffffffffffff; fail(183)
            elif disposition == 2 and path in files:
                fail(183); result = 0xffffffffffffffff
            elif disposition == 3 and path not in files:
                fail(2); result = 0xffffffffffffffff
            elif not dir_ok(path):
                fail(2); result = 0xffffffffffffffff
            else:
                if disposition in (1,2,4): files[path] = bytearray()
                if path not in meta:
                    meta[path] = (0x89abcdef,
                                  dup_index if path in dup_identity else next_index, 1)
                    if path not in dup_identity: next_index += 1
                result = next_handle; next_handle += 1
                handles[result] = [path, 0, rdx, False]
                stats['opens'] += 1; stats['max_handles'] = max(stats['max_handles'], len(handles))
        elif name == 'CloseHandle':
            if rcx in handles:
                del handles[rcx]; stats['closes'] += 1; last_error = 9999; result = 1
            elif rcx in (stdout_handle, stderr_handle, stdin_handle):
                result = 1
            else:
                result = fail(6)
        elif name == 'GetLastError':
            result = last_error
        elif name == 'GetFileType':
            if schedule('gettype'):
                result = fail(6)
            elif rcx in handles and handles[rcx][3]:
                result = 3
            else:
                result = 1
        elif name == 'GetFileInformationByHandle':
            if schedule('fstat'):
                result = fail(6)
            else:
                assert disk_handle(rcx), 'fstat on non-disk handle'
                path = handles[rcx][0]
                vs, fi, links = meta[path]
                fsize = len(files[path])
                raw = struct.pack('<IQQQIIIIII', 0x20, 0xffffffffffffffff,
                                  0x0102030405060708, 0x8877665544332211,
                                  vs, fsize>>32, fsize&0xffffffff, links,
                                  fi>>32, fi&0xffffffff)
                uc.mem_write(rdx, raw); result = 1
        elif name == 'SetFilePointerEx':
            assert disk_handle(rcx) and r9 <= 2
            path, old, _ = handles[rcx]
            distance = rdx if rdx < 1<<63 else rdx-(1<<64)
            position = (0 if r9 == 0 else old if r9 == 1 else len(files[path]))+distance
            if schedule('seek') or position < 0:
                result = fail(131)
            elif position > (1<<63)-1:
                result = fail(534)
            else:
                handles[rcx][1] = position
                uc.mem_write(r8, struct.pack('<q', position)); result = 1
        elif name == 'SetFileInformationByHandle':
            assert disk_handle(rcx) and rdx == 6 and r9 == 8
            path = handles[rcx][0]; size = read64(r8)
            assert size < 1<<63
            if schedule('truncate'):
                result = fail(19)
            else:
                files[path] = bytearray(size); result = 1
        elif name in ('ReadFile','WriteFile'):
            assert read64(rsp+40) == 0 and 0 < r8 <= 65536
            stats['max_io'] = max(stats['max_io'], r8)
            writing = name == 'WriteFile'
            stats['writes' if writing else 'reads'] += 1
            if writing:
                if schedule('write'):
                    result = fail(112)
                elif rcx in streams:
                    streams[rcx].extend(bytes(uc.mem_read(rdx, r8)))
                    uc.mem_write(r9, struct.pack('<I', r8)); result = 1
                elif rcx in handles:
                    path, offset, _, is_null = handles[rcx]
                    if is_null:
                        uc.mem_write(r9, struct.pack('<I', r8)); result = 1
                    else:
                        payload = bytes(uc.mem_read(rdx, r8))
                        files[path][offset:offset+r8] = payload
                        handles[rcx][1] = offset + r8
                        uc.mem_write(r9, struct.pack('<I', r8)); result = 1
                else:
                    result = fail(6)
            else:
                if schedule('read'):
                    result = fail(995)
                elif rcx == stdin_handle:
                    uc.mem_write(r9, struct.pack('<I', 0)); result = 1
                elif rcx in handles and handles[rcx][3]:
                    uc.mem_write(r9, struct.pack('<I', 0)); result = 1
                elif rcx in handles:
                    path, offset, _, _ = handles[rcx]
                    payload = bytes(files[path][offset:offset+r8])
                    count = len(payload)
                    if payload: uc.mem_write(rdx, payload)
                    handles[rcx][1] = offset + count
                    uc.mem_write(r9, struct.pack('<I', count)); result = 1
                else:
                    result = fail(6)
        elif name == 'DeleteFileW':
            path = wide(rcx)
            if schedule('remove') or path not in files:
                result = fail(2)
            else:
                del files[path]; del meta[path]; result = 1
        elif name == 'MoveFileExW':
            src, dst = wide(rcx), wide(rdx)
            assert r8 == 0
            if schedule('rename') or src not in files:
                result = fail(2)
            elif dst in files:
                # MoveFileExW without MOVEFILE_REPLACE_EXISTING fails with
                # ERROR_FILE_EXISTS (80); the host mapping turns it into -17.
                result = fail(80)
            elif not dir_ok(dst):
                result = fail(2)
            else:
                files[dst] = files.pop(src); meta[dst] = meta.pop(src); result = 1
        elif name == 'CreateDirectoryW':
            path = wide(rcx)
            if schedule('mkdir') or path in dirs:
                result = fail(183)
            else:
                dirs.add(path); result = 1
        elif name == 'RemoveDirectoryW':
            path = wide(rcx)
            if schedule('rmdir') or path not in dirs:
                result = fail(534)
            else:
                dirs.remove(path); result = 1
        elif name == 'CreateProcessW':
            exe = wide(rcx); cmd = wide(rdx)
            si = read64(rsp+48); pi = read64(rsp+56)
            h_in, h_out, h_err = read64(si+88), read64(si+96), read64(si+104)
            assert read32(si) == 112, 'STARTUPINFOW cb'
            stats['creates'] += 1
            if schedule('create'):
                result = fail(2)
            elif exe not in files or files[exe][:2] != b'MZ':
                # ERROR_BAD_EXE_FORMAT parity for the ENOEXEC check.
                result = fail(193)
            else:
                result = next_handle; next_handle += 1
                thread = next_handle; next_handle += 1
                handles[result] = ['<process>', 0, 0, True]
                handles[thread] = ['<thread>', 0, 0, True]
                uc.mem_write(pi, struct.pack('<QQII', result, thread, 0, 0))
                child_out = expected.get('child_stdout', b'')
                child_err = expected.get('child_stderr', b'')
                child_exit = expected.get('child_exit', 0)
                for h, payload in ((h_out, child_out), (h_err, child_err)):
                    if h in streams: streams[h].extend(payload)
                    elif h in handles and not handles[h][3]:
                        path, offset, _, _ = handles[h]
                        files[path][offset:offset+len(payload)] = payload
                        handles[h][1] = offset + len(payload)
                created.update(exe=exe, cmd=cmd, h_in=h_in, h_out=h_out, h_err=h_err)
        elif name == 'WaitForSingleObject':
            assert rcx in handles or rcx in (stdout_handle, stderr_handle, stdin_handle)
            stats['waits'] += 1
            result = 0 if not schedule('wait') else fail(5)
        elif name == 'GetExitCodeProcess':
            stats['exit_queries'] += 1
            if schedule('exit_query'):
                result = fail(6)
            else:
                uc.mem_write(rdx, struct.pack('<I', child_exit)); result = 1
        elif name == 'ExitProcess':
            exit_code = rcx & 0xffffffff; uc.emu_stop(); return
        else:
            raise AssertionError('unexpected API '+name)
        uc.mem_write(rsp+8, b'\xa5'*32)
        for reg in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9,UC_X86_REG_R10,UC_X86_REG_R11):
            uc.reg_write(reg, 0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0,UC_X86_REG_XMM1,UC_X86_REG_XMM2,UC_X86_REG_XMM3,UC_X86_REG_XMM4,UC_X86_REG_XMM5):
            uc.reg_write(reg, 0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX, result)
    def syscall(uc, data):
        raise AssertionError('Linux syscall in Windows image')
    uc.hook_add(UC_HOOK_INSN, syscall, None, 1, 0, UC_X86_INS_SYSCALL)
    uc.hook_add(UC_HOOK_CODE, code)
    # command line: argv[0] is the driver image name; scenario args follow.
    args = [expected.get('argv0', 'driver.exe')] + list(expected['args'])
    command = subprocess.list2cmdline(args)
    cmd_bytes = command.encode('utf-16-le') + b'\0\0'
    cmdptr = 0x4000000000
    uc.mem_map(cmdptr, (len(cmd_bytes)+4095)&~4095)
    uc.mem_write(cmdptr, cmd_bytes)
    uc.emu_start(base+u32(opt+16), 0, count=100000000)
    assert exit_code == expected['exit'], (expected['name'], exit_code, expected['exit'], bytes(streams[stderr_handle]))
    err = bytes(streams[stderr_handle])
    if expected.get('status'):
        assert err.rstrip(b'\r\n').endswith(expected['status'].encode('ascii')), (expected['name'], err)
    if expected.get('stderr_path'):
        # The driver's own status line goes to fd 2 (captured in streams above);
        # the stderr file receives only the child's captured output.
        want = bytes(expected.get('child_stderr', b''))
        assert files.get(expected['stderr_path']) == bytearray(want), (
            expected['name'], 'child stderr capture', bytes(files.get(expected['stderr_path'], b''))[:80])
    assert bytes(streams[stdout_handle]) == expected.get('stdout', b''), (
        expected['name'], 'stdout', bytes(streams[stdout_handle])[:120])
    # The final heap reservation is reclaimed by process teardown; only the
    # per-operation free contract is checked (no HANDLE leaks on success paths).
    if case not in ('collision', 'missing_ready', 'invalid_ready', 'load_failure', 'exhaustion'):
        assert not handles, (case, 'HANDLE leak', handles)
    for path, data in expected.get('check_files', {}).items():
        if files.get(path) != bytearray(data):
            print('DEBUG', expected['name'], 'check', path,
                  'got', bytes(files.get(path, b''))[:60], 'want', bytes(data)[:60])
            print('DEBUG files', {k: len(v) for k, v in sorted(files.items())})
            print('DEBUG stats', stats)
        assert files.get(path) == bytearray(data), (expected['name'], path, bytes(files.get(path, b''))[:80])
    for path, data in expected.get('contains', {}).items():
        assert data in files.get(path, b''), (expected['name'], path, bytes(files.get(path, b''))[:80])
    for path in expected.get('absent_files', []):
        assert path not in files, (expected['name'], path)
    if case == 'run_ready_full':
        exe_path = expected['args'][8]
        assert created['exe'] == exe_path, created
        exe_name = exe_path.rsplit('/', 1)[-1]
        assert created['cmd'] and exe_name in created['cmd'], created
        assert stats['creates'] == 1 and stats['waits'] == 1 and stats['exit_queries'] == 1
        assert stats['max_io'] >= 8192
    if case == 'snapshot_success':
        assert stats['conversions'] > 0 and stats['max_path_units'] > 0
        assert stats['opens'] == stats['closes']
    if case == 'exhaustion':
        assert stats['faults'] >= 1 and stats['allocations'] <= 1
    if case == 'collision':
        assert stats['faults'] >= 1
    stats.update(exit=exit_code, remaining_mappings=len(allocations), remaining_handles=len(handles))
    return stats


def main():
    directory = Path(sys.argv[1] if len(sys.argv) > 1 else 'tmp_bench/windows_driver/images')
    manifest = json.loads((directory/'manifest.json').read_text())
    assert manifest['schema'] == 'golda.windows-driver.images.v1'
    records = []
    for expected in manifest['records']:
        assert Path(expected['file']).name == expected['file']
        path = directory/expected['file']
        decode = lambda data: __import__('base64').b64decode(data)
        expected = dict(expected,
                        files={k: decode(v) for k, v in expected['files'].items()},
                        check_files={k: decode(v) for k, v in expected.get('check_files', {}).items()},
                        contains={k: decode(v) for k, v in expected.get('contains', {}).items()},
                        stdout=decode(expected['stdout']),
                        child_stdout=decode(expected.get('child_stdout', b'')),
                        child_stderr=decode(expected.get('child_stderr', b'')))
        record = dict(expected, sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats'] = run(path.read_bytes(), expected); record['passed'] = True; records.append(record)
        print('PASS', expected['name'], record['stats'], flush=True)
    def encode(value):
        if isinstance(value, (bytes, bytearray)):
            return base64.b64encode(bytes(value)).decode('ascii')
        if isinstance(value, dict):
            return {k: encode(v) for k, v in value.items()}
        if isinstance(value, list):
            return [encode(v) for v in value]
        return value
    receipt = dict(schema='golda.windows-driver.emulation.v1', native_windows=False,
        coverage='x86 CPU + instrumented Win64 file/process/metadata shims over a virtual FS; NOT native Windows',
        images=len(records), passed=sum(1 for r in records if r['passed']),
        sha256=hashlib.sha256(json.dumps(encode(records), sort_keys=True).encode()).hexdigest())
    out = directory/'emulation_receipt.json'
    out.write_text(json.dumps(receipt, indent=2, sort_keys=True)+'\n')
    print(json.dumps(receipt, sort_keys=True))


if __name__ == '__main__':
    main()
