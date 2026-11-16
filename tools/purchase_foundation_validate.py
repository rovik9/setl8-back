#!/usr/bin/env python3
"""Bounded purchase-foundation checks in a unique disposable cluster. Source/prototype reads only."""
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import time
import milestone5_validate as prior

ROOT=Path(__file__).resolve().parents[1]
PG=Path(os.environ.get('SETL8_PG_BIN','/opt/homebrew/opt/postgresql@15/bin'))
PORT=55451
URL='postgresql://127.0.0.1:55451/setl8_purchase_fixture'
SOURCES={'source':'postgresql://127.0.0.1:55438/setl8_back_local','prototype':'postgresql://127.0.0.1:55450/setl8_back_prototype'}


def run(command,env,path,timeout=180):
    with path.open('w') as out:
        result=subprocess.run([str(c) for c in command],cwd=ROOT,env=env,stdout=out,stderr=subprocess.STDOUT,timeout=timeout)
    if result.returncode:raise RuntimeError(f'{path}: exit {result.returncode}')


def main():
    with socket.socket() as socket_probe:
        if socket_probe.connect_ex(('127.0.0.1',PORT))==0:raise RuntimeError('55451 occupied; refuse reuse/takeover')
    base=ROOT/'.local/purchase-foundation'/('validation-'+str(time.time_ns()));base.mkdir(parents=True)
    (base.parent/'latest-validation.txt').write_text(str(base))
    for label,url in SOURCES.items():
        prior.SOURCE=url;(base/(label+'-before.json')).write_text(json.dumps(prior.snapshot(),sort_keys=True))
    data=base/'postgres';env={**os.environ,'SETL8_PURCHASE_TEST_DATABASE_URL':URL,'CARGO_TARGET_DIR':str(base.parent/'target')}
    started=False;passed=[];failure=None;preserved={}
    checks=[(['cargo','test','-p','setl8-gateway','--locked','--features','purchase-fixture','--test','purchase_foundation','--','--ignored','--test-threads=1'],'purchase-http.log'),
            (['cargo','test','-p','setl8-gateway','--locked','--lib'],'gateway-unit.log'),
            (['cargo','clippy','-p','setl8-gateway','--all-targets','--all-features','--locked','--','-D','warnings'],'clippy-all-features.log'),
            (['cargo','clippy','-p','setl8-gateway','--all-targets','--locked','--','-D','warnings'],'clippy-default.log'),
            (['cargo','fmt','-p','setl8-gateway','--check'],'fmt.log'),
            (['python3','tools/provision_sdk.py','--check'],'sdk.log'),
            (['python3','tools/evidence.py','check'],'runtime.log'),
            (['node','/Users/rovik/Documents/setl8-front/node_modules/typescript/bin/tsc','--noEmit','--strict','--incremental','false','contracts/frontend-v1.d.ts','contracts/purchase-draft-v1.d.ts'],'types.log'),
            (['git','diff','--check'],'diff.log')]
    try:
        run([PG/'initdb','-D',data,'--auth=trust','--no-locale','--encoding=UTF8'],env,base/'initdb.log')
        with (data/'postgresql.conf').open('a') as f:
            f.write(f"\nlisten_addresses='127.0.0.1'\nport={PORT}\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.validation_fixture='purchase-foundation-v1'\n")
        run([PG/'pg_ctl','-D',data,'-l',base/'postgres.log','start','-w'],env,base/'start.log');started=True
        run([PG/'createdb','-h','127.0.0.1','-p',PORT,'setl8_purchase_fixture'],env,base/'createdb.log')
        for command,log in checks:
            run(command,env,base/log);passed.append({'command':command,'log':log,'passed':True})
    except Exception as error:failure=str(error)
    finally:
        if started:run([PG/'pg_ctl','-D',data,'stop','-m','fast','-w'],env,base/'stop.log')
        for label,url in SOURCES.items():
            prior.SOURCE=url;after=prior.snapshot();before=json.loads((base/(label+'-before.json')).read_text());(base/(label+'-after.json')).write_text(json.dumps(after,sort_keys=True))
            assert all(all(after[t].get(k)==v for k,v in rows.items()) for t,rows in before.items()),f'{label} immutable history changed'
            preserved[label]={'existing_immutable_rows':sum(len(r) for r in before.values()),'tables':{t:{'unchanged':len(rows),'added':len(after[t])-len(rows)} for t,rows in before.items()}}
        result={'checks':passed,'failure':failure,'fixture':URL,'fixture_stopped':started,'directory':str(base),'preservation':preserved,'source_or_prototype_writes':False}
        (base/'validation.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps({'directory':str(base),'checks_passed':len(passed),'failure':failure,'source_and_prototype_preserved':True,'fixture_stopped':started}))
    if failure:raise SystemExit(1)


if __name__=='__main__':main()
