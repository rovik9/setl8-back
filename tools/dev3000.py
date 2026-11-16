#!/usr/bin/env python3
"""Owned, durable localhost3000 Rust/PostgreSQL development profile. No source-store writes.
start initializes only a new marked55456 store, builds only its separate target, never seeds.
--owner makes launcher cleanup leave borrowed services alone. All stdout is one JSON object.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import time
import urllib.request

ROOT=Path(__file__).resolve().parents[1]
BASE=ROOT/'.local/dev3000';DATA=BASE/'postgres';STATE=BASE/'services.json';PROFILE='setl8-localhost3000-v1'
PG=Path('/opt/homebrew/opt/postgresql@15/bin');URL='postgresql://127.0.0.1:55456/setl8_back_dev3000'
API='http://localhost:8792';ORIGIN='http://localhost:3000'
ENV={k:v for k,v in os.environ.items()if not k.startswith('PG')};ENV['CARGO_TARGET_DIR']=str(BASE/'build')
IDENTITY={'profile':PROFILE,'root':str(BASE),'database_url':URL,'api_url':API,'api_bind':'127.0.0.1:8792','frontend_origin':ORIGIN}

def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def save(path,v):
    temp=path.with_suffix('.tmp')
    with temp.open('w')as f:json.dump(v,f,indent=2);f.write('\n');f.flush();os.fsync(f.fileno())
    os.replace(temp,path)
def load():
    if not STATE.exists():return {'profile':PROFILE,'phase':'uninitialized','gateway':None,'postgres':None}
    v=json.loads(STATE.read_text());assert v['profile']==PROFILE,'profile identity mismatch';return v
def process(pid):
    p=subprocess.run(['ps','-p',str(pid),'-o','stat=','-o','lstart=','-o','command='],capture_output=True,text=True,timeout=3)
    if p.returncode or not p.stdout.strip()or p.stdout.strip().startswith('Z'):return None
    # Scheduling state changes between reads; identity is start time plus exact command.
    return p.stdout.strip().split(None,1)[1]
def listeners(port):
    p=subprocess.run(['lsof','-nP',f'-iTCP:{port}','-sTCP:LISTEN','-t'],capture_output=True,text=True,timeout=3)
    return set(int(x)for x in p.stdout.split())
def occupied(port):
    with socket.socket()as s:s.settimeout(.4);return s.connect_ex(('127.0.0.1',port))==0
def run(args,log,timeout=90):
    with(BASE/log).open('ab')as out:p=subprocess.run([str(a)for a in args],cwd=ROOT,env=ENV,stdout=out,stderr=subprocess.STDOUT,timeout=timeout)
    if p.returncode:raise RuntimeError(log+' failed; inspect retained log; no reset/retry')
def marker():
    if json.loads((BASE/'profile.json').read_text())!=IDENTITY:raise RuntimeError('marked profile identity mismatch')
    if BASE.is_symlink()or DATA.is_symlink():raise RuntimeError('symlink profile refused')
def sql(query):
    out=subprocess.check_output([str(PG/'psql'),URL,'-X','-qAt','-v','ON_ERROR_STOP=1','-c','BEGIN READ ONLY; '+query+'; COMMIT;'],env={**ENV,'PGOPTIONS':'-c default_transaction_read_only=on -c statement_timeout=3000'},text=True,timeout=5)
    return json.loads(out)
def db_identity():
    marker();r=sql("SELECT json_build_object('directory',current_setting('data_directory'),'marker',current_setting('setl8.profile',true),'database',current_database(),'address',host(inet_server_addr()),'port',inet_server_port())")
    if r!={'directory':str(DATA),'marker':PROFILE,'database':'setl8_back_dev3000','address':'127.0.0.1','port':55456}:raise RuntimeError('PostgreSQL identity mismatch; no takeover')
    return r
def checked(resource,state):
    record=state.get(resource);port=8792 if resource=='gateway' else 55456
    if not record:
        if occupied(port)or listeners(port):raise RuntimeError(f'unowned port{port}; refusing takeover')
        return None
    current=process(record['pid'])
    if current is None:
        if occupied(port)or listeners(port):raise RuntimeError(f'port{port} has changed owner')
        return None
    if current!=record['identity']:raise RuntimeError(resource+' PID/start/command identity changed; refusing signal')
    if listeners(port)!={record['pid']}:raise RuntimeError(resource+' listener ownership mismatch')
    if resource=='gateway':
        if sha(record['executable'])!=record['sha256']or f"{record['executable']} dev3000 serve"not in current:raise RuntimeError('gateway executable identity mismatch')
    else:
        pidfile=(DATA/'postmaster.pid').read_text().splitlines()
        if int(pidfile[0])!=record['pid']or pidfile[1]!=str(DATA)or pidfile[3]!='55456'or f'-D {DATA}'not in current:raise RuntimeError('PostgreSQL process/directory mismatch')
    return record

def compiled_inputs():
    paths=[]
    for folder in ['crates','runtime']:
        paths += [p for p in (ROOT/folder).rglob('*') if p.is_file() and (p.suffix=='.rs' or p.name=='Cargo.toml')]
    paths += list((ROOT/'dependencies/devnet-history').rglob('*.json'))
    paths += list((ROOT/'development_migrations').glob('*.sql'))+list((ROOT/'fixtures/practice').glob('*.json'))
    paths += [ROOT/'Cargo.toml',ROOT/'Cargo.lock',ROOT/'rust-toolchain.toml',ROOT/'interfaces/sdk-pin.json',ROOT/'interfaces/runtime-pin.json']+list((ROOT/'migrations').glob('*.sql'))
    return {str(p.relative_to(ROOT)):sha(p) for p in sorted(paths)}

def migration_inputs():
    return {p.name:sha(p) for p in sorted((ROOT/'migrations').glob('*.sql'))}

def freshness(recipe, current_source=None, current_migrations=None):
    current_source=compiled_inputs() if current_source is None else current_source
    current_migrations=migration_inputs() if current_migrations is None else current_migrations
    old=recipe['source_sha256']; migrations=recipe['migration_sha256']
    changed=sorted(p for p in set(old)|set(current_source) if old.get(p)!=current_source.get(p))
    changed_migrations=sorted(p for p in set(migrations)|set(current_migrations) if migrations.get(p)!=current_migrations.get(p))
    return {'fresh':not changed and not changed_migrations,'changed_inputs':changed,'changed_migrations':changed_migrations}

def require_fresh(state):
    result=freshness(state['build'])
    if not result['fresh']:
        active=checked('gateway',state) is not None or checked('postgres',state) is not None
        if result['changed_migrations']:raise RuntimeError('migration_changed_requires_review: '+','.join(result['changed_migrations'])+'; no implicit migration/build')
        action='stop only owned newprofile resources, then ' if active else ''
        raise RuntimeError('needs_build: '+','.join(result['changed_inputs'])+'; '+action+'python3 '+str(ROOT/'tools/dev3000.py')+' build; active or borrowed resources were not restarted')
    # Recorded pins do not bless an edited immutable source tree.
    pin=json.loads((ROOT/'interfaces/runtime-pin.json').read_text())
    for name,digest in pin['files'].items():
        if sha(ROOT/'vendor/lev'/name)!=digest:raise RuntimeError('immutable runtime drift; reviewed export required')
    pin=json.loads((ROOT/'interfaces/sdk-pin.json').read_text())
    for name,digest in pin['files'].items():
        if sha(ROOT/'.deps/setl8-sdk-0.1.0-dev.4'/name)!=digest:raise RuntimeError('immutable SDK drift; reviewed artifact required')
    return result

def build():
    if not STATE.exists() and (occupied(8792) or occupied(55456) or listeners(8792) or listeners(55456)):raise RuntimeError('unowned newprofile ports; no build/takeover')
    if STATE.exists():
        existing=load();marker()
        if checked('gateway',existing) or checked('postgres',existing):raise RuntimeError('stop only owned newprofile services before build; no active/borrowed rebuild')
        if existing.get('build',{}).get('migration_sha256') != migration_inputs():raise RuntimeError('migration_changed_requires_review; no automatic schema change')
    run([sys.executable,'tools/provision_sdk.py','--check'],'sdk-check.log')
    run([sys.executable,'tools/evidence.py','check','--sdk',ROOT/'.deps/setl8-sdk-0.1.0-dev.4'],'runtime-check.log')
    migration_names=sorted(p.name for p in (ROOT/'migrations').glob('*.sql'))
    if len(migration_names)!=14 or not migration_names[-1].startswith('0014_'):raise RuntimeError('unexpected normal migration set; review before initialization')
    run(['cargo','build','-p','setl8-gateway','--locked','--offline'],'build.log',timeout=240)
    executable=BASE/'build/debug/setl8-gateway';digest=sha(executable);dest=BASE/'bin'/('setl8-gateway-'+digest);dest.parent.mkdir(exist_ok=True)
    if not dest.exists():shutil.copy2(executable,dest);dest.chmod(0o555)
    if sha(dest)!=digest:raise RuntimeError('copied immutable executable mismatch')
    record={'executable':str(dest),'sha256':digest,'built_unix_ns':str(time.time_ns()),'source_sha256':compiled_inputs(),'migration_sha256':migration_inputs(),'development_extension_sha256':{str(p.relative_to(ROOT)):sha(p)for p in sorted((ROOT/'development_migrations').glob('*.sql'))}}
    save(BASE/'build.json',record)
    if STATE.exists():
        state=load();state['build']=record;save(STATE,state)
    return record

def start(owner):
    state=load();ownership={'requested_owner':owner,'gateway':'borrowed','postgres':'borrowed'}
    if not(BASE/'profile.json').exists():
        if STATE.exists()or DATA.exists()or occupied(55456)or occupied(8792)or listeners(55456)or listeners(8792):raise RuntimeError('unidentified data/state/ports; no adoption/reset')
        recipe=build();save(BASE/'profile.json',IDENTITY);state.update(phase='initializing',build=recipe);save(STATE,state)
        run([PG/'initdb','-D',DATA,'--auth=trust','--no-locale','--encoding=UTF8'],'initdb.log')
        with(DATA/'postgresql.conf').open('a')as f:f.write("\nlisten_addresses='127.0.0.1'\nport=55456\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.profile='setl8-localhost3000-v1'\n")
    else:
        marker()
        if state['phase']=='uninitialized'or not(DATA/'PG_VERSION').exists():raise RuntimeError('partial initialization requires inspection; no reset')
        require_fresh(state)
    pg=checked('postgres',state)
    if pg is not None and pg['owner']==owner:ownership['postgres']='owned'
    if pg is None:
        if occupied(55456):raise RuntimeError('unowned55456')
        run([PG/'pg_ctl','-D',DATA,'-l',BASE/'postgres.log','start','-w','-t','15'],'postgres-start.log')
        pid=int((DATA/'postmaster.pid').read_text().splitlines()[0]);state['postgres']={'pid':pid,'identity':process(pid),'data_directory':str(DATA),'owner':owner};save(STATE,state);ownership['postgres']='owned'
    if state['phase']=='initializing':
        # Only a new cluster just initialized by this profile may create this database.
        run([PG/'createdb','-h','127.0.0.1','-p','55456','setl8_back_dev3000'],'createdb.log');state['phase']='database_created';save(STATE,state)
    db_identity()
    if state['phase']=='database_created':
        run([state['build']['executable'],'dev3000','migrate'],'migrate.log');state['phase']='migrated';save(STATE,state)
    if state['phase']not in ['migrated','running','stopped']:raise RuntimeError('partial initialization state requires review')
    recipe=state['build']
    if sha(recipe['executable'])!=recipe['sha256']:raise RuntimeError('reviewed executable hash mismatch')
    gateway=checked('gateway',state)
    if gateway is not None and gateway['owner']==owner:ownership['gateway']='owned'
    if gateway is None:
        with(BASE/'gateway.log').open('ab')as log:
            child=subprocess.Popen([recipe['executable'],'dev3000','serve'],cwd=ROOT,env=ENV,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
        identity=None
        for _ in range(30):
            identity=process(child.pid)
            if identity and recipe['executable']in identity:break
            if child.poll()is not None:raise RuntimeError('new gateway exited; inspect gateway.log')
            time.sleep(.05)
        state['gateway']={'pid':child.pid,'identity':identity,'executable':recipe['executable'],'sha256':recipe['sha256'],'owner':owner};save(STATE,state);ownership['gateway']='owned'
        for _ in range(60):
            if child.poll()is not None:raise RuntimeError('new gateway exited; inspect retained log')
            if occupied(8792):break
            time.sleep(.1)
    state['phase']='running';save(STATE,state)
    result=status()
    if not result['ready']:raise RuntimeError('API/database readiness failed; inspect owned handles before retry')
    result['ownership']=ownership;return result

def api_ready():
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    req=urllib.request.Request(API+'/dev3000/ready',headers={'Origin':ORIGIN})
    with opener.open(req,timeout=4)as response:
        v=json.load(response)
        return response.status==200 and v.get('ready')is True and v.get('profile')==PROFILE and v.get('database_ready')is True

def status(check_freshness=True):
    state=load();result={**IDENTITY,'ready':False,'database_ready':False,'api_ready':False,'gateway':None,'postgres':None,'phase':state['phase']}
    if state['phase']=='uninitialized':
        checked('gateway',state);checked('postgres',state);return result
    marker();result['source_freshness']=require_fresh(state) if check_freshness else freshness(state['build']);result['gateway']=checked('gateway',state);result['postgres']=checked('postgres',state)
    if result['postgres']:
        db_identity()
        version=sql("SELECT json_build_object('schema',max(version),'successful',bool_and(success)) FROM _sqlx_migrations")
        result['database_ready']=version=={'schema':14,'successful':True}
    if result['gateway']and result['database_ready']:result['api_ready']=api_ready()
    result['ready']=result['database_ready']and result['api_ready'];return result

def stop(owner):
    state=load();ownership={'requested_owner':owner,'gateway':'absent','postgres':'absent'}
    if state['phase']=='uninitialized':return {**status(),'ownership':ownership}
    marker();gateway=checked('gateway',state)
    if gateway:
        if owner and gateway['owner']!=owner:ownership['gateway']='borrowed'
        else:
            os.kill(gateway['pid'],signal.SIGINT)
            for _ in range(100):
                if process(gateway['pid'])is None and not occupied(8792):break
                time.sleep(.1)
            else:raise RuntimeError('gateway graceful stop failed; no force kill')
            state['gateway']=None;save(STATE,state);ownership['gateway']='stopped'
    pg=checked('postgres',state)
    if pg:
        if(owner and pg['owner']!=owner)or checked('gateway',state):ownership['postgres']='borrowed'
        else:
            db_identity();run([PG/'pg_ctl','-D',DATA,'stop','-m','fast','-w','-t','15'],'postgres-stop.log');state['postgres']=None;save(STATE,state);ownership['postgres']='stopped'
    state['phase']='running'if state.get('gateway')else'stopped';save(STATE,state)
    return {**status(check_freshness=False),'ownership':ownership}

def main():
    p=argparse.ArgumentParser();p.add_argument('command',choices=['start','status','stop','build']);p.add_argument('--owner');a=p.parse_args()
    if a.owner and not re.fullmatch(r'[A-Za-z0-9_.:-]{1,100}',a.owner):raise RuntimeError('bounded public owner ID required')
    BASE.mkdir(parents=True,exist_ok=True)
    with(BASE/'operator.lock').open('a')as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        out=start(a.owner or'manual-dev3000')if a.command=='start'else stop(a.owner)if a.command=='stop'else {'profile':PROFILE,'build':build(),'ready':False}if a.command=='build'else status()
    print(json.dumps(out))
if __name__=='__main__':
    try:main()
    except (RuntimeError,AssertionError,OSError,ValueError,KeyError,subprocess.SubprocessError)as e:
        print(json.dumps({'profile':PROFILE,'ready':False,'error':str(e),'automatic_reset_or_takeover':False}),file=sys.stderr);raise SystemExit(1)
