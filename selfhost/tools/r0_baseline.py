#!/usr/bin/env python3
"""Temporary B0 R0 runner (Python stdlib); retire into Golda at R10/R11.
Never changes compiler options to bypass mandatory verifiers. Raw receipts stay ignored.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
ANSI = re.compile(r'\x1b\[[0-9;]*m')


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--output', default='tmp_bench/r0')
    ap.add_argument('--cargo', default=os.environ.get('CARGO', 'cargo'))
    ap.add_argument('--summary', help='Optional compact JSON receipt outside the measured source directories (e.g. docs/GOLDA_R0_BASELINE.json)')
    ap.add_argument('--capabilities', default='selfhost/r0/capabilities.json', help='Versioned capability expectations; historical R0 stays frozen')
    ap.add_argument('--no-build-tests', action='store_true', help='Discovery only; NOT a full baseline')
    args = ap.parse_args()
    os.chdir(ROOT)
    out = Path(args.output).resolve()
    out.mkdir(parents=True, exist_ok=True)
    records = []
    def source_hashes():
        result={str(p.relative_to(ROOT)):digest(p) for folder in ['src','tests','runtime','benchmarks','examples','selfhost']
                for p in sorted((ROOT/folder).rglob('*')) if p.is_file()
                and p.suffix in {'.rs','.gld','.py','.sh','.ps1','.c','.s','.json','.txt'}
                and not any(x in p.parts for x in ['__pycache__','bin'])}
        for p in ['Cargo.toml','Cargo.lock','.cargo/config.toml']:
            result[p]=digest(ROOT/p)
        return result
    initial_hashes=source_hashes()
    env = dict(os.environ)
    cargo = str(Path(args.cargo).resolve()) if '/' in args.cargo else args.cargo
    if '/' in cargo:
        env['PATH'] = str(Path(cargo).parent) + os.pathsep + env.get('PATH', '')
    env.setdefault('RUSTFLAGS', '-C linker=cc -C linker-features=-lld')
    env.setdefault('RUST_MIN_STACK', '16777216')

    def run(label, argv, expected=0, timeout=180, cwd=ROOT, extra=None):
        started = time.monotonic_ns()
        try:
            p = subprocess.run(list(map(str, argv)), cwd=cwd, env=env, capture_output=True,
                               text=True, errors='replace', timeout=timeout)
            code, stdout, stderr = p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired as e:
            code, stdout, stderr = None, str(e.stdout or ''), str(e.stderr or '')
        except OSError as e:
            code, stdout, stderr = None, '', str(e)
        rec = dict(id=label, argv=list(map(str, argv)), cwd=str(cwd), exit=code,
                   expected_exit=expected, elapsed_ns=time.monotonic_ns()-started,
                   stdout=stdout, stderr=stderr, passed=code == expected)
        if extra:
            rec.update(extra)
        records.append(rec)
        (out / (label + '.json')).write_text(json.dumps(rec, ensure_ascii=False, indent=2)+'\n')
        print(('PASS' if rec['passed'] else 'FAIL'), label, code, flush=True)
        return rec

    def amend(rec, **checks):
        rec['checks'] = checks
        rec['passed'] = rec['passed'] and all(checks.values())
        (out / (rec['id']+'.json')).write_text(json.dumps(rec, ensure_ascii=False, indent=2)+'\n')

    run('rustc-version', ['rustc', '-Vv'])
    run('cargo-version', [cargo, '-V'])
    if not args.no_build_tests:
        for profile in ['debug', 'release']:
            flags = ['--release'] if profile == 'release' else []
            for verb, tail in [('build', ['--bins', '--examples']), ('test', [])]:
                r = run(profile+'-'+verb, [cargo, verb, *flags, *tail], timeout=1800)
                if verb == 'test':
                    counts = [list(map(int, m)) for m in re.findall(
                        r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', r['stdout'])]
                    amend(r, test_summary_present=bool(counts), no_failed_or_ignored=bool(counts) and all(b == c == 0 for a,b,c in counts))
                    r['test_totals'] = dict(zip(['passed','failed','ignored'], map(sum, zip(*counts)))) if counts else {}
                if not r['passed']:
                    (out/'FAILED.json').write_text(json.dumps(r, indent=2))
                    return 1
    exe = ROOT/'target/debug/golda'
    release = ROOT/'target/release/golda'
    if not exe.exists():
        raise SystemExit('Missing debug binary; run build first')
    fixture = ROOT/'selfhost/r0/probes/constant_target.gld'
    cli = [
        ('help', ['--help'], 0), ('version', ['version'], 0), ('cpu', ['cpu'], 0),
        ('std', ['std'], 0), ('std-fs', ['std','fs'], 0), ('std-process', ['std','process'], 0),
        ('verify-ll1', ['verify-ll1'], 0), ('prove', ['prove'], 0), ('fuzz', ['fuzz','32'], 0),
        ('check', ['check',fixture], 0), ('inspect', ['inspect',fixture], 0),
        ('mca', ['mca',fixture], 0), ('disasm', ['disasm',fixture], 0),
        ('futamura', ['futamura',fixture], 0), ('run', ['run',fixture], 7),
        ('unknown', ['not-a-command'], 1), ('missing-input', ['build'], 1),
        ('bad-option', ['build',fixture,'--definitely-invalid'], 1),
        ('bad-target', ['build',fixture,'--target','not-a-target'], 1),
        ('implicit-run', [fixture], 7), ('version-alias', ['-V'], 0),
        ('ll1-alias', ['--verify-ll1'], 0), ('cpu-alias', ['--cpu-info'], 0),
        ('symbols', ['build','-g',fixture,'-o','symbols'], 0),
        ('native-profile', ['run','-native',fixture], 7),
        ('native-profile-alias', ['run','--native',fixture], 7),
        ('cpu-target-equals', ['build','--cpu=x86-64','--target=linux-x86_64',fixture,'-o','equals'], 0),
        ('cpu-target-spaced', ['build','--cpu','x86-64','--target','linux-x86_64',fixture,'--output','spaced'], 0),
        ('pgo', ['build',fixture,'--pgo',ROOT/'selfhost/r0/fixtures/pgo.txt','-o','pgo'], 0),
        ('pgo-equals', ['build',fixture,'--pgo='+str(ROOT/'selfhost/r0/fixtures/pgo.txt'),'-o','pgo-equals'], 0),
        ('disasm-fn', ['disasm',fixture,'--fn','main'], 0),
        ('disasm-fn-equals', ['disasm',fixture,'--fn=main'], 0),
        ('test-filter', ['test',ROOT/'selfhost/r0/probes/native_tests.gld','--filter','narrow'], 0),
        ('test-filter-equals', ['test',ROOT/'selfhost/r0/probes/native_tests.gld','--filter=narrow'], 0),
        ('test-filter-positional', ['test','narrow',ROOT/'selfhost/r0/probes/native_tests.gld'], 0),
        ('missing-file', ['build',ROOT/'selfhost/r0/fixtures/absent.gld'], 1),
    ]
    for profile, binary in [('debug',exe), ('release',release)]:
        if not binary.exists():
            continue
        for name, argv, expected in cli:
            with tempfile.TemporaryDirectory(prefix='golda-r0-cli-') as d:
                run(profile+'-cli-'+name, [binary,*argv], expected=expected, cwd=d)
    capability_path = Path(args.capabilities)
    if capability_path.is_absolute() or '..' in capability_path.parts:
        raise SystemExit('Capabilities must be a repository-relative path')
    config = json.loads((ROOT/capability_path).read_text())
    for case in config['cases']:
        for tier in case['tiers']:
            label = 'cap-'+case['id']+'-'+tier
            with tempfile.TemporaryDirectory(prefix='golda-r0-cap-') as d:
                source = ROOT/case['source']
                binary = Path(d)/'probe'
                verb = 'test' if case['expect'] == 'native_tests' else 'build'
                r = run(label, [exe,verb,'-'+tier,source,'-o',binary],
                        expected=1 if case['expect']=='reject' else 0, cwd=d,
                        extra={'classification':case['classification'], 'blocker':case.get('blocker')})
                if case['expect'] == 'reject':
                    text = ANSI.sub('', r['stdout']+r['stderr'])
                    amend(r, diagnostic=case['diagnostic'] in text, detail=case.get('contains','') in text)
                elif case['expect'] == 'native_tests':
                    amend(r, tests_executed=f"{case['test_count']} passed; 0 failed" in r['stdout'])
                elif r['passed']:
                    native = run(label+'-native', [binary], expected=case['native_exit'], cwd=d)
                    if 'artifact' in case:
                        a = case['artifact']; path = Path(d)/a['path']
                        amend(native, artifact=path.is_file() and path.read_text() == a['text'])
    targets = ['linux-x86_64','windows-x86_64','linux-aarch64','linux-riscv64']
    for target in targets:
        for case in ['constant_target','scalar_target','view_target']:
            for tier in ['O0','O1','O2','O3']:
                expected = 1 if target in targets[2:] and case != 'constant_target' else 0
                with tempfile.TemporaryDirectory(prefix='golda-r0-target-') as d:
                    dest = Path(d)/'probe'
                    r = run('target-'+target+'-'+case+'-'+tier,
                            [exe,'build','-'+tier,'--target',target,ROOT/f'selfhost/r0/probes/{case}.gld','-o',dest],
                            expected=expected, cwd=d, extra={'execution':'native' if target==targets[0] else 'not_executed'})
                    if expected:
                        amend(r, diagnostic='E0902' in r['stderr'])
                    elif dest.exists():
                        data=dest.read_bytes()
                        machine=int.from_bytes(data[18:20],'little') if data[:4]==b'\x7fELF' else None
                        amend(r, magic=data[:2]==(b'MZ' if target==targets[1] else b'\x7fE'),
                              machine=machine=={'linux-x86_64':62,'windows-x86_64':None,'linux-aarch64':183,'linux-riscv64':243}[target])
                        if target==targets[0]:
                            run(r['id']+'-native',[dest],expected=5 if case=='view_target' else 7,cwd=d)
    for source in sorted((ROOT/'examples').glob('[0-9][0-9]_*.gld')):
        with tempfile.TemporaryDirectory(prefix='golda-r0-example-') as d:
            run('example-'+source.stem,[exe,'build','-O3',source,'-o',Path(d)/'probe'],cwd=d)
    for number in ['14','15']:
        source=next((ROOT/'examples').glob(number+'_*.gld'))
        for tier in ['O0','O1','O2','O3']:
            with tempfile.TemporaryDirectory(prefix='golda-r0-tests-') as d:
                r=run('example-tests-'+number+'-'+tier,[exe,'test','-'+tier,source,'-o',Path(d)/'tests'],cwd=d)
                amend(r, executed=bool(re.search(r'test result: ok\. [1-9][0-9]* passed; 0 failed',r['stdout'])))
    for number in ['16','17']:
        source=next((ROOT/'examples').glob(number+'_*.gld'))
        for tier in ['O0','O1','O2','O3']:
            with tempfile.TemporaryDirectory(prefix='golda-r0-native-') as d:
                run('example-native-'+number+'-'+tier,[exe,'run','-'+tier,source],cwd=d)
    run('r0-harness-tests',[sys.executable,'-m','unittest','discover','-s','selfhost/tools','-p','test_*.py'])
    run('inventory-check',[sys.executable,'selfhost/tools/rewrite_inventory.py','--check'])
    run('python-harness-tests',[sys.executable,'-m','unittest','discover','-s','benchmarks','-p','test_*.py'])
    bench = ROOT/'target/release/examples/safety_pipeline_bench'
    if bench.exists():
        r=run('pipeline-benchmark',[bench],timeout=600)
        (out/'pipeline.csv').write_text(r['stdout'])
        amend(r, samples=len(r['stdout'].splitlines())==727)
    hashes=source_hashes()
    stable_sources=hashes==initial_hashes
    summary = dict(capability_config=capability_path.as_posix(),schema='golda.r0.receipt.v1',created_utc=__import__('datetime').datetime.now(__import__('datetime').timezone.utc).isoformat(),
                   full_build_tests=not args.no_build_tests, environment=dict(platform=platform.platform(),python=sys.version,
                   rustflags=env['RUSTFLAGS'],rust_min_stack=env['RUST_MIN_STACK']),
                   binaries={str(p.relative_to(ROOT)):digest(p) for p in [exe,release] if p.exists()},
                   source_hashes=hashes, stable_sources=stable_sources, records=records, passed=stable_sources and all(r['passed'] for r in records),
                   limitations='Observed expected blockers are NOT implemented capabilities. Non-x86 targets are image/diagnostic checks only.')
    (out/'receipt.json').write_text(json.dumps(summary,ensure_ascii=False,indent=2)+'\n')
    if args.summary:
        import csv
        import io
        import statistics
        grouped={}
        bench_record=next((r for r in records if r['id']=='pipeline-benchmark'),None)
        for row in csv.DictReader(io.StringIO(bench_record['stdout'] if bench_record else '')):
            grouped.setdefault((row['case'],row['tier'],row['state']),[]).append(row)
        measurements=[]
        for (case,tier,state),rows in sorted(grouped.items()):
            ns=sorted(int(r['pipeline_ns']) for r in rows)
            measurements.append(dict(case=case,tier=tier,state=state,samples=len(ns),
                median_pipeline_ns=statistics.median(ns),p95_pipeline_ns=ns[__import__('math').ceil(len(ns)*0.95)-1],
                max_process_peak_rss_kib=max(int(r['process_peak_rss_kib']) for r in rows),
                code_bytes=sorted(set(int(r['code_bytes']) for r in rows))))
        compact={k:v for k,v in summary.items() if k!='records'}
        compact.update(schema='golda.r0.summary.v1',raw_receipt_sha256=digest(out/'receipt.json'),
                       benchmarks=measurements,records=[{**{k:v for k,v in r.items() if k not in ['stdout','stderr']},
                       'stdout_sha256':hashlib.sha256(r['stdout'].encode()).hexdigest(),
                       'stderr_sha256':hashlib.sha256(r['stderr'].encode()).hexdigest()} for r in records])
        dest=Path(args.summary).resolve()
        if dest.is_relative_to(ROOT) and dest.relative_to(ROOT).parts[0] in ['src','tests','runtime','benchmarks','examples','selfhost']:
            raise SystemExit('Summary must not mutate the measured source directories')
        dest.parent.mkdir(parents=True,exist_ok=True)
        dest.write_text(json.dumps(compact,ensure_ascii=False,indent=2)+'\n')
    print('TOTAL',len(records),'FAILED',sum(not r['passed'] for r in records),flush=True)
    return 0 if summary['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
