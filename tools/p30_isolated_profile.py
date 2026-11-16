#!/usr/bin/env python3
"""Controlled new isolated store/service. No reset, existing-profile takeover or quote activation."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import time

ROOT=Path(__file__).resolve().parents[1]
BASE=ROOT/'.local/p30-isolated'
PG=Path('/opt/homebrew/opt/postgresql@15/bin')
URL='postgresql://127.0.0.1:55452/setl8_p30_isolated'
STATE=BASE/'services.json'


def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def save(v):
    temp=STATE.with_suffix('.tmp');temp.write_text(json.dumps(v,indent=2)+'\n');os.replace(temp,STATE)
def occupied(port):
    with socket.socket()as s:s.settimeout(1);return s.connect_ex(('127.0.0.1',port))==0
def command(args,log):
    with (BASE/log).open('wb')as out:r=subprocess.run([str(x)for x in args],cwd=ROOT,stdout=out,stderr=subprocess.STDOUT,timeout=120)
    if r.returncode:raise RuntimeError(log+' failed; inspect retained evidence, no automatic reset')
def preflight():
    record=json.loads((ROOT/'.local/purchase-foundation/p30-activation-preflight.json').read_text())
    for name,digest in record['implementation_sha256'].items():
        if sha(ROOT/name)!=digest:raise RuntimeError('reviewed/tested source changed: '+name)
    validation=json.loads(Path(record['validation_json']).read_text())
    if validation['failure']is not None or not validation['fixture_stopped']or'public-dto.log'not in validation['passed_logs']:raise RuntimeError('focused validation incomplete')
    executable=ROOT/'.local/purchase-foundation/target/debug/setl8-gateway'
    if sha(executable)!=record['gateway_executable_sha256']:raise RuntimeError('gateway build identity changed')
    return executable,record


def setup():
    executable,review=preflight()
    for port in [55452,8791]:
        if occupied(port):
            subprocess.run(['lsof','-nP',f'-iTCP:{port}','-sTCP:LISTEN'])
            raise RuntimeError('proposed port occupied; no stop/replacement authorized for an unidentified listener')
    if STATE.exists()or(BASE/'postgres').exists():raise RuntimeError('existing isolated data/state: inspect status; never reset or replace')
    BASE.mkdir(parents=True,exist_ok=True);(BASE/'bin').mkdir(exist_ok=True)
    destination=BASE/'bin'/('setl8-gateway-'+review['gateway_executable_sha256']);shutil.copy2(executable,destination);destination.chmod(0o555)
    state={'profile':'p30-isolated-v1','phase':'initializing','gateway_executable':str(destination),'gateway_sha256':sha(destination),'database_url':URL,'postgres_data':str(BASE/'postgres'),'gateway_address':'127.0.0.1:8791','browser_origin':'http://127.0.0.1:5174','quote_preparation':'disabled','chain_submission':'disabled','preflight_sha256':sha(ROOT/'.local/purchase-foundation/p30-activation-preflight.json')};save(state)
    command([PG/'initdb','-D',BASE/'postgres','--auth=trust','--no-locale','--encoding=UTF8'],'initdb.log')
    with (BASE/'postgres/postgresql.conf').open('a')as f:f.write("\nlisten_addresses='127.0.0.1'\nport=55452\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.profile='p30-isolated-v1'\n")
    command([PG/'pg_ctl','-D',BASE/'postgres','-l',BASE/'postgres.log','start','-w'],'postgres-start.log');state.update(phase='postgres_started',postgres_pid=int((BASE/'postgres/postmaster.pid').read_text().splitlines()[0]));save(state)
    command([PG/'createdb','-h','127.0.0.1','-p','55452','setl8_p30_isolated'],'createdb.log');state['phase']='database_created';save(state)
    command([destination,'p30','migrate'],'migrate.log');state['phase']='migrated';save(state)
    command([sys.executable,ROOT/'tools/p30_store_import.py'],'evidence-import.log');state['phase']='evidence_imported';save(state)
    print(json.dumps(state))


def start():
    preflight();state=json.loads(STATE.read_text())
    if state['phase']!='evidence_imported':raise RuntimeError('new store setup/import incomplete; no implicit migration/reset')
    if occupied(8791):raise RuntimeError('8791 occupied; no takeover')
    executable=Path(state['gateway_executable'])
    if sha(executable)!=state['gateway_sha256']:raise RuntimeError('isolated executable hash')
    with (BASE/'gateway.log').open('ab')as log:
        process=subprocess.Popen([str(executable),'p30','serve'],cwd=ROOT,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
    state.update(gateway_pid=process.pid,phase='gateway_starting');save(state)
    deadline=time.monotonic()+10
    while time.monotonic()<deadline:
        if process.poll()is not None:raise RuntimeError('gateway exited; retained log, no automatic replacement')
        if occupied(8791):break
        time.sleep(0.1)
    else:raise RuntimeError('gateway readiness timeout; inspect recorded process before retry')
    state['phase']='running_disabled';save(state);print(json.dumps(state))


def status():
    state=json.loads(STATE.read_text());state['postgres_port_listening']=occupied(55452);state['gateway_port_listening']=occupied(8791)
    print(json.dumps(state))


def stop():
    state=json.loads(STATE.read_text());pid=state.get('gateway_pid')
    if pid and occupied(8791):
        executable=subprocess.check_output(['ps','-p',str(pid),'-o','comm='],text=True).strip()
        if executable!=state['gateway_executable']:raise RuntimeError('process identity differs; refuse signal')
        os.kill(pid,signal.SIGINT)
        for _ in range(100):
            if not occupied(8791):break
            time.sleep(0.1)
        if occupied(8791):raise RuntimeError('gateway did not stop gracefully; no force kill')
    command([PG/'pg_ctl','-D',BASE/'postgres','stop','-m','fast','-w'],'postgres-stop.log');state['phase']='stopped_by_explicit_local_command';save(state);print(json.dumps({'profile':state['profile'],'stopped':True}))


if __name__=='__main__':
    if len(sys.argv)!=2 or sys.argv[1]not in ['setup','start','status','stop']:raise SystemExit('setup | start | status | stop (only this tracked isolated profile)')
    {'setup':setup,'start':start,'status':status,'stop':stop}[sys.argv[1]]()
