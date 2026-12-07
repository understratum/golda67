#!/usr/bin/env python3
"""Independent structural/freshness check of temporary B0 R0 receipts."""
import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def errors(receipt, root=None):
    failures=[]
    if receipt.get('schema') != 'golda.r0.receipt.v1':
        failures.append('wrong schema')
    if receipt.get('full_build_tests') is not True:
        failures.append('discovery is not full baseline')
    if receipt.get('stable_sources') is not True:
        failures.append('sources changed during run')
    records=receipt.get('records',[])
    by_id={r['id']:r for r in records}
    if not records or len(by_id)!=len(records):
        failures.append('missing or duplicate records')
    for r in records:
        if r.get('exit') is None or r.get('exit')!=r.get('expected_exit') or r.get('passed') is not True:
            failures.append('failed execution: '+r['id'])
        if not all(r.get('checks',{}).values()):
            failures.append('failed assertion: '+r['id'])
    for profile in ['debug','release']:
        for verb in ['build','test']:
            label=profile+'-'+verb
            if label not in by_id:
                failures.append('missing '+label)
            elif by_id[label].get('exit')!=0:
                failures.append('build/test must succeed: '+label)
        totals=by_id.get(profile+'-test',{}).get('test_totals',{})
        if not totals.get('passed',0)>0 or totals.get('failed')!=0 or totals.get('ignored')!=0:
            failures.append('invalid test totals: '+profile)
    for required in ['inventory-check','r0-harness-tests','python-harness-tests','pipeline-benchmark','debug-cli-verify-ll1']:
        if required not in by_id:
            failures.append('missing '+required)
    if receipt.get('passed') is not True:
        failures.append('receipt not successful')
    if not receipt.get('source_hashes') or not receipt.get('binaries'):
        failures.append('missing hashes')
    if root is not None:
        for collection in ['source_hashes','binaries']:
            for name,sha in receipt.get(collection,{}).items():
                path=root/name
                if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest()!=sha:
                    failures.append('stale '+name)
        name=Path(receipt.get('capability_config','selfhost/r0/capabilities.json'))
        if name.is_absolute() or '..' in name.parts:
            failures.append('invalid capability config path')
            return failures
        if not (root/name).is_file():
            failures.append('missing capability config')
            return failures
        config=json.loads((root/name).read_text())
        for c in config['cases']:
            for tier in c['tiers']:
                label='cap-'+c['id']+'-'+tier
                if label not in by_id:
                    failures.append('missing '+label)
                if c['expect']=='native':
                    native=by_id.get(label+'-native')
                    if native is None:
                        failures.append('missing '+label+'-native')
                    elif 'native_exit' in c and native.get('expected_exit')!=c['native_exit']:
                        failures.append('wrong capability expectation: '+label+'-native')
    return failures


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('receipt',nargs='?',default='tmp_bench/r0/receipt.json')
    args=ap.parse_args()
    receipt=json.loads(Path(args.receipt).read_text())
    failures=errors(receipt,ROOT)
    if failures:
        print('\n'.join(failures))
        return 1
    print('R0 receipt valid:',len(receipt['records']),'records;',len(receipt['source_hashes']),'source hashes')
    return 0


if __name__=='__main__':
    raise SystemExit(main())
