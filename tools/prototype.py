#!/usr/bin/env python3
"""Explicit, isolated synthetic prototype. Never connects to the source database.
No automatic fixture seeding or worker/feed service. Private keys stay in driver memory.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BASE = ROOT / '.local/prototype'
DATA = BASE / 'postgres'
PG = Path(os.environ.get('SETL8_PG_BIN', '/opt/homebrew/opt/postgresql@15/bin')).resolve()
URL = 'postgresql://127.0.0.1:55450/setl8_back_prototype'
AUDIENCE = 'http://127.0.0.1:8790'
BINARY = BASE / 'bin/setl8-gateway'
ENV = {k:v for k,v in os.environ.items() if not k.startswith('PG')}
ENV.update(SETL8_DATABASE_URL=URL)


def write(path, value):
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(value, indent=2)+'\n')
    temporary.replace(path)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(command, name, **kwargs):
    with (BASE / (name+'.log')).open('a') as log:
        result = subprocess.run([str(x) for x in command], cwd=ROOT, env=ENV,
                                stdout=log, stderr=subprocess.STDOUT, timeout=180, **kwargs)
    if result.returncode:
        raise RuntimeError(f'{name} failed ({result.returncode}): {BASE / (name+".log")}')


def occupied(port):
    with socket.socket() as sock:
        sock.settimeout(1)
        return sock.connect_ex(('127.0.0.1', port)) == 0


def process(pid):
    out = subprocess.run(['ps','-p',str(pid),'-o','lstart=','-o','command='], text=True, capture_output=True)
    return out.stdout.strip() if out.returncode == 0 else None


def marker():
    record = json.loads((BASE/'profile.json').read_text())
    if record != {'profile':'setl8-prototype-v1','root':str(BASE),'database':URL}:
        raise RuntimeError('prototype profile identity mismatch')


def database_identity():
    marker()
    query = "SELECT json_build_object('directory',current_setting('data_directory'),'identity',current_setting('setl8.prototype',true),'database',current_database(),'address',host(inet_server_addr()),'port',inet_server_port())"
    result = subprocess.run([str(PG/'psql'), URL, '-XqAt', '-v','ON_ERROR_STOP=1','-c',query],
                            env={**ENV,'PGOPTIONS':'-c default_transaction_read_only=on -c statement_timeout=3000'},
                            capture_output=True, text=True, timeout=5, check=True)
    identity = json.loads(result.stdout)
    if identity != {'directory':str(DATA),'identity':'setl8-prototype-v1','database':'setl8_back_prototype','address':'127.0.0.1','port':55450}:
        raise RuntimeError('prototype server/database identity mismatch')
    return identity


def gateway_record():
    path=BASE/'gateway-process.json'
    if not path.exists(): return None
    record=json.loads(path.read_text())
    current=process(record['pid'])
    if current is None: return None
    if current != record['process'] or record['executable'] != str(BINARY) or sha(BINARY) != record['sha256']:
        raise RuntimeError('gateway process identity changed; refusing signal/reuse')
    if f'{BINARY} prototype serve {BASE / "gateway.json"}' not in current:
        raise RuntimeError('gateway command identity mismatch')
    return record


def postgres_record():
    pidfile=DATA/'postmaster.pid'
    if not pidfile.exists(): return None
    lines=pidfile.read_text().splitlines()
    pid=int(lines[0]); current=process(pid)
    if current is None: return None
    if Path(lines[1]) != DATA or lines[3] != '55450' or f'-D {DATA}' not in current:
        raise RuntimeError('PostgreSQL process identity mismatch')
    database_identity()
    return {'pid':pid,'data_directory':str(DATA),'process':current}


def health():
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(AUDIENCE+'/healthz', timeout=2) as response:
        return response.status == 200 and json.load(response) == {'status':'alive'}


def start_postgres():
    marker()
    if postgres_record(): return
    if occupied(55450): raise RuntimeError('55450 occupied; refusing takeover')
    run([PG/'pg_ctl','-D',DATA,'-l',BASE/'postgres.log','start','-w','-t','15'],'postgres-start')
    # setup creates the database before database_identity is available.


def start_gateway():
    database_identity()
    existing=gateway_record()
    if existing:
        if not health(): raise RuntimeError('identified prototype gateway is unhealthy')
        return existing
    if occupied(8790): raise RuntimeError('8790 occupied; refusing takeover')
    expected=json.loads((BASE/'build.json').read_text())
    if sha(BINARY) != expected['executable_sha256']: raise RuntimeError('prototype executable hash mismatch; explicit setup required')
    with (BASE/'gateway.log').open('ab') as log:
        child=subprocess.Popen([str(BINARY),'prototype','serve',str(BASE/'gateway.json')],cwd=ROOT,env=ENV,
                               stdin=subprocess.DEVNULL,stdout=log,stderr=log,start_new_session=True)
    identity=None
    for _ in range(50):
        identity=process(child.pid)
        if identity and str(BINARY) in identity: break
        time.sleep(.05)
    record={'pid':child.pid,'process':identity,'executable':str(BINARY),'sha256':sha(BINARY),'address':'127.0.0.1:8790','database':URL,'log':str(BASE/'gateway.log')}
    write(BASE/'gateway-process.json',record)
    for _ in range(60):
        if child.poll() is not None: raise RuntimeError(f'prototype gateway exited; see {BASE / "gateway.log"}')
        try:
            if health(): return record
        except (OSError,ValueError): pass
        time.sleep(.1)
    raise RuntimeError(f'prototype health timeout; process retained for status/stop: {child.pid}')


def stop_gateway():
    record=gateway_record()
    if not record:
        if occupied(8790): raise RuntimeError('unidentified 8790 listener; refusing signal')
        return
    os.kill(record['pid'],signal.SIGINT)
    deadline=time.monotonic()+12
    while process(record['pid']) is not None and time.monotonic()<deadline:
        # A child from start_gateway may become a zombie until reaped.
        try: os.waitpid(record['pid'],os.WNOHANG)
        except ChildProcessError: pass
        time.sleep(.1)
    if process(record['pid']) is not None: raise RuntimeError('gateway did not stop in grace period; no force kill sent')
    if occupied(8790): raise RuntimeError('8790 remains occupied; refusing replacement')


def setup(origin):
    BASE.mkdir(parents=True,exist_ok=True)
    if (BASE/'profile.json').exists():
        marker()
        if gateway_record(): raise RuntimeError('stop prototype before rebuilding; source services are unrelated')
        if json.loads((BASE/'gateway.json').read_text())['browser_origin'] != origin:
            raise RuntimeError('existing prototype origin differs; configuration is preserved')
    else:
        if DATA.exists(): raise RuntimeError('unidentified data directory; refusing adoption')
        if occupied(55450) or occupied(8790): raise RuntimeError('prototype ports occupied; refusing takeover')
        write(BASE/'profile.json',{'profile':'setl8-prototype-v1','root':str(BASE),'database':URL})
        write(BASE/'gateway.json',{'audience':AUDIENCE,'browser_origin':origin,'admin_wallets':[]})
    run(['python3','tools/provision_sdk.py'],'sdk-check')
    run(['python3','tools/evidence.py','check'],'runtime-check')
    run(['cargo','build','-p','setl8-gateway','--locked','--target-dir',BASE/'build'],'build')
    (BASE/'bin').mkdir(exist_ok=True)
    shutil.copy2(BASE/'build/debug/setl8-gateway',BINARY)
    write(BASE/'build.json',{'executable':str(BINARY),'executable_sha256':sha(BINARY),'built_unix_ns':str(time.time_ns())})
    if not (DATA/'PG_VERSION').exists():
        run([PG/'initdb','-D',DATA,'--auth=trust','--no-locale','--encoding=UTF8'],'initdb')
        with (DATA/'postgresql.conf').open('a') as config:
            config.write("\nlisten_addresses='127.0.0.1'\nport=55450\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.prototype='setl8-prototype-v1'\n")
    start_postgres()
    exists=subprocess.check_output([str(PG/'psql'),'-h','127.0.0.1','-p','55450','-d','postgres','-XqAt','-c',"SELECT 1 FROM pg_database WHERE datname='setl8_back_prototype'"],env=ENV,text=True,timeout=5).strip()
    if not exists: run([PG/'createdb','-h','127.0.0.1','-p','55450','setl8_back_prototype'],'createdb')
    database_identity()
    run([BINARY,'prototype','migrate'],'migrate')
    return {'setup':True,'seeded_accounts':False,'database':URL,'build':json.loads((BASE/'build.json').read_text())}


def status():
    marker()
    return {'profile':'setl8-prototype-v1','purpose':'synthetic_test','database':URL,'postgres':postgres_record(),
            'gateway':gateway_record(),'config':json.loads((BASE/'gateway.json').read_text()),'log_directory':str(BASE),
            'live_admission':'disabled','production_reorder_window_ns':None,'lifecycle':'operator_only'}


def cli():
    parser=argparse.ArgumentParser(description=__doc__)
    sub=parser.add_subparsers(dest='command',required=True)
    sub.add_parser('setup').add_argument('--browser-origin',default='http://127.0.0.1:5173')
    for name in ['start','status','stop','restart-gateway','demo']: sub.add_parser(name)
    sub.add_parser('init').add_argument('--trader',required=True)
    for name in ['work','recover']: sub.add_parser(name).add_argument('account')
    p=sub.add_parser('advance');p.add_argument('account');p.add_argument('second');p.add_argument('synthetic_usd')
    p=sub.add_parser('tick');p.add_argument('account');p.add_argument('second')
    p=sub.add_parser('drain');p.add_argument('account');p.add_argument('request_key')
    args=parser.parse_args()
    # Reject malformed origins before making any profile files or starting services.
    if args.command=='setup':
        prefix='http://127.0.0.1:'
        suffix=args.browser_origin.removeprefix(prefix)
        if not args.browser_origin.startswith(prefix) or not suffix.isascii() or not suffix.isdecimal() or not (0<int(suffix)<65536) or str(int(suffix))!=suffix:
            parser.error('browser origin must be exact http://127.0.0.1:PORT')
    BASE.mkdir(parents=True,exist_ok=True)
    with (BASE/'operator.lock').open('a') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        if args.command=='setup': result=setup(args.browser_origin)
        elif args.command=='status': result=status()
        elif args.command=='start': start_postgres();result=start_gateway()
        elif args.command=='stop':
            marker();stop_gateway()
            if postgres_record(): run([PG/'pg_ctl','-D',DATA,'stop','-m','fast','-w','-t','15'],'postgres-stop')
            elif occupied(55450): raise RuntimeError('unidentified 55450 listener; refusing signal')
            result={'prototype_stopped':True,'data_preserved':True}
        elif args.command=='restart-gateway': stop_gateway();result=start_gateway()
        else:
            database_identity()
            command=[str(BINARY),'prototype',args.command]
            if args.command=='init': command.append(args.trader)
            elif args.command in ['work','recover','advance','tick','drain']:
                command.append(args.account)
                if args.command in ['advance','tick']: command.append(args.second)
                if args.command=='advance':command.append(args.synthetic_usd)
                if args.command=='drain':command.append(args.request_key)
            # Demo orchestrates gateway restart through this same guarded tool.
            fcntl.flock(lock,fcntl.LOCK_UN)
            with (BASE/'driver.lock').open('a') as driver_lock:
                fcntl.flock(driver_lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
                stamp=str(time.time_ns()); log=BASE/f'{args.command}-{stamp}.log'
                stdout=BASE/f'{args.command}-{stamp}.stdout'
                stderr=BASE/f'{args.command}-{stamp}.stderr'
                with stdout.open('w') as output, stderr.open('w') as errors:
                    child=subprocess.Popen(command,cwd=ROOT,env=ENV,stdout=output,stderr=errors,start_new_session=True)
                    try:
                        code=child.wait(timeout=100)
                    except subprocess.TimeoutExpired:
                        # Only this newly created driver/worker process group. Managed
                        # gateways start their own sessions and are never in this group.
                        os.killpg(child.pid,signal.SIGTERM)
                        try: child.wait(timeout=5)
                        except subprocess.TimeoutExpired:
                            os.killpg(child.pid,signal.SIGKILL); child.wait(timeout=5)
                        log.write_text(stdout.read_text()+stderr.read_text())
                        raise RuntimeError(f'prototype driver timeout; owned process group stopped; {log}')
                log.write_text(stdout.read_text()+stderr.read_text())
                if code:raise RuntimeError(f'prototype {args.command} failed ({code}); {log}')
                result=json.loads(stdout.read_text())
                if args.command=='demo':
                    artifact=BASE/f'demo-{stamp}.json';write(artifact,result)
                    result={'passed':True,'purpose':'synthetic_test','account':result['fixture']['account'],'trader':result['fixture']['trader'],
                            'journals':len(result['journals']),'artifact':str(artifact),'private_key_persisted':False}
        print(json.dumps(result,indent=2))


if __name__=='__main__':
    try: cli()
    except (RuntimeError,OSError,subprocess.SubprocessError,ValueError,KeyError) as exc:
        raise SystemExit(str(exc))
