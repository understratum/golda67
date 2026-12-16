"""Native success requires the native test AND all 56 unique execution markers."""
import contextlib
import copy
import io
import unittest
from unittest.mock import patch
from windows_memory_native_gate import validate_native_output, failure_annotation, main


class NativeWindowsGateTests(unittest.TestCase):
    def fixture(self):
        manifest = dict(schema='golda.windows-memory.images.v1', native_windows_host=True,
                        records=[dict(name=f'case{i}') for i in range(56)])
        stdout = '\n'.join('WINDOWS_NATIVE_PASS '+r['name'] for r in manifest['records'])
        stdout += '\ntest result: ok. 3 passed; 0 failed; 0 ignored\n'
        return manifest, stdout

    def test_complete_native_evidence(self):
        manifest, stdout = self.fixture()
        self.assertTrue(all(validate_native_output(0,stdout,manifest,True).values()))
        # libtest's single-thread output prefixes the first println with
        # "test name ... "; do not lose a successful native execution marker.
        prefixed = stdout.replace('WINDOWS_NATIVE_PASS case0', 'test native_windows_executes_all_memory_images ... WINDOWS_NATIVE_PASS case0', 1)
        self.assertTrue(all(validate_native_output(0,prefixed,manifest,True).values()))

    def test_export_emulation_duplicate_missing_and_stale_cannot_pass(self):
        manifest, stdout = self.fixture()
        cases = [(0,stdout.replace('3 passed','2 passed'),manifest,True),
                 (0,stdout.replace('WINDOWS_NATIVE_PASS case55','WINDOWS_NATIVE_PASS case0'),manifest,True),
                 (0,stdout.replace('WINDOWS_NATIVE_PASS case0\n',''),manifest,True),
                 (1,stdout,manifest,True),(0,stdout,manifest,False)]
        wrong = copy.deepcopy(manifest)
        wrong['native_windows_host'] = False
        cases.append((0,stdout,wrong,True))
        wrong = copy.deepcopy(manifest)
        wrong['schema'] = 'golda.windows-memory.emulation.v1'
        cases.append((0,stdout,wrong,True))
        for args in cases:
            self.assertFalse(all(validate_native_output(*args).values()))

    def test_failure_annotation_escapes_workflow_commands_and_is_bounded(self):
        text = failure_annotation(101, 'a'*4000 + '\n::warning::spoof', 'error 10%\r\nfailed')
        self.assertTrue(text.startswith('::error::native memory gate exit 101'))
        self.assertIn('%0A::warning::spoof', text)
        self.assertIn('10%25%0D%0Afailed', text)
        self.assertNotIn('\n', text)
        self.assertLess(len(text), 6000)

    def test_non_windows_host_fails_before_running_cargo(self):
        with patch('windows_memory_native_gate.sys.platform','linux'), patch('subprocess.run') as run:
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(main(),2)
            run.assert_not_called()


if __name__ == '__main__':
    unittest.main()
