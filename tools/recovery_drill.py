#!/usr/bin/env python3
"""Crash only the repo-owned local PostgreSQL cluster; verify durable intake/recovery."""
import hashlib
import json
import os
import subprocess
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
URL = 'postgresql://127.0.0.1:55438/setl8_back_local'
PG = Path('/opt/homebrew/opt/postgresql@15/bin')

def run(*args):
    return subprocess.check_output(args, cwd=ROOT, env={**os.environ, 'SETL8_DATABASE_URL':URL}, text=True).strip()

def http(path, payload=None):
    request = urllib.request.Request('http://127.0.0.1:8788'+path, data=None if payload is None else json.dumps(payload).encode(), headers={'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(request) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as response:
        return response.code, json.load(response)

def main():
    original = json.loads((ROOT / '.local/demo/result.json').read_text())
    account = original['account']
    assert len(account)==64
    intent=json.loads((ROOT / '.local/demo/intent.json').read_text())
    assert http('/healthz')[0]==200 and http('/readyz')[0]==200
    status, receipt=http(f'/v1/accounts/{account}/intents', intent)
    assert status==200 and receipt['duplicate'] and receipt['input_seq']=='2'
    bad=dict(intent);bad['signature']='00'*64
    assert http(f'/v1/accounts/{account}/intents',bad)[0]==401
    assert http(f'/v1/accounts/{account}/intents/1')[1]['state']=='executed'
    assert http(f'/v1/accounts/{account}/journals')[1]==original['journals']
    # Acknowledged-but-unprocessed work must survive abrupt database shutdown.
    tick=ROOT / '.local/demo/crash-tick.json'
    tick.write_text(json.dumps({'type':'tick','now':'1791813612'}))
    ack=json.loads(run('target/debug/setl8-gateway','append',account,'crash-drill-tick',str(tick)))
    assert ack['state']=='received'
    pg_root=ROOT / '.local/postgres/data'
    assert pg_root.is_dir() and (pg_root / 'PG_VERSION').read_text().strip()=='15'
    run(str(PG/'pg_ctl'),'-D',str(pg_root),'stop','-m','immediate','-w')
    try:
        assert http('/readyz')[0]==503
    finally:
        run(str(PG/'pg_ctl'),'-D',str(pg_root),'-l',str(ROOT/'.local/postgres/server.log'),'start','-w')
    replay=json.loads(run('target/debug/setl8-gateway','recover',account))
    assert replay==original['view']
    processed=json.loads(run('target/debug/setl8-gateway','work',account))
    assert processed['clock']=='1791813612' and processed['journal_hash']==original['view']['journal_hash']
    again=json.loads(run('target/debug/setl8-gateway','work',account))
    assert processed==again
    check=json.loads(run('target/debug/setl8-gateway','recover',account))
    assert check==processed
    rows=run(str(PG/'psql'),'-h','127.0.0.1','-p','55438','-d','setl8_back_local','-tAc',f"SELECT next_input-1,processed_input FROM accounts WHERE account='{account}'")
    assert rows==f"{ack['input_seq']}|{ack['input_seq']}"
    result={'scope':'local PostgreSQL crash and separate-process reconstruction','account':account,
        'acknowledged_input_seq':ack['input_seq'],'http_checks':['health 200','readiness 200/503','signed retry deduplicated','forged signature 401','executed status','exact journal read'],
        'committed_prefix_replay_equal':True,'pending_input_survived_crash':True,'second_worker_no_duplicate_effect':True,
        'final_view':processed,'journal_payloads_sha256':hashlib.sha256(json.dumps(original['journals'],sort_keys=True).encode()).hexdigest()}
    (ROOT/'.local/demo/drill.json').write_text(json.dumps(result,indent=2)+'\n')
    print(json.dumps(result,indent=2))

if __name__=='__main__':main()
