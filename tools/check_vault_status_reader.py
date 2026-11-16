#!/usr/bin/env python3
"""Offline mutation checks over an explicitly supplied captured vault reader input."""
import base64
import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
def main():
    frame=json.loads(Path(sys.argv[1]).read_bytes())
    build=json.loads((ROOT/'.local/vault-status/reader-build.json').read_bytes())
    binary=ROOT/build['binary']
    assert hashlib.sha256(binary.read_bytes()).hexdigest()==build['binary_sha256']
    def call(value,valid=True):
        p=subprocess.run([str(binary)],input=json.dumps(value).encode(),capture_output=True,timeout=3)
        assert (p.returncode==0)==valid,p.stderr.decode()
        return json.loads(p.stdout) if valid else None
    original=call(frame)
    checks=0
    for role in ['vault','usdc_pool','usdt_pool','usdc_mint','usdt_mint','clock','config','registry']:
        changed=copy.deepcopy(frame)
        changed['records'][role]['owner']='11111111111111111111111111111111'
        call(changed,False)
        checks+=1
    changed=copy.deepcopy(frame)
    raw=bytearray(base64.b64decode(changed['records']['usdc_pool']['data_base64']))
    raw[64:72]=(2**64-1).to_bytes(8,'little')
    changed['records']['usdc_pool']['data_base64']=base64.b64encode(raw).decode()
    assert call(changed)['pools'][0]['balance_atoms']==str(2**64-1)
    checks+=1
    raw[108]=2
    changed['records']['usdc_pool']['data_base64']=base64.b64encode(raw).decode()
    assert call(changed)['pools'][0]['frozen'] is True
    checks+=1
    changed=copy.deepcopy(frame)
    changed['records']['vault']['data_base64']='AA=='
    call(changed,False)
    checks+=1
    changed=copy.deepcopy(frame)
    changed['programs']['accounts'][1]['owner']='11111111111111111111111111111111'
    call(changed,False)
    checks+=1
    print(json.dumps({'classification':'offline_mutations_of_explicit_recorded_input','checks':checks,
                      'reader_sha256':build['binary_sha256'],'provider_calls':0,'baseline':original},indent=2))
if __name__=='__main__':
    main()
