"""Negative tests: errors/timeouts/stale inputs can never become baseline success."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

from r0_verify import errors


def receipt():
    ids=['debug-build','release-build','debug-test','release-test','inventory-check',
         'r0-harness-tests','python-harness-tests','pipeline-benchmark','debug-cli-verify-ll1']
    rs=[dict(id=i,exit=0,expected_exit=0,passed=True) for i in ids]
    for r in rs:
        if r['id'].endswith('-test'):
            r['test_totals']=dict(passed=1,failed=0,ignored=0)
    return dict(schema='golda.r0.receipt.v1',full_build_tests=True,stable_sources=True,
                records=rs,passed=True,source_hashes={'source':'hash'},binaries={'binary':'hash'})


class ReceiptTests(unittest.TestCase):
    def test_structurally_valid(self):
        self.assertEqual(errors(receipt()),[])

    def test_discovery_is_not_full(self):
        r=receipt();r['full_build_tests']=False
        self.assertTrue(errors(r))

    def test_timeout_even_with_passed_flag(self):
        r=receipt();r['records'][0]['exit']=None
        self.assertTrue(errors(r))

    def test_nonzero_even_with_passed_flag(self):
        r=receipt();r['records'][0]['exit']=1
        self.assertTrue(errors(r))

    def test_negative_expected_exit_is_allowed(self):
        r=receipt();r['records'].append(dict(id='cap-negative',exit=1,expected_exit=1,passed=True))
        self.assertEqual(errors(r),[])

    def test_failed_assertion_even_with_passed_flag(self):
        r=receipt();r['records'][0]['checks']={'native_artifact':False}
        self.assertTrue(errors(r))

    def test_missing_or_duplicate(self):
        for mutate in [lambda r:r['records'].pop(), lambda r:r['records'].append(copy.copy(r['records'][0]))]:
            r=receipt();mutate(r);self.assertTrue(errors(r))

    def test_no_tests_or_ignored_is_not_pass(self):
        for totals in [dict(passed=0,failed=0,ignored=0),dict(passed=1,failed=0,ignored=1)]:
            r=receipt();r['records'][2]['test_totals']=totals
            self.assertTrue(errors(r))

    def test_source_mutation(self):
        r=receipt();r['stable_sources']=False
        self.assertTrue(errors(r))

    def test_stale_hash_and_missing_capability(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);(root/'selfhost/r0').mkdir(parents=True)
            (root/'selfhost/r0/capabilities.json').write_text(json.dumps({'cases':[
                dict(id='sample',tiers=['O0'],expect='native')]}))
            result=errors(receipt(),root)
            self.assertIn('stale source',result)
            self.assertIn('missing cap-sample-O0-native',result)

    def test_versioned_capability_path_is_checked(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);(root/'current').mkdir()
            (root/'current/caps.json').write_text(json.dumps({'cases':[dict(id='reuse',tiers=['O0'],expect='native',native_exit=0)]}))
            r=receipt();r['capability_config']='current/caps.json'
            r['records'] += [dict(id='cap-reuse-O0',exit=0,expected_exit=0,passed=True),dict(id='cap-reuse-O0-native',exit=103,expected_exit=103,passed=True)]
            self.assertIn('wrong capability expectation: cap-reuse-O0-native',errors(r,root))
            r['records'][-1].update(exit=0,expected_exit=0)
            self.assertNotIn('wrong capability expectation: cap-reuse-O0-native',errors(r,root))
            r['capability_config']='../caps.json'
            self.assertIn('invalid capability config path',errors(r,root))


if __name__=='__main__':
    unittest.main()
