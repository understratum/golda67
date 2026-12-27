#!/usr/bin/env python3
"""Regression checks for the stage-1 Linux inventory and pinned UAPI snapshot."""
import importlib.util
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('linux_syscall_inventory', ROOT / 'tools/linux_syscall_inventory.py')
inventory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(inventory)


class LinuxInventoryTests(unittest.TestCase):
    def setUp(self):
        self.snapshot = json.loads((ROOT / 'docs/LINUX_UAPI_6_1_174_SYSCALLS.json').read_text())
        self.golda = {n: (x, g) for n, x, g in inventory.catalog()}

    def test_table_is_current_and_covers_every_name(self):
        rendered = inventory.render()
        self.assertEqual((ROOT / 'docs/LINUX_SYSCALL_INVENTORY.md').read_text(), rendered)
        names = set(self.golda)
        for arch in ('x86_64', 'aarch64', 'riscv64'):
            names.update(self.snapshot[arch])
        self.assertEqual(sum(line.startswith('| `') for line in rendered.splitlines()), len(names))
        for name in names:
            self.assertEqual(rendered.count(f'| `{name}` |'), 1, name)

    def test_pinned_tables_and_architecture_differences(self):
        s = self.snapshot
        self.assertEqual(s['version'], '6.1.174')
        self.assertEqual([len(s[a]) for a in ('x86_64', 'aarch64', 'riscv64')], [362, 306, 306])
        self.assertEqual(s['x86_64_ni'], ['_SYSCTL'])
        self.assertEqual(s['aarch64']['RENAMEAT'], 38)
        self.assertNotIn('RENAMEAT', s['riscv64'])
        self.assertEqual(s['riscv64']['RISCV_FLUSH_ICACHE'], 259)
        self.assertNotIn('RISCV_FLUSH_ICACHE', self.golda)
        self.assertEqual(self.golda['CLONE3'], (435, -1))
        self.assertEqual(s['aarch64']['CLONE3'], 435)
        self.assertEqual(s['riscv64']['FSTAT'], 80)
        differences = {}
        for arch in ('x86_64', 'aarch64', 'riscv64'):
            index = 0 if arch == 'x86_64' else 1
            names = set(s[arch]) | set(self.golda)
            differences[arch] = {n for n in names if s[arch].get(n, -1) != self.golda.get(n, (-1, -1))[index]}
        self.assertEqual(differences['x86_64'], set())
        common = {'CLONE3', 'FSTAT', 'GETRLIMIT', 'MEMFD_SECRET', 'NEWFSTATAT', 'SETRLIMIT'}
        self.assertEqual(differences['aarch64'], common | {'RENAMEAT'})
        self.assertEqual(differences['riscv64'], common | {'RISCV_FLUSH_ICACHE'})

    def test_every_x86_name_has_one_explicit_action(self):
        plans = inventory.decisions()
        groups = [set(inventory.PATHS), set(inventory.DEFERRED), set(plans)]
        self.assertEqual(set.union(*groups), set(self.golda))
        for index, group in enumerate(groups):
            for other in groups[index + 1:]:
                self.assertFalse(group & other)
        self.assertTrue(all(status in ('P', 'D') and reason.strip()
                            for status, reason in plans.values()))
        # Stage 14 moved the timestamp/openat2/setter/futex surfaces from
        # proposals to found paths; they must now be explicit W/H rows.
        for name in ('FUTEX', 'FUTEX_WAITV', 'UTIME', 'UTIMES', 'FUTIMESAT',
                     'UTIMENSAT', 'OPENAT2', 'SETPGID', 'SETSID', 'SETPRIORITY',
                     'SETRLIMIT', 'READAHEAD', 'PIDFD_GETFD'):
            self.assertEqual(inventory.PATHS[name][0], 'W', name)
            self.assertNotIn(name, plans)
        self.assertEqual(inventory.PATHS['EXECVEAT'][0], 'H')
        self.assertNotIn('EXECVEAT', plans)
        self.assertEqual(plans['CLONE3'][0], 'D')
        self.assertEqual(plans['ACCEPT'][0], 'D')
        self.assertIn('accept4', inventory.DETAILS['ACCEPT'])
        self.assertIn('ppoll', inventory.DETAILS['POLL'])
        self.assertEqual(inventory.PATHS['OPENAT'][0], 'W')
        self.assertEqual(inventory.PATHS['FORK'][0], 'H')
        self.assertEqual(inventory.PATHS['PIPE2'][0], 'W')
        for name in ('DUP3', 'PREAD64', 'PWRITE64', 'READV', 'WRITEV', 'FSYNC', 'FDATASYNC'):
            self.assertEqual(inventory.PATHS[name][0], 'W', name)
        self.assertEqual(inventory.PATHS['DUP'][0], 'H')
        self.assertEqual(inventory.PATHS['PIPE'][0], 'H')
        self.assertIn('| `RISCV_FLUSH_ICACHE` | — | — | 259† | X |', inventory.render())
        self.assertFalse(any(line.split('|')[5].strip() == '?'
                             for line in inventory.render().splitlines() if line.startswith('| `')))

    def test_curated_paths_link_to_actual_syscalls_and_tests(self):
        self.assertTrue(set(inventory.PATHS) <= set(self.golda))
        self.assertEqual(inventory.PATHS['MMAP'][2], 'pages + x86 others')
        for filename in ('std_os_linux_tests.rs', 'page_mapping_runtime_tests.rs',
                         'directory_runtime_tests.rs', 'process_runtime_tests.rs',
                         'scheduler_runtime_regression_tests.rs'):
            self.assertTrue((ROOT / 'tests' / filename).is_file(), filename)
        self.assertIn('sys_ni_syscall', inventory.render())


if __name__ == '__main__':
    unittest.main()
