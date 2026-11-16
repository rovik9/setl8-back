#!/usr/bin/env python3
"""Bounded synthetic process/DB outage drill; never contacts a live provider."""
import json
import os
import subprocess
import time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
URL='postgresql://127.0.0.1:55438/setl8_back_local'
PG=Path(os.environ.get('SETL8_PG_BIN','/opt/homebrew/opt/postgresql@15/bin'))
ENV={**os.environ,'SETL8_DATABASE_URL':URL}
OPS=ROOT/'target/debug/setl8-ingestion'
FIXTURE=ROOT/'target/debug/examples/supervised_fixture'

def sql(query):
    return subprocess.check_output([str(PG/'psql'),'-X','-At','-v','ON_ERROR_STOP=1',URL,'-c',query],text=True).strip()
def wait_for(check,timeout=15):
    until=time.monotonic()+timeout
    while time.monotonic()<until:
        value=check()
        if value:return value
        time.sleep(.1)
    raise TimeoutError('bounded drill condition did not arrive')
def acknowledgments(path):
    found={}
    for line in path.read_text().splitlines() if path.exists() else []:
        try:item=json.loads(line)
        except json.JSONDecodeError:continue
        if item.get('event')=='capture_ack':found[item['capture_seq']]=item['body_sha256']
    return found

def main():
    unique=str(time.time_ns());directory=ROOT/'.local/m3-drill'/unique;directory.mkdir(parents=True)
    config=directory/'config.json';config.write_text(json.dumps({'duration_secs':30,'http_interval_ms':1000,'lease_ms':10000,'heartbeat_ms':500,'max_backlog':8,'normalization_batch':32,'normalization_interval_ms':5000,'shutdown_grace_ms':2000}))
    children=[];handles=[]
    def start(run,stream,label):
        log=directory/(label+'.jsonl');f=log.open('w');handles.append(f)
        p=subprocess.Popen([str(FIXTURE),run,stream,str(config)],cwd=ROOT,env=ENV,stdout=f,stderr=f);children.append(p);return p,log
    def stop(run,p):
        subprocess.run([str(OPS),'stop',run],env=ENV,check=True,stdout=subprocess.DEVNULL)
        if p.wait(timeout=10)!=0:raise RuntimeError('synthetic graceful stop failed')
    def expired(stream):return sql("SELECT lease_until<=clock_timestamp() FROM recorder_owners WHERE stream='"+stream+"'")=='t'
    def assert_acks(stream,acks):
        rows=json.loads(sql("SELECT jsonb_object_agg(capture_seq::text,body_sha256) FROM raw_observations WHERE stream='"+stream+"'"))
        assert all(rows.get(seq)==h for seq,h in acks.items()),'acknowledged content changed/lost'
    result={'scope':'synthetic supervisor processes and dedicated PostgreSQL abrupt restart; no provider or deployed-chain evidence'}
    try:
        run='m3-crash-'+unique;stream=run
        p,log=start(run,stream,'before-process-kill')
        ack=wait_for(lambda:acknowledgments(log) if len(acknowledgments(log))>=6 else None)
        backlog=int(sql("SELECT next_seq-1-normalized_through FROM observation_streams WHERE stream='"+stream+"'"));assert backlog>0
        duplicate=subprocess.run([str(FIXTURE),run,stream,str(config)],env=ENV,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=5)
        assert duplicate.returncode!=0
        p.kill();p.wait(timeout=5);wait_for(lambda:expired(stream),15)
        restarted,restartlog=start(run,stream,'after-process-restart')
        wait_for(lambda:int(sql("SELECT normalized_through FROM observation_streams WHERE stream='"+stream+"'"))>=max(map(int,ack)))
        assert_acks(stream,ack);stop(run,restarted)
        result['process_restart']={'acknowledged_capture_count':len(ack),'pending_normalization_before_kill':backlog,'acknowledged_hashes_preserved':True,'duplicate_owner_refused':True,'recovered_epoch':sql("SELECT epoch FROM recorder_owners WHERE stream='"+stream+"'"),'graceful_stop':True}
        outage_run='m3-db-outage-'+unique;outage_stream=outage_run
        p,log=start(outage_run,outage_stream,'before-database-outage')
        ack2=wait_for(lambda:acknowledgments(log) if len(acknowledgments(log))>=6 else None)
        subprocess.run([str(PG/'pg_ctl'),'-D',str(ROOT/'.local/postgres/data'),'stop','-m','immediate','-w'],check=True,stdout=subprocess.DEVNULL)
        unavailable=json.loads(subprocess.check_output([str(OPS),'status',outage_run],env=ENV,text=True));assert unavailable['database_reachable'] is False
        assert p.wait(timeout=20)!=0
        subprocess.run([str(ROOT/'tools/local-postgres.sh'),'start'],check=True,stdout=subprocess.DEVNULL)
        assert_acks(outage_stream,ack2);wait_for(lambda:expired(outage_stream),15)
        p,afterlog=start(outage_run,outage_stream,'after-database-recovery')
        wait_for(lambda:int(sql("SELECT normalized_through FROM observation_streams WHERE stream='"+outage_stream+"'"))>=max(map(int,ack2)))
        stop(outage_run,p)
        result['database_outage']={'acknowledged_capture_count':len(ack2),'acknowledged_hashes_survived_abrupt_db_restart':True,'database_unavailable_health_reported':True,'faulted_process_exited_nonzero':True,'restarted_and_normalized':True,'graceful_stop_after_recovery':True}
        verified=json.loads(subprocess.check_output([str(OPS),'verify-db'],env=ENV,text=True));result['full_database_verification']=verified
        for name in (stream,outage_stream):
            (directory/(name+'-report.json')).write_text(subprocess.check_output([str(OPS),'report',name],env=ENV,text=True))
        result['directory']=str(directory)
        (ROOT/'.local/m3-supervisor-drill.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
    finally:
        # Ensure the dedicated test cluster is available even if an assertion failed.
        subprocess.run([str(ROOT/'tools/local-postgres.sh'),'start'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        for p in children:
            if p.poll() is None:p.kill();p.wait(timeout=5)
        for f in handles:f.close()
if __name__=='__main__':main()
