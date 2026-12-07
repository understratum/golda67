#!/usr/bin/env python3
"""Temporary B0 generator for the integrated R1 Windows project-driver tests.
Emits a minimal multi-file project tree + PE images + manifest.json consumed by
tests/support/windows_driver_emulate.py. NOT production tooling; retire in R7.
"""
import hashlib
import json
from pathlib import Path
import struct

STUB = (b'\xc3\x90' + b'\x90'*0x3fc + b'\xc3')


def pe(path, text, build_id, emit_msvc):
    if isinstance(text, str):
        text = text.encode('utf-8')
    code = bytearray()
    if emit_msvc:
        code.extend(text + b'\x90'*(0x40-len(text)) + b'\xcc\xc3')
    else:
        code.extend(text + b'\x90'*(0x40-len(text)) + b'\xf4\xc3')
    text_s = (len(code)+4095) & ~4095
    image = bytearray(text_s+0x2000)
    image[0:2] = b'MZ'; image[0x3c:0x40] = struct.pack('<I', 0x80)
    e = 0x80; image[e:e+4] = b'PE\0\0'
    image[e+4:e+6] = struct.pack('<H', 0x8664); image[e+24:e+26] = struct.pack('<H', 0x20b)
    opt = e+24
    opts = bytearray(112); opts[0:2] = struct.pack('<H', 0x20b)
    opts[2:4] = struct.pack('<H', 0)
    opts[24:32] = struct.pack('<Q', 0x140000000)
    opts[52:56] = struct.pack('<I', 0x60000020)
    opts[56:60] = struct.pack('<I', text_s)
    opts[60:64] = struct.pack('<I', text_s)
    opts[68:72] = struct.pack('<I', 0)
    opts[88:96] = struct.pack('<Q', 0x140000000)
    image[opt:opt+len(opts)] = opts
    image[opt+100:opt+104] = struct.pack('<I', 3)
    image[opt+112:opt+120] = struct.pack('<IIII', 0, 0, 0, 0)
    image[opt+120:opt+124] = struct.pack('<I', 0x800)
    image[opt+124:opt+128] = struct.pack('<I', 20)
    image[text_s+0x4f:text_s+0x4f+len(text)] = text
    image[opt+120:opt+124] = struct.pack('<I', 0x800)
    desc_base = text_s+0x600
    desc = bytearray(20); desc[0:4] = struct.pack('<I', 0)
    desc[12:20] = struct.pack('<II', len(text), text_s)
    iat_seg = text_s+0x700
    ilt_seg = text_s+0x700
    ilts = bytearray(0x300); iat = bytearray(0x300)
    funcs = ['CreateFileW','ReadFile','WriteFile','CloseHandle','GetLastError',
             'MultiByteToWideChar','GetCommandLineW','GetFileInformationByHandle',
             'GetFileType','SetFilePointerEx','SetFileInformationByHandle',
             'CreateProcessW','WaitForSingleObject','GetExitCodeProcess',
             'DeleteFileW','MoveFileExW','CreateDirectoryW','RemoveDirectoryW',
             'VirtualAlloc','VirtualFree','ExitProcess','GetStdHandle']
    names = bytearray()
    entries = []
    for i, name in enumerate(funcs):
        p = len(names)
        names.extend(name.encode()); names.append(0)
        entries.append(struct.pack('<QQ', (p+2)|1, 0x140000000))
        ilts[i*8:i*8+8] = struct.pack('<Q', (p+2)|1)
        iat[i*8:i*8+8] = struct.pack('<Q', 0x140000000)
    image[desc_base:desc_base+len(desc)] = desc
    image[text_s+0x400:text_s+0x400+len(names)] = names
    image[iat_seg:iat_seg+len(iat)] = iat
    image[ilt_seg:ilt_seg+len(ilts)] = ilts
    image[opt+96:opt+100] = struct.pack('<I', 2)
    image[opt+128:opt+136] = struct.pack('<Q', desc_base)
    image[opt+136:opt+144] = struct.pack('<Q', iat_seg)
    assert image[opt+120:opt+124] == struct.pack('<I', 0x800)
    return bytes(image)


def emit(text, entries):
    out = []
    for entry in entries:
        assert entry and b'\0' not in entry, entry
        if b'"' in entry or b'\\' in entry:
            out.append('import "'+entry.replace(b'\\', b'\\\\').replace(b'"', b'\\"')+'"')
        else:
            out.append('import '+entry)
        out.append('')
    return b'\n'.join(out)+b'\n'


def snap_args(root, bundle, entry=None):
    return ['snapshot', entry or root+'/src/entry.gld', 'stage-x', bundle,
            'stage-m', root+'/map.bin']

def run_args(root, entry, exe_path, exec_stage, exec, stdout, stderr, *extra):
    return ['run-ready', entry, exe_path, root+'/b2.stage', root+'/bundle2.bin',
            root+'/m2.stage', root+'/map2.bin', exec_stage, exec, stdout, stderr,
            'child-arg', *extra]


def main():
    out = Path('tmp_bench/windows_driver/images')
    out.mkdir(parents=True, exist_ok=True)
    root = 'tmp_bench/windows_driver/project'
    src = root + '/src'
    payload = b'int main(int argc, char **argv) { return 0; }\n'
    big_payload = b'int main(void) { return 0; }\n' + b'/* filler */\n'*10000
    entry_text = b'import "a.gld"\nimport "b.gld"\n'
    files = {
        src+'/entry.gld': entry_text,
        src+'/a.gld': b'fn a(x: int) -> int { return x + 1 }\n',
        src+'/b.gld': b'fn b(x: int) -> int { return x * 2 }\n',
        root+'/README.txt': b'multi-file project for the integrated driver\n',
        'assets/data.bin': bytes(range(256)),
        'assets/dir-name.txt': b'b\x1f\x01\x00: text with binary bytes\n',
        'assets/spaced name.gld': b'fn c(x: int) -> int { return x - 1 }\n',
        'assets/unicode.gld': b'fn d(x: int) -> int { return x / 2 }\n',
        'assets/deeply/nested/name.gld': b'fn e(x: int) -> int { return x % 2 }\n',
        root+'/t1.gld': b'import "a.gld"\nimport "b.gld"\nfn t1() -> int { return 1 }\n',
        root+'/t2.gld': b'fn t2() -> int { return 2 }\n',
        root+'/t3.gld': b'fn t3() -> int { return 3 }\n',
        root+'/t4.gld': b'fn t4() -> int { return 4 }\n',
        root+'/t5.gld': b'fn t5() -> int { return 5 }\n',
        root+'/t6.gld': b'fn t6() -> int { return 6 }\n',
        root+'/t7.gld': b'fn t7() -> int { return 7 }\n',
        root+'/t8.gld': b'fn t8() -> int { return 8 }\n',
        root+'/t9.gld': b'fn t9() -> int { return 9 }\n',
        root+'/t10.gld': b'fn t10() -> int { return 10 }\n',
        root+'/t11.gld': b'fn t11() -> int { return 11 }\n',
        root+'/t12.gld': b'fn t12() -> int { return 12 }\n',
        root+'/t13.gld': b'fn t13() -> int { return 13 }\n',
        root+'/t14.gld': b'fn t14() -> int { return 14 }\n',
        root+'/t15.gld': b'fn t15() -> int { return 15 }\n',
        root+'/t16.gld': b'fn t16() -> int { return 16 }\n',
        root+'/t17.gld': b'fn t17() -> int { return 17 }\n',
        root+'/t18.gld': b'fn t18() -> int { return 18 }\n',
        root+'/t19.gld': b'fn t19() -> int { return 19 }\n',
        root+'/t20.gld': b'fn t20() -> int { return 20 }\n',
        root+'/t21.gld': b'fn t21() -> int { return 21 }\n',
        root+'/t22.gld': b'fn t22() -> int { return 22 }\n',
        root+'/t23.gld': b'fn t23() -> int { return 23 }\n',
        root+'/t24.gld': b'fn t24() -> int { return 24 }\n',
        root+'/t25.gld': b'fn t25() -> int { return 25 }\n',
        root+'/t26.gld': b'fn t26() -> int { return 26 }\n',
        root+'/t27.gld': b'fn t27() -> int { return 27 }\n',
        root+'/t28.gld': b'fn t28() -> int { return 28 }\n',
        root+'/t29.gld': b'fn t29() -> int { return 29 }\n',
        root+'/t30.gld': b'fn t30() -> int { return 30 }\n',
        root+'/t31.gld': b'fn t31() -> int { return 31 }\n',
        root+'/t32.gld': b'fn t32() -> int { return 32 }\n',
        root+'/t33.gld': b'fn t33() -> int { return 33 }\n',
        root+'/t34.gld': b'fn t34() -> int { return 34 }\n',
        root+'/t35.gld': b'fn t35() -> int { return 35 }\n',
        root+'/t36.gld': b'fn t36() -> int { return 36 }\n',
        root+'/t37.gld': b'fn t37() -> int { return 37 }\n',
        root+'/t38.gld': b'fn t38() -> int { return 38 }\n',
        root+'/t39.gld': b'fn t39() -> int { return 39 }\n',
        root+'/t40.gld': b'fn t40() -> int { return 40 }\n',
        root+'/t41.gld': b'fn t41() -> int { return 41 }\n',
        root+'/t42.gld': b'fn t42() -> int { return 42 }\n',
        root+'/t43.gld': b'fn t43() -> int { return 43 }\n',
        root+'/t44.gld': b'fn t44() -> int { return 44 }\n',
        root+'/t45.gld': b'fn t45() -> int { return 45 }\n',
        root+'/t46.gld': b'fn t46() -> int { return 46 }\n',
        root+'/t47.gld': b'fn t47() -> int { return 47 }\n',
        root+'/t48.gld': b'fn t48() -> int { return 48 }\n',
        root+'/t49.gld': b'fn t49() -> int { return 49 }\n',
        root+'/t50.gld': b'fn t50() -> int { return 50 }\n',
        root+'/t51.gld': b'fn t51() -> int { return 51 }\n',
        root+'/t52.gld': b'fn t52() -> int { return 52 }\n',
        root+'/t53.gld': b'fn t53() -> int { return 53 }\n',
        root+'/t54.gld': b'fn t54() -> int { return 54 }\n',
        root+'/t55.gld': b'fn t55() -> int { return 55 }\n',
        root+'/t56.gld': b'fn t56() -> int { return 56 }\n',
        root+'/t57.gld': b'fn t57() -> int { return 57 }\n',
        root+'/t58.gld': b'fn t58() -> int { return 58 }\n',
        root+'/t59.gld': b'fn t59() -> int { return 59 }\n',
        root+'/t60.gld': b'fn t60() -> int { return 60 }\n',
        root+'/t61.gld': b'fn t61() -> int { return 61 }\n',
        root+'/t62.gld': b'fn t62() -> int { return 62 }\n',
        root+'/t63.gld': b'fn t63() -> int { return 63 }\n',
        root+'/t64.gld': b'fn t64() -> int { return 64 }\n',
        root+'/t65.gld': b'fn t65() -> int { return 65 }\n',
        root+'/t66.gld': b'fn t66() -> int { return 66 }\n',
        root+'/t67.gld': b'fn t67() -> int { return 67 }\n',
        root+'/t68.gld': b'fn t68() -> int { return 68 }\n',
        root+'/t69.gld': b'fn t69() -> int { return 69 }\n',
        root+'/t70.gld': b'fn t70() -> int { return 70 }\n',
        root+'/dup.gld': b'fn dup() -> int { return 99 }\n',
    }
    files['assets/dup.gld'] = b'fn dup() -> int { return 99 }\n'
    files[root+'/empty.gld'] = b''
    files[root+'/src/notes.gld'] = b'fn notes() -> int { return 1 }\n'
    stub_a = pe('a.exe', payload, 'a', True)
    stub_b = pe('b.exe', payload, 'b', True)
    (out/'stub_a.exe').write_bytes(stub_a)
    (out/'stub_b.exe').write_bytes(stub_b)
    big_exe = pe('child_big.exe', big_payload, 'big', False)
    (out/'child_big.exe').write_bytes(big_exe)
    (out/'assets.bin').write_bytes(bytes(range(256))*400)
    records = []
    def snap(name, extra_files=None, extra_dirs=None, faults=None, check=None,
             absent=None, args=None, status=None, exit_code=None, case=None,
             contains=None, dup_identity=None, child_exit=None,
             child_stdout=b'', child_stderr=b''):
        fs = dict(files)
        if extra_files: fs.update(extra_files)
        ds = ['tmp_bench/windows_driver', 'tmp_bench/windows_driver/project',
              'tmp_bench/windows_driver/project/src',
              'assets', 'assets/deeply', 'assets/deeply/nested',
              'assets/deeply/nested/d2', 'assets/deeply/nested/d3']
        ds.extend(extra_dirs or [])
        record = {
            'name': name,
            'case': case or name,
            'file': 't.exe',
            'args': args or snap_args(root, root+'/bundle.bin'),
            'files': fs,
            'dirs': ds,
            'exit': 0,
            'stdout': b'',
            'check_files': check or {},
            'contains': contains or {},
            'absent_files': absent or [],
            'dup_identity': dup_identity or [],
        }
        if child_exit is not None: record['child_exit'] = child_exit
        if child_stdout: record['child_stdout'] = child_stdout
        if child_stderr: record['child_stderr'] = child_stderr
        # stderr_path is only checked when the driver reaches the capture stage
        # (successful run-ready); early-failure scenarios never create it.
        if args and args[0] == 'run-ready' and status and status.startswith('driver status 0'):
            record['stderr_path'] = args[10]
        if faults: record['faults'] = faults
        if status is not None:
            record['status'] = status
            if exit_code is None: exit_code = 1
        if exit_code is not None: record['exit'] = exit_code
        # Default status is the success line, only for scenarios that succeed;
        # usage errors (exit 64) print no status line at all.
        if 'status' not in record and record['exit'] == 0:
            record['status'] = 'driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1'
        records.append(record)
        return record
    def snap_fail(name, status, exit_code=1, faults=None, extra_files=None,
                  check=None, absent=None, args=None, contains=None):
        return snap(name, extra_files=extra_files, faults=faults, check=check,
                    absent=absent, args=args, status=status, exit_code=exit_code,
                    contains=contains)
    snap('snapshot_success', case='snapshot_success',
         contains={root+'/bundle.bin': files[src+'/a.gld'],
                   root+'/map.bin': b'GLDMAP1\x00'})
    snap('snapshot_collision', case='collision',
         extra_files={root+'/bundle.bin': b'occupied'},
         status='driver status -17 phase 4 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_missing_file',
         absent=[src+'/a.gld'],
         status='driver status -2 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_missing_dir',
         args=snap_args(root, root+'/nodir/bundle.bin'),
         status='driver status -2 phase 4 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_invalid_utf8',
         extra_files={root+'/src/entry.gld': b'import "\xff\xfe\x80 broken"\n'},
         status='driver status -84 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_nul_in_path',
         extra_files={root+'/src/entry.gld': b'import "a\x00b.gld"\n'},
         status='driver status -22 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_identity_dedup',
         extra_files={root+'/dup_entry.gld': b'import "dup.gld"\nimport "dup2.gld"\n',
                      root+'/dup2.gld': files[root+'/dup.gld']},
         dup_identity=[root+'/dup.gld', root+'/dup2.gld'],
         args=snap_args(root, root+'/bundle.bin', entry=root+'/dup_entry.gld'),
         contains={root+'/bundle.bin': files[root+'/dup.gld'],
                   root+'/map.bin': b'GLDMAP1\x00'})
    snap('snapshot_dir_removed',
         extra_files={root+'/bundle.bin': b'occupied'},
         faults={'remove': 1},
         status='driver status -17 phase 4 completed 0 cleanup -2 diagnostic 0 wait -1')
    snap('snapshot_capacity',
         faults={'alloc': {'skip': 1, 'count': 1}},
         status='driver status -12 phase 2 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_disk_full',
         faults={'write': 1},
         status='driver status -28 phase 4 completed 0 cleanup 0 diagnostic 0 wait -1')
    snap('snapshot_exhaustion', case='exhaustion',
         faults={'alloc': {'skip': 1, 'count': 256}},
         status='driver status -12 phase 2 completed 0 cleanup 0 diagnostic 0 wait -1',
         absent=[root+'/bundle.bin', root+'/map.bin'])
    snap('snapshot_large',
         contains={root+'/bundle.bin': files[src+'/a.gld'],
                   root+'/map.bin': b'GLDMAP1\x00'})
    snap('snapshot_empty_file')
    capture = bytes((i % 256) for i in range(81920))

    def ready(name, child_files, status, exit_code, check=None, absent=None,
              case=None, child_exit=37, child_stdout=capture, child_stderr=b'',
              ready_exe=None, faults=None):
        return snap(name, case=case, extra_files=child_files, status=status,
                    exit_code=exit_code, check=check, absent=absent,
                    child_exit=child_exit, child_stdout=child_stdout,
                    child_stderr=child_stderr, faults=faults,
                    args=run_args(root, root+'/src/entry.gld',
                                  ready_exe or root+'/child.exe',
                                  root+'/exec-stage', root+'/exec',
                                  'tmp_bench/windows_driver/stdout.bin',
                                  'tmp_bench/windows_driver/stderr.bin'))

    ready('run_ready_full', case='run_ready_full',
          child_files={root+'/child.exe': stub_a, root+'/ready-b.exe': stub_b},
          status='driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 37',
          exit_code=37,
          check={root+'/exec': stub_a,
                 'tmp_bench/windows_driver/stdout.bin': capture},
          absent=[root+'/exec-stage'])
    ready('run_ready_large_child',
          child_files={root+'/child.exe': big_exe},
          status='driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 37',
          exit_code=37,
          check={root+'/exec': big_exe,
                 'tmp_bench/windows_driver/stdout.bin': capture},
          absent=[root+'/exec-stage'])
    ready('run_ready_collision',
          child_files={root+'/child.exe': stub_a, root+'/exec': b'occupied'},
          status='driver status -17 phase 6 completed 3 cleanup 0 diagnostic 0 wait -1',
          exit_code=1,
          check={root+'/exec': b'occupied'})
    ready('run_ready_missing_child',
          child_files={},
          status='driver status -2 phase 6 completed 3 cleanup 0 diagnostic 0 wait -1',
          exit_code=1,
          absent=[root+'/exec'])
    ready('run_ready_invalid_child',
          child_files={root+'/child.exe': b'not a PE'},
          status='driver status -8 phase 8 completed 15 cleanup 0 diagnostic 0 wait -1',
          exit_code=1,
          check={root+'/exec': b'not a PE',
                 'tmp_bench/windows_driver/stdout.bin': b''})
    ready('run_ready_child_source',
          child_files={root+'/child.exe': entry_text},
          status='driver status -8 phase 8 completed 15 cleanup 0 diagnostic 0 wait -1',
          exit_code=1,
          check={root+'/exec': entry_text,
                 'tmp_bench/windows_driver/stdout.bin': b''})
    ready('run_ready_open_failure',
          child_files={root+'/child.exe': stub_a},
          faults={'open': 1},
          status='driver status -2 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1',
          exit_code=1,
          child_stdout=b'', child_stderr=b'')
    # path-targeted open fault on the ready executable (read-open at phase 6)
    snap('run_ready_open_failure_path',
         extra_files={root+'/child.exe': stub_a},
         faults={'open': {'paths': [root+'/child.exe'], 'count': 1}},
         status='driver status -2 phase 6 completed 3 cleanup 0 diagnostic 0 wait -1',
         exit_code=1,
         args=run_args(root, root+'/src/entry.gld', root+'/child.exe',
                       root+'/exec-stage', root+'/exec',
                       'tmp_bench/windows_driver/stdout.bin',
                       'tmp_bench/windows_driver/stderr.bin'))
    # Usage errors: the driver returns 64 before printing any status line.
    snap('usage_too_few', args=['snapshot'], exit_code=64)
    snap('usage_bad_mode', args=['snapshotx']+snap_args(root, root+'/bundle.bin'), exit_code=64)
    snap('usage_too_many',
         args=['snapshot', root, 'stage-x', root+'/bundle.bin', 'stage-m',
               root+'/map.bin', 'extra'], exit_code=64)
    def encode(value):
        if isinstance(value, bytes):
            return __import__('base64').b64encode(value).decode()
        if isinstance(value, dict):
            return {k: encode(v) for k, v in value.items()}
        if isinstance(value, list):
            return [encode(v) for v in value]
        return value
    (out/'manifest.json').write_text(json.dumps({
        'schema': 'golda.windows-driver.images.v1',
        'records': [encode(r) for r in records],
    }, indent=2, sort_keys=True)+'\n')
    manifest = json.loads((out/'manifest.json').read_text())
    for record in manifest['records']:
        payload = sum(len(__import__('base64').b64decode(v)) for v in record['files'].values())
        print('%-30s files=%d bytes=%d' % (record['name'], len(record['files']), payload))
    print(json.dumps({'images': len(manifest['records']),
                      'sha256': hashlib.sha256(json.dumps(manifest, sort_keys=True).encode()).hexdigest()},
                     sort_keys=True))


if __name__ == '__main__':
    main()
