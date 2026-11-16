#!/usr/bin/env python3
"""One coherent consumer catalogue fixture from pinned schemas. Test data only; no live/production encoder."""
from pathlib import Path
import hashlib,json,struct,sys
ROOT=Path(__file__).resolve().parents[1]
SDK=ROOT/'.deps/p30/b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f'
DEST=ROOT/'tools/p30-snapshot-adapter/tests/data/catalog-registry.json'

def fixture():
    source=SDK/'fixtures/p30-synthetic.json';schema=SDK/'compatibility/bindings-schema.json'
    case=json.loads(source.read_text())['cases'][0];record=case['records']['ProductRegistry'];expected=record['expected'].copy();r=case['records']['RuleSet']['expected']
    expected['challengeSizes']=[{'size':s,'cost':c} for s,c in zip(r['tierSize'][:int(r['tierCount'])],r['tierCost'][:int(r['tierCount'])])]
    types=json.loads(schema.read_text())['vault']['types']
    def camel(s):return s.split('_')[0]+''.join(t.title() for t in s.split('_')[1:])
    def pack(kind,v):
        if kind=='pubkey':
            n=0
            for c in v:n=n*58+'123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'.index(c)
            return n.to_bytes(32,'big')
        if kind=='bool':return bytes([v])
        if isinstance(kind,str):return int(v).to_bytes(int(kind[1:])//8,'little',signed=kind.startswith('i'))
        if 'vec' in kind:return struct.pack('<I',len(v))+b''.join(pack(kind['vec'],x) for x in v)
        return b''.join(pack(f['type'],v[camel(f['name'])]) for f in types[kind['defined']['name']]['fields'])
    discriminator=bytes.fromhex(record['data'])[:8];raw=discriminator+pack({'defined':{'name':'ProductRegistry'}},expected)
    assert len(raw)<=621;raw+=b'\xa5'*(621-len(raw))
    return {'purpose':'synthetic_test','derivation':'SDK schema corpus has one registry tier; this consumer fixture explicitly supplies all ten pinned ruleset tier/price pairs, retaining strict cross-account validation','sdk_fixture_sha256':hashlib.sha256(source.read_bytes()).hexdigest(),'bindings_schema_sha256':hashlib.sha256(schema.read_bytes()).hexdigest(),'record':{**record,'expected':expected,'data':raw.hex()}}

if __name__=='__main__':
    text=json.dumps(fixture(),indent=2,sort_keys=True)+'\n'
    if sys.argv[1:]==['--check']:assert DEST.read_text()==text
    elif sys.argv[1:]==['--write']:
        assert not DEST.exists();DEST.parent.mkdir(parents=True,exist_ok=True);DEST.write_text(text)
    else:raise SystemExit('use --check or --write (new file only)')
    print('Coherent synthetic consumer catalogue fixture verified')
