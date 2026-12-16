#!/usr/bin/env python3
"""Temporary B0 actual-Windows handle-based directory iteration gate. Never pass PE-only/shim results.
Retire Python/Cargo into Golda at R10/R11; no production dependency.
"""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
from windows_memory_native_gate import failure_annotation

ROOT = Path(__file__).resolve().parents[2]
CASES = ('listing','bounds','open_policy','empty','many','reuse','slots',
         'alloc_refused','path_long','path_convert_failed','path_convert_mismatch','open_denied',
         'type_failed','non_disk','tag_failed','tag_inconsistent',
         'query_failed','query_partial_failure','query_unsupported',
         'bad_next_alignment','bad_next_overlap','bad_next_extent',
         'bad_name_odd','bad_name_empty','bad_name_extent','bad_name_nul','bad_name_slash',
         'bad_name_backslash','bad_name_surrogate','name_convert_failed','name_convert_mismatch',
         'close_failed','free_fatal','open_cleanup_fatal')
NATIVE = frozenset(('listing','bounds','open_policy','empty','many','reuse','slots'))
FATAL = frozenset(('free_fatal','open_cleanup_fatal'))


def validate_native_output(exit_code, stdout, manifest, stable):
    expected = {f'{case}-O{tier}-{mode}' for case in CASES for tier in range(4)
                for mode in ('normal','diagnostic')}
    native = {name for name in expected if name.rsplit('-O',1)[0] in NATIVE}
    records = manifest.get('records', [])
    names = [r.get('name') for r in records]
    markers = re.findall(r'\bWINDOWS_DIRECTORY_NATIVE_PASS (\S+)$', stdout, re.M)
    checks = dict(exit=exit_code == 0,
                  native_tests_executed='test result: ok. 3 passed; 0 failed; 0 ignored' in stdout,
                  manifest_schema=manifest.get('schema') == 'golda.windows-directory.images.v1',
                  native_target=manifest.get('native_windows_host') is True,
                  exact_images=len(names) == 272 and set(names) == expected,
                  record_contracts=all(r.get('case') in CASES and
                    r.get('native') is (r.get('case') in NATIVE) and
                    r.get('file') == str(r.get('name'))+'.exe' and
                    r.get('name') in expected and
                    str(r.get('name')).startswith(str(r.get('case'))+'-O') and
                    r.get('exit') == (103 if r.get('case') in FATAL else 0)
                    for r in records),
                  every_native_image=len(markers) == len(native) == len(set(markers)) and set(markers) == native,
                  stable_sources=stable)
    return checks


def main():
    if sys.platform != 'win32' or platform.machine().lower() not in ('amd64','x86_64'):
        print('NATIVE_WINDOWS_REQUIRED: directory gate needs an actual Windows x86-64 host',file=sys.stderr)
        return 2
    os.chdir(ROOT)
    out = ROOT/'tmp_bench/windows_directory'
    out.mkdir(parents=True,exist_ok=True)
    tracked = [*sorted((ROOT/'src').glob('*.rs')),ROOT/'tests/windows_directory_tests.rs',
               ROOT/'tests/support/windows_pe.rs',ROOT/'runtime/host/windows_directory.gld',
               ROOT/'runtime/host/windows_directory_x86.s',ROOT/'runtime/host/utf8.gld', ROOT/'runtime/host/windows_file.gld',
               ROOT/'runtime/host/windows_file_x86.s',ROOT/'selfhost/tools/generate_windows_directory.py',
               ROOT/'selfhost/r1/windows/directory_probe.gld',
               ROOT/'selfhost/tools/windows_directory_native_gate.py',ROOT/'Cargo.toml',ROOT/'Cargo.lock']
    digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    hashes = {str(p.relative_to(ROOT)).replace('\\','/'):digest(p) for p in tracked}
    argv = ['cargo','test','--test','windows_directory_tests','--','--nocapture']
    process = subprocess.run(argv,capture_output=True,text=True,errors='replace',timeout=1800)
    (out/'native-stdout.log').write_text(process.stdout)
    (out/'native-stderr.log').write_text(process.stderr)
    print(process.stdout,end='');print(process.stderr,end='',file=sys.stderr)
    manifest_path = out/'images/manifest.json'
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
    checks = validate_native_output(process.returncode,process.stdout,manifest,
                                    all(digest(ROOT/p)==h for p,h in hashes.items()))
    image_records = []
    if checks['exact_images'] and checks['record_contracts']:
        for record in manifest['records']:
            image_records.append(dict(record,sha256=digest(out/'images'/record['file']),
                                      native_executed=record['native']))
    else:
        checks['image_hashes'] = False
    receipt = dict(schema='golda.windows-directory.native.v1',native_windows=True,
                   scope='56 actual Windows directory images including Unicode, multi-chunk, EOF, retry, junction rejection, slot exhaustion/reuse; other 216 raw/fault images are shim-only, NOT native acceptance; NOT full Windows driver parity',
                   platform=platform.platform(),machine=platform.machine(),argv=argv,
                   rustc=subprocess.run(['rustc','-Vv'],capture_output=True,text=True,check=True).stdout,
                   checks=checks,source_hashes=hashes,records=image_records,passed=all(checks.values()))
    (out/'native.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('WINDOWS DIRECTORY NATIVE','PASS' if receipt['passed'] else 'FAIL',checks)
    if not receipt['passed'] and os.environ.get('GITHUB_ACTIONS') == 'true':
        print(failure_annotation(process.returncode, process.stdout, process.stderr))
    return 0 if receipt['passed'] else 1

if __name__ == '__main__': raise SystemExit(main())
