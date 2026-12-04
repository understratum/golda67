"""B0 gate negatives: stale/partial/emulated runs must never claim native PASS."""
import contextlib
import io
from unittest.mock import patch
import copy
import unittest
from windows_directory_native_gate import CASES,NATIVE,FATAL,validate_native_output,main


class NativeGateTests(unittest.TestCase):
    def setUp(self):
        self.records = [dict(name=f'{case}-O{tier}-{mode}',case=case,
            file=f'{case}-O{tier}-{mode}.exe',exit=103 if case in FATAL else 0,
            native=case in NATIVE,stdout='windows file probe ok\n' if case=='roundtrip' else '')
            for case in CASES for tier in range(4) for mode in ('normal','diagnostic')]
        self.manifest = dict(schema='golda.windows-directory.images.v1',native_windows_host=True,records=self.records)
        self.output = '\n'.join('WINDOWS_DIRECTORY_NATIVE_PASS '+r['name'] for r in self.records if r['native'])
        self.output += '\ntest result: ok. 3 passed; 0 failed; 0 ignored\n'
    def checks(self,output=None,manifest=None,exit_code=0,stable=True):
        return validate_native_output(exit_code,self.output if output is None else output,
                                      self.manifest if manifest is None else manifest,stable)
    def test_linux_never_executes_cargo(self):
        with patch('windows_directory_native_gate.sys.platform','linux'),patch('subprocess.run') as run:
            with contextlib.redirect_stderr(io.StringIO()): self.assertEqual(main(),2)
            run.assert_not_called()
    def test_complete(self): self.assertTrue(all(self.checks().values()))
    def test_libtest_same_line_prefix(self):
        self.assertTrue(all(self.checks(output='test native_windows_executes ... '+self.output).values()))
    def test_nonzero(self): self.assertFalse(all(self.checks(exit_code=1).values()))
    def test_stale(self): self.assertFalse(all(self.checks(stable=False).values()))
    def test_no_native_test(self): self.assertFalse(all(self.checks(output=self.output.replace('3 passed','2 passed')).values()))
    def test_emulated(self):
        m=copy.deepcopy(self.manifest);m['native_windows_host']=False
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_missing_marker(self): self.assertFalse(all(self.checks(output='\n'.join(self.output.splitlines()[1:])).values()))
    def test_duplicate_marker(self): self.assertFalse(all(self.checks(output=self.output+self.output.splitlines()[0]+'\n').values()))
    def test_unknown_marker(self): self.assertFalse(all(self.checks(output=self.output+'WINDOWS_DIRECTORY_NATIVE_PASS unknown\n').values()))
    def test_missing_image(self):
        m=copy.deepcopy(self.manifest);m['records'].pop()
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_duplicate_image(self):
        m=copy.deepcopy(self.manifest);m['records'][-1]=m['records'][0]
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_path_escape(self):
        m=copy.deepcopy(self.manifest);m['records'][0]['file']='../escape.exe'
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_fault_not_native(self):
        m=copy.deepcopy(self.manifest);m['records'][-1]['native']=True
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_wrong_case(self):
        m=copy.deepcopy(self.manifest);m['records'][0]['case']='bounds'
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_wrong_exit(self):
        m=copy.deepcopy(self.manifest);m['records'][0]['exit']=103
        self.assertFalse(all(self.checks(manifest=m).values()))
    def test_wrong_schema(self):
        m=copy.deepcopy(self.manifest);m['schema']='emulation'
        self.assertFalse(all(self.checks(manifest=m).values()))

if __name__ == '__main__': unittest.main()
