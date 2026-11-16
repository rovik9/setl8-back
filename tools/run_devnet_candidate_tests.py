from pathlib import Path
import subprocess,socket,os,json,datetime
root=Path(__file__).resolve().parents[1];pg=Path('/opt/homebrew/opt/postgresql@15/bin')
base=root/'.local/devnet-validation'/datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%dT%H%M%SZ');data=base/'postgres';base.mkdir(parents=True,exist_ok=False)
with socket.socket() as sock:
 assert sock.connect_ex(('127.0.0.1',55460))!=0,'port already owned; no takeover'
env={k:v for k,v in os.environ.items() if not k.startswith('PG')}
def run(args):
 p=subprocess.run([str(a) for a in args],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
 with (base/'commands.log').open('a') as f: f.write('COMMAND '+str(args)+'\n'+p.stdout+'\n')
 if p.returncode: raise RuntimeError(p.stdout)
 return p.stdout
started=False
try:
 run([pg/'initdb','-D',data,'-A','trust','--no-locale'])
 with (data/'postgresql.conf').open('a') as f:f.write("\nlisten_addresses='127.0.0.1'\nport=55460\nunix_socket_directories=''\nsetl8.validation_fixture='devnet-consumer-v1'\n")
 run([pg/'pg_ctl','-D',data,'-l',base/'postgres.log','-w','start']);started=True
 run([pg/'createdb','-h','127.0.0.1','-p','55460','setl8_devnet_candidate_test'])
 env['SETL8_DEVNET_CANDIDATE_TEST_DATABASE_URL']='postgresql://127.0.0.1:55460/setl8_devnet_candidate_test'
 result=run(['cargo','test','-p','setl8-gateway','--test','devnet_candidate','--locked','--offline','--','--ignored','--test-threads=1'])
 print(result)
 print(run(['cargo','test','-p','setl8-gateway','--lib','--locked','--offline','devnet_execution::worker::tests::durable_finite_job_lease_replay_and_expiry','--','--ignored','--test-threads=1']))
 print(run(['cargo','test','-p','setl8-gateway','--lib','--locked','--offline','devnet_execution::worker::tests::prepared_message_rolls_back_with_work_context','--','--ignored','--test-threads=1']))
 print(run(['cargo','test','-p','setl8-gateway','--lib','--locked','--offline','devnet_execution::jobs::tests::request_recovery_subject_and_conflict_are_scoped','--','--ignored','--test-threads=1']))
 print(run(['cargo','test','-p','setl8-gateway','--lib','--locked','--offline','devnet_execution::evidence::tests::immutable_evidence_and_attempt_guards','--','--ignored','--test-threads=1']))
 print(run(['cargo','test','-p','setl8-gateway','--lib','--locked','--offline','devnet_execution::signer_transport::tests::lost_output_restart_cancel_and_race_never_repeat_release','--','--ignored','--test-threads=1']))
 (base/'result.json').write_text(json.dumps({'status':'passed','mode':'isolated_disposable_fixture','database_url':env['SETL8_DEVNET_CANDIDATE_TEST_DATABASE_URL'],'directory':str(base),'existing_services_touched':False},indent=2)+'\n')
finally:
 if started:
  assert (data/'postmaster.pid').read_text().splitlines()[1]==str(data),'owned directory identity'
  run([pg/'pg_ctl','-D',data,'-m','fast','-w','stop'])
 print('Retained fixture evidence: '+str(base)+'; disposable PostgreSQL stopped')
