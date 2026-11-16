#!/usr/bin/env python3
"""Run M5/related regressions only in a newly created isolated local cluster.
Never migrates, seeds, resets, restores or stops the existing source cluster.
Source connections are explicitly read-only preservation checks.
"""
import datetime
import getpass
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
PG = Path(os.environ.get('SETL8_PG_BIN', '/opt/homebrew/opt/postgresql@15/bin'))
PORT = 55449
SOURCE = 'postgresql://127.0.0.1:55438/setl8_back_local'
FIXTURE = f'postgresql://127.0.0.1:{PORT}/setl8_back_local'
TABLES = {
 'accounts': ('account', 'SELECT account,initial_config,config_sha256 FROM accounts'),
 'ordered_inputs': ("account||':'||input_seq::text", 'SELECT * FROM ordered_inputs'),
 'processing_results': ("account||':'||input_seq::text", 'SELECT * FROM processing_results'),
 'journal_work': ('work_id::text', 'SELECT work_id,account,input_seq,journal_seq,journal_hash,payload FROM journal_work'),
 'publication_attempts': ('attempt_id::text', 'SELECT * FROM publication_attempts'),
 'raw_blobs': ('sha256', 'SELECT * FROM raw_blobs'),
 'raw_observations': ("stream||':'||capture_seq::text", 'SELECT * FROM raw_observations'),
 'normalization_results': ("stream||':'||capture_seq::text", 'SELECT * FROM normalization_results'),
 'market_samples': ('sample_id::text', 'SELECT * FROM market_samples'),
 'chain_blocks': ("network||':'||slot::text||':'||blockhash", 'SELECT * FROM chain_blocks'),
 'chain_events': ("network||':'||slot::text||':'||blockhash||':'||event_index::text", 'SELECT * FROM chain_events'),
 'chain_config_history': ('version_id::text','SELECT * FROM chain_config_history'),
 'chain_account_origins': ("network||':'||account", 'SELECT * FROM chain_account_origins'),
 'chain_deliveries': ("network||':'||slot::text||':'||event_index::text||':'||account", 'SELECT * FROM chain_deliveries'),
 'observation_deliveries': ("account||':'||evidence_key", 'SELECT * FROM observation_deliveries'),
}
def snapshot():
    queries = []
    for table, (key, select) in TABLES.items():
        queries.append(f"SELECT jsonb_build_object('table','{table}','rows',COALESCE(jsonb_object_agg({key},encode(sha256(convert_to(to_jsonb(t)::text,'UTF8')),'hex')),'{{}}')) FROM ({select}) t;")
    sql = 'BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n'+'\n'.join(queries)+'\nCOMMIT;'
    data=subprocess.check_output([str(PG/'psql'),SOURCE,'-X','-qAt','-v','ON_ERROR_STOP=1','-c',sql],
        cwd=ROOT,env={**os.environ,'PGOPTIONS':'-c default_transaction_read_only=on -c timezone=UTC -c statement_timeout=10000'},text=True)
    return {x['table']:x['rows'] for x in map(json.loads,data.splitlines())}
def run_case(command,env,log):
    with log.open('w') as out:
        result=subprocess.run(command,cwd=ROOT,env=env,stdout=out,stderr=subprocess.STDOUT)
    if result.returncode:
        raise RuntimeError(f'check failed: {log}; exit {result.returncode}')
def main():
    with socket.socket() as sock:
        sock.settimeout(1)
        if sock.connect_ex(('127.0.0.1',PORT))==0:raise RuntimeError('isolated test port occupied; refusing reuse')
    base=ROOT/'.local/m5'/str(time.time_ns());base.mkdir(parents=True,exist_ok=False)
    (ROOT/'.local/m5/latest-validation-path.txt').write_text(str(base)+'\n')
    before=snapshot();(base/'source-before.json').write_text(json.dumps(before,sort_keys=True))
    data=base/'postgres';started=False
    environment={**os.environ,'SETL8_TEST_DATABASE_URL':FIXTURE,'SETL8_ISOLATED_TESTS':'milestone5','SETL8_TEST_ARTIFACT_ROOT':str(base/'test-artifacts')}
    cases=[(['tools/check.sh'],'standard.log'),
        (['cargo','test','-p','setl8-gateway','--test','history','--locked','--','--ignored','--test-threads=1'],'history-http.log'),
        (['cargo','test','-p','setl8-gateway','--test','http','--locked','--','--ignored','--test-threads=1'],'auth-account-http.log'),
        (['cargo','test','-p','setl8-execution','--test','foundation','--locked','--','--ignored','--test-threads=1'],'execution.log'),
        (['cargo','test','-p','setl8-ingestion','--test','market_data','--locked','--','--ignored','--test-threads=1'],'market-data.log'),
        (['cargo','test','-p','setl8-chain-indexer','--test','chain','--locked','--','--ignored','--test-threads=1'],'chain.log')]
    passed=[];failure=None
    try:
        run_case([str(PG/'initdb'),'-D',str(data),'--auth=trust','--no-locale','--encoding=UTF8'],environment,base/'initdb.log')
        with (data/'postgresql.conf').open('a') as f:
            f.write(f"\nlisten_addresses='127.0.0.1'\nport={PORT}\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.validation_fixture='milestone5'\n")
        run_case([str(PG/'pg_ctl'),'-D',str(data),'-l',str(base/'postgres.log'),'start','-w'],environment,base/'start.log');started=True
        run_case([str(PG/'createdb'),'-h','127.0.0.1','-p',str(PORT),'-U',getpass.getuser(),'setl8_back_local'],environment,base/'createdb.log')
        for command,name in cases:
            run_case(command,environment,base/name);passed.append({'command':command,'log':name,'passed':True})
    except Exception as exc:
        failure=str(exc)
    finally:
        if started:run_case([str(PG/'pg_ctl'),'-D',str(data),'stop','-m','fast','-w'],environment,base/'stop.log')
        after=snapshot();(base/'source-after.json').write_text(json.dumps(after,sort_keys=True))
        preserved={}
        for table,rows in before.items():
            assert all(after[table].get(key)==h for key,h in rows.items()),f'source history changed: {table}'
            preserved[table]={'existing_rows_unchanged':len(rows),'additional_rows':len(after[table])-len(rows)}
        source_status=subprocess.run([str(PG/'pg_ctl'),'-D',str(ROOT/'.local/postgres/data'),'status'],capture_output=True,text=True)
        summary={'fixture_url':FIXTURE,'fixture_data_directory':str(data),'fixture_stopped':True,'source_write_connections':False,'source_reset_restore_migrate_seed_or_stop':False,'source_current_status':source_status.stdout.strip(),'source_immutable_evidence_preservation':preserved,'checks':passed,'failure':failure,'created_at_utc':datetime.datetime.now(datetime.timezone.utc).isoformat()}
        (base/'validation.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps({'directory':str(base),'failure':failure,'source_preserved':True,'fixture_stopped':True}))
    if failure:raise SystemExit(1)
if __name__=='__main__':main()
