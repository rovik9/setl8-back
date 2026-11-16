#!/usr/bin/env python3
"""One finite no-restart synthetic journey, with read-only preservation of all prior rows.
Never setup/migrate/reset/restore a database or manage frontend processes.
"""
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
import urllib.request
import milestone5_validate as history
import prototype

ROOT=Path(__file__).resolve().parents[1]
BASE=ROOT/'.local/b1-runtime'
SOURCES={'source':'postgresql://127.0.0.1:55438/setl8_back_local','prototype':prototype.URL}
PG=prototype.PG

def readonly(url,sql):
    return subprocess.check_output([str(PG/'psql'),url,'-X','-qAt','-v','ON_ERROR_STOP=1','-c','BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; '+sql+'; COMMIT;'],cwd=ROOT,env={**os.environ,'PGOPTIONS':'-c default_transaction_read_only=on -c timezone=UTC -c statement_timeout=10000'},text=True,timeout=15).strip()

def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()

def observe():
    stores={}
    for name,url in SOURCES.items():
        history.SOURCE=url
        stores[name]={'immutable_rows':history.snapshot(),'read_feed':json.loads(readonly(url,"SELECT row_to_json(c) FROM read_revision_clock c"))}
    url='postgresql://127.0.0.1:55452/setl8_p30_isolated'
    stores['p30']={'purchase_clock':json.loads(readonly(url,'SELECT row_to_json(c) FROM purchase_clock c')),'immutable_rows':{}}
    for table,key in [('purchase_evidence_blobs','sha256'),('purchase_chain_imports','observation_key'),('purchase_versions','revision::text'),('purchase_records','id')]:
        stores['p30']['immutable_rows'][table]=json.loads(readonly(url,f"SELECT COALESCE(jsonb_object_agg({key},encode(sha256(convert_to(to_jsonb(t)::text,'UTF8')),'hex')),'{{}}') FROM {table} t"))
    stores['p30']['read_feed']=json.loads(readonly(url,'SELECT row_to_json(c) FROM read_revision_clock c'))
    profiles={}
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    for port in (8788,8790,8791):
        with opener.open(f'http://127.0.0.1:{port}/healthz',timeout=3)as response:
            profiles[str(port)]={'status':response.status,'body':json.load(response)}
    handles=subprocess.check_output(['lsof','-nP','-iTCP:8788','-iTCP:8790','-iTCP:8791','-iTCP:55438','-iTCP:55450','-iTCP:55452','-sTCP:LISTEN'],text=True,timeout=5)
    evidence=json.loads((ROOT/'docs/p30-preparation-checkpoint-evidence.json').read_text())
    files={p:sha(ROOT/p)for p in evidence['source_sha256']}
    for p in ['interfaces/sdk-pin.json','interfaces/runtime-pin.json','Cargo.lock','contracts/purchase-draft-v1.d.ts','.local/prototype/bin/setl8-gateway','.local/prototype/gateway.json','.local/p30-isolated/bin/setl8-gateway-9e30e9b010d9e156bc63e1a0298ef6948914b934481a0e05c97402693cb7ad96']:
        files[p]=sha(ROOT/p)
    return {'stores':stores,'health':profiles,'handles':handles,'prototype':prototype.status(),'preserved_file_sha256':files}

def main():
    BASE.mkdir(exist_ok=True);directory=BASE/str(time.time_ns());directory.mkdir()
    before=observe();(directory/'before.json').write_text(json.dumps(before,indent=2)+'\n')
    count=int(readonly(prototype.URL,'SELECT count(*) FROM prototype_fixtures'))
    if count>=32:raise SystemExit('prototype32-account bound reached; no resets or writes attempted')
    failure=None;code=None
    try:
        with(directory/'journey.log').open('w')as out:
            result=subprocess.run(['node','tools/b1_runtime_journey.mjs',str(directory)],cwd=ROOT,stdout=out,stderr=subprocess.STDOUT,timeout=100)
        code=result.returncode
        if code:failure='finite synthetic journey failed; inspect public journey evidence; no destructive retry'
    except Exception as e:failure=type(e).__name__
    after=observe();(directory/'after.json').write_text(json.dumps(after,indent=2)+'\n')
    preservation={}
    for name,store in before['stores'].items():
        preservation[name]={}
        for table,rows in store['immutable_rows'].items():
            new=after['stores'][name]['immutable_rows'][table]
            changed=[key for key,h in rows.items()if new.get(key)!=h]
            preservation[name][table]={'existing_rows_unchanged':len(rows)-len(changed),'existing_rows_changed_or_removed':changed,'additional_rows':len(new)-len(rows)}
            if changed:failure='prior immutable history changed: '+name+':'+table
        assert store['read_feed']['feed_id']==after['stores'][name]['read_feed']['feed_id'],'read feed identity changed'
    assert before['stores']['p30']['purchase_clock']==after['stores']['p30']['purchase_clock'],'P30 purchase lineage/revision changed'
    for name in ('source','p30'):
        assert before['stores'][name]['immutable_rows']==after['stores'][name]['immutable_rows'],'read-only store history changed: '+name
    assert before['preserved_file_sha256']==after['preserved_file_sha256'],'preserved file drift'
    assert before['handles']==after['handles'],'existing listeners changed'
    result={'time_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'passed':failure is None,'failure':failure,'journey_exit':code,'purpose':'synthetic_test','source_and_p30_writes':False,'prototype_additions_authorized':True,'preservation':preservation,'files_preserved':len(before['preserved_file_sha256']),'read_feeds':{name:{'before':s['read_feed'],'after':after['stores'][name]['read_feed']}for name,s in before['stores'].items()},'listeners_unchanged':True,'services_started_stopped_restarted':[],'actual_browser_or_ui_test':False,'chain_rpc_calls':0}
    (directory/'validation.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps({'passed':result['passed'],'directory':str(directory),'failure':failure}))
    if failure:raise SystemExit(1)

if __name__=='__main__':main()
