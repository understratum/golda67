#!/usr/bin/env python3
"""Extract pinned Linux 6.1.174 syscall names/numbers for the inventory.

Pass a directory containing the original tree paths listed in FILES. Requires
cc's preprocessor. The four file hashes are pinned so a partial/different kernel
cannot silently change the snapshot. No network access is performed here.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / 'docs/LINUX_UAPI_6_1_174_SYSCALLS.json'
FILES = {
    'arch/x86/entry/syscalls/syscall_64.tbl': '61b2634e4ba89e861ed2447ea0630014e8c5a19958a2b61d4ad70a315052b028',
    'include/uapi/asm-generic/unistd.h': 'ff11274dc3d4c79f451bf8365a63ab881e639d153050939294cb9c195f78e30d',
    'arch/arm64/include/uapi/asm/unistd.h': 'a1d29b1442eab1f7fc50184df7ad7271c9d48fa1dabd0e413e88017a26a245cc',
    'arch/riscv/include/uapi/asm/unistd.h': '5e39cd440e3dec860d5ea3e3fbcbf1b56f8d1ad6f6359ea7302275be3f643fa5',
}


def extract(root: Path) -> dict:
    for name, expected in FILES.items():
        actual = hashlib.sha256((root / name).read_bytes()).hexdigest()
        if actual != expected:
            raise ValueError(f'{name}: unexpected SHA256 {actual}')
    x86, ni = {}, []
    for line in (root / 'arch/x86/entry/syscalls/syscall_64.tbl').read_text().splitlines():
        fields = line.split()
        if len(fields) >= 3 and fields[0].isdigit() and fields[1] in ('common', '64'):
            name = fields[2].upper()
            if name in x86:
                raise ValueError(f'duplicate x86 name {name}')
            x86[name] = int(fields[0])
            if len(fields) > 3 and fields[3] == 'sys_ni_syscall':
                ni.append(name)
    result = {'version': '6.1.174', 'files_sha256': FILES,
              'x86_64': dict(sorted(x86.items())), 'x86_64_ni': sorted(ni)}
    with tempfile.TemporaryDirectory(prefix='golda-uapi-') as tmp:
        shim = Path(tmp) / 'asm/bitsperlong.h'
        shim.parent.mkdir()
        shim.write_text('#define __BITS_PER_LONG 64\n')
        for arch, output_name in [('arm64', 'aarch64'), ('riscv', 'riscv64')]:
            output = subprocess.run(['cc', '-E', '-dM', '-I', tmp, '-I', str(root / 'include/uapi'),
                                     '-x', 'c', str(root / f'arch/{arch}/include/uapi/asm/unistd.h')],
                                    check=True, capture_output=True, text=True).stdout
            macros = dict(re.findall(r'^#define (__NR\w+) (.+)$', output, re.M))
            def value(key: str, seen: tuple[str, ...] = ()) -> int:
                if key in seen:
                    raise ValueError(f'cyclic macro {key}')
                expression = re.sub(r'\b__NR\w+\b', lambda m: str(value(m[0], (*seen, key))), macros[key])
                if not re.fullmatch(r'[\d\s()+\-]+', expression):
                    raise ValueError(f'unsupported expression: {key}={expression}')
                return int(eval(expression, {'__builtins__': {}}, {}))
            names = {k[5:].upper(): value(k) for k in macros
                     if k.startswith('__NR_') and k not in ('__NR_syscalls', '__NR_arch_specific_syscall')}
            result[output_name] = dict(sorted(names.items()))
    if (len(x86), len(result['aarch64']), len(result['riscv64'])) != (362, 306, 306):
        raise ValueError('unexpected architecture table sizes')
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('linux_source', type=Path)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    snapshot = json.dumps(extract(args.linux_source), indent=2, ensure_ascii=False) + '\n'
    if args.check:
        if OUTPUT.read_text() != snapshot:
            raise SystemExit('UAPI snapshot is stale')
    else:
        OUTPUT.write_text(snapshot)


if __name__ == '__main__':
    main()
