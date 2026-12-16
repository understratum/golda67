#!/usr/bin/env python3
"""Temporary B0 Windows-native memory gate. Fail closed on a non-Windows host.
Run on an actual Windows x86-64 runner; never turn PE export/emulation into PASS.
Retire Python/Cargo orchestration at R10/R11. No production runtime dependency.
"""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]


def validate_native_output(exit_code, stdout, manifest, stable):
    records = manifest.get('records', [])
    markers = re.findall(r'\bWINDOWS_NATIVE_PASS (\S+)$', stdout, re.M)
    checks = dict(exit=exit_code == 0,
                  native_tests_executed='test result: ok. 3 passed; 0 failed; 0 ignored' in stdout,
                  manifest_schema=manifest.get('schema') == 'golda.windows-memory.images.v1',
                  native_target=manifest.get('native_windows_host') is True,
                  expected_cases=len(records) == 56,
                  every_native_image=len(markers) == 56 and len(set(markers)) == 56 and
                    set(markers) == {r['name'] for r in records},
                  stable_sources=stable)
    return checks


def failure_annotation(exit_code, stdout, stderr):
    """Bounded Actions annotation so failure evidence survives unavailable logs.

    The full, unmodified logs remain in the normal job output/artifact. Escape
    workflow-command control characters so test output cannot forge commands.
    """
    detail = f"native memory gate exit {exit_code}\nstdout tail:\n{stdout[-2500:]}\nstderr tail:\n{stderr[-2500:]}"
    return '::error::' + detail.replace('%', '%25').replace('\r', '%0D').replace('\n', '%0A')


def main():
    if sys.platform != 'win32' or platform.machine().lower() not in ('amd64', 'x86_64'):
        print('NATIVE_WINDOWS_REQUIRED: this gate cannot pass on a non-Windows-x86-64 host', file=sys.stderr)
        return 2
    os.chdir(ROOT)
    out = ROOT/'tmp_bench/windows_memory'
    out.mkdir(parents=True, exist_ok=True)
    tracked = [*sorted((ROOT/'src').glob('*.rs')),
               ROOT/'tests/windows_memory_tests.rs', ROOT/'tests/support/windows_pe.rs', ROOT/'tests/recoverable_allocator_tests.rs',
               ROOT/'runtime/host/try_owned_buffer.gld', ROOT/'selfhost/r1/windows/memory_probe.gld',
               ROOT/'selfhost/tools/windows_memory_native_gate.py', ROOT/'Cargo.toml', ROOT/'Cargo.lock']
    digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    hashes = {str(p.relative_to(ROOT)).replace('\\','/'): digest(p) for p in tracked}
    argv = ['cargo', 'test', '--test', 'windows_memory_tests', '--', '--nocapture']
    process = subprocess.run(argv, capture_output=True, text=True, errors='replace', timeout=1800)
    (out/'native-stdout.log').write_text(process.stdout)
    (out/'native-stderr.log').write_text(process.stderr)
    print(process.stdout, end='')
    print(process.stderr, end='', file=sys.stderr)
    manifest_path = out/'images/manifest.json'
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
    records = manifest.get('records', [])
    markers = re.findall(r'\bWINDOWS_NATIVE_PASS (\S+)$', process.stdout, re.M)
    checks = validate_native_output(process.returncode, process.stdout, manifest,
                                    all(digest(ROOT/p) == h for p,h in hashes.items()))
    image_records = []
    for record in records:
        assert Path(record['file']).name == record['file']
        image_records.append(dict(record, sha256=digest(out/'images'/record['file']),
                                  passed=record['name'] in markers))
    receipt = dict(schema='golda.windows-memory.native.v1', scope='Memory foundation only; NOT Windows host I/O/driver parity',
                   native_windows=True, platform=platform.platform(), machine=platform.machine(),
                   rustc=subprocess.run(['rustc','-Vv'],capture_output=True,text=True,check=True).stdout,
                   argv=argv, checks=checks, source_hashes=hashes, records=image_records,
                   passed=all(checks.values()))
    (out/'native.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('WINDOWS MEMORY NATIVE', 'PASS' if receipt['passed'] else 'FAIL', checks)
    if not receipt['passed'] and os.environ.get('GITHUB_ACTIONS') == 'true':
        print(failure_annotation(process.returncode, process.stdout, process.stderr))
    return 0 if receipt['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
