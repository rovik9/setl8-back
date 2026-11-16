#!/usr/bin/env python3
"""Focused P30 app validation, only a new disposable55451 fixture; all existing databases read-only."""
import json
import os
from pathlib import Path
import socket
import subprocess
import time
import milestone5_validate as prior
import p30_store_import as importer

ROOT=Path(__file__).resolve().parents[1]
PG=Path('/opt/homebrew/opt/postgresql@15/bin')
URL='postgresql://127.0.0.1:55451/setl8_purchase_fixture'
SOURCES={'source':'postgresql://127.0.0.1:55438/setl8_back_local','prototype':'postgresql://127.0.0.1:55450/setl8_back_prototype'}


def main():
    with socket.socket()as s:
        if s.connect_ex(('127.0.0.1',55451))==0:raise SystemExit('disposable fixture port occupied; no takeover')
    base=ROOT/'.local/purchase-foundation'/('p30-validation-'+str(time.time_ns()));base.mkdir();data=base/'postgres'
    env={**os.environ,'SETL8_PURCHASE_TEST_DATABASE_URL':URL,'CARGO_TARGET_DIR':str(ROOT/'.local/purchase-foundation/target')};started=False;passed=[];error=None;preserved={}
    def run(command,log,input=None):
        with (base/log).open('wb')as out:r=subprocess.run([str(c)for c in command],cwd=ROOT,env=env,input=input,stdout=out,stderr=subprocess.STDOUT,timeout=180)
        if r.returncode:raise RuntimeError(log+' exit '+str(r.returncode))
        passed.append(log)
    for label,url in SOURCES.items():
        prior.SOURCE=url;(base/(label+'-before.json')).write_text(json.dumps(prior.snapshot(),sort_keys=True))
    try:
        run([PG/'initdb','-D',data,'--auth=trust','--no-locale','--encoding=UTF8'],'initdb.log')
        with (data/'postgresql.conf').open('a')as out:out.write("\nlisten_addresses='127.0.0.1'\nport=55451\nunix_socket_directories=''\nfsync=on\nsynchronous_commit=on\nfull_page_writes=on\nsetl8.validation_fixture='purchase-foundation-v1'\n")
        run([PG/'pg_ctl','-D',data,'-l',base/'postgres.log','start','-w'],'start.log');started=True
        run([PG/'createdb','-h','127.0.0.1','-p','55451','setl8_purchase_fixture'],'createdb.log')
        run(['cargo','test','-p','setl8-gateway','--locked','--features','purchase-fixture','--test','p30_observed','--','--ignored','--skip','p30_imported_public_dto_conformance','--test-threads=1'],'http.log')
        bundle=importer.rows()
        # Manufactured off-chain attempt versus recorded actual A1 receipt, in this disposable DB only.
        # No A1 login, private key, wallet prompt, synthetic transaction or chain submission is involved.
        origin=bundle['origin'];wallet=bundle['wallet'];account=bundle['account'];quote_id=importer.p.sha(b'p30 synthetic mismatch quote');attempt_id=importer.p.sha(b'p30 synthetic mismatch attempt')
        charge=importer.actual_charge(origin);wrong=json.loads(json.dumps(charge));wrong_price=int(charge['tier_price_atoms'])+1;wrong_fee=(wrong_price*int(charge['purchase_fee_bps'])+9999)//10000;wrong.update(tier_price_atoms=str(wrong_price),purchase_fee_atoms=str(wrong_fee),total_token_debit_atoms=str(wrong_price+wrong_fee))
        quote={'evidence_purpose':'synthetic_test','wallet':origin['wallet'],'expected_account':account,'next_challenge_id':'0','offer':{'tier_index':'0','account_size_micro_usd':origin['account_size_micro_usd'],'charge':wrong}}
        context={'quote_id':quote_id,'expected_account':account,'message_sha256':origin['message_sha256'],'recent_blockhash':None,'last_valid_block_height':None}
        status={'api_version':'1','purchase_version':'1','format':'setl8-purchase-read-v1','evidence_purpose':'synthetic_test','purchase_id':attempt_id,'quote_id':quote_id,'wallet':origin['wallet'],'transaction_signature':origin['transaction_signature'],'expected_account':account,'expected_message_sha256':origin['message_sha256'],'recovery':{'action':'reconcile_before_repayment','unreported_signature_known':False},'submission':{'state':'submitted','basis':'client_report'},'chain':{'state':'unknown'},'verification':{'state':'pending','actual_charge':None,'quote_match':'not_checked'},'indexing':{'state':'not_started'},'verified_account':None,'updated_unix_ns':'1'}
        record={'context':context,'status':status}
        q=importer.q;j=importer.j;digest=lambda v:importer.p.sha(importer.p.canonical(v))
        seed=f"BEGIN; INSERT INTO purchase_records(kind,id,wallet,deployment,payload,sha256) VALUES('quote',{q(quote_id)},{q(wallet)},{q(importer.DEPLOYMENT)},{j(quote)},{q(digest(quote))}),('attempt',{q(attempt_id)},{q(wallet)},{q(importer.DEPLOYMENT)},{j(record)},{q(digest(record))}); UPDATE purchase_clock SET revision=revision+1; INSERT INTO purchase_versions(revision,kind,entity,wallet,deployment,payload,sha256) SELECT revision,'purchase',{q(attempt_id)},{q(wallet)},{q(importer.DEPLOYMENT)},{j(status)},{q(digest(status))} FROM purchase_clock; INSERT INTO purchase_signatures(deployment,signature,wallet,context_sha256,purchase_id) VALUES({q(importer.DEPLOYMENT)},{q(origin['transaction_signature'])},{q(wallet)},{q(digest(context))},{q(attempt_id)}); COMMIT;"
        run([PG/'psql',URL,'-X','-qAt','-v','ON_ERROR_STOP=1'],'synthetic-attempt-context.log',seed.encode())
        sql=importer.sql(bundle,_fixture_guard=True)
        run([PG/'psql',URL,'-X','-qAt','-v','ON_ERROR_STOP=1'],'import-first.log',sql)
        read=lambda query:subprocess.check_output([str(PG/'psql'),URL,'-X','-qAt','-v','ON_ERROR_STOP=1','-c','BEGIN READ ONLY; '+query+'; COMMIT;'],text=True,env={**env,'PGOPTIONS':'-c default_transaction_read_only=on -c statement_timeout=10000'}).strip()
        before=read('SELECT revision::text FROM purchase_clock')
        run([PG/'psql',URL,'-X','-qAt','-v','ON_ERROR_STOP=1'],'import-idempotent.log',sql)
        assert before==read('SELECT revision::text FROM purchase_clock')
        assert read("SELECT count(*) FROM purchase_chain_imports")==str(len(bundle["rows"])+1)
        matched=json.loads(read(f"SELECT payload FROM purchase_versions WHERE kind='purchase' AND entity={q(attempt_id)} ORDER BY revision DESC LIMIT 1"))
        assert matched['verification']['state']=='blocked' and matched['verification']['quote_match']=='different' and matched['verification']['actual_charge']==charge and matched['verified_account']is None and matched['indexing']['state']=='indexed'
        assert matched['expected_message_sha256']==context['message_sha256']
        assert read(f"SELECT payload->'origin'->>'history' FROM purchase_versions WHERE kind='ownership' AND entity={q(account)} ORDER BY revision DESC LIMIT 1")=='verified_origin_only'
        stored_hash=read(f"SELECT sha256 FROM purchase_versions WHERE kind='purchase' AND entity={q(attempt_id)} ORDER BY revision DESC LIMIT 1")
        assert stored_hash==digest(matched)
        run(['cargo','test','-p','setl8-gateway','--locked','--features','purchase-fixture','--test','p30_observed','p30_imported_public_dto_conformance','--','--ignored','--test-threads=1'],'public-dto.log')
        # Hypothetical ambiguous fee metadata is a synthetic branch check, never an actual observation.
        hypothetical=json.loads(json.dumps({k:v for k,v in bundle.items()if k!='blobs'}));hypothetical['origin'].update(reported_pool_credit_atoms='1',reported_platform_credit_atoms='0',reported_fee_atoms='1',reported_token_debit_atoms='2');hypothetical['snapshot_id']='synthetic_ambiguous_fee_fixture_only'
        run([PG/'psql',URL,'-X','-qAt','-v','ON_ERROR_STOP=1'],'synthetic-ambiguous-match.log',('BEGIN; SELECT revision FROM purchase_clock WHERE singleton FOR UPDATE; '+importer.reconcile_sql(hypothetical)+' COMMIT;').encode())
        unknown=json.loads(read(f"SELECT payload FROM purchase_versions WHERE kind='purchase' AND entity={q(attempt_id)} ORDER BY revision DESC LIMIT 1"))
        assert unknown['verification']['state']=='blocked' and unknown['verification']['quote_match']=='not_checked' and unknown['verification']['actual_charge']is None and unknown['verified_account']is None
        # Raw/provenance survive new connections; no evaluator account was registered.
        assert read("SELECT count(*) FROM accounts")=='0'
        assert read("SELECT count(*) FROM ordered_inputs")=='0'
        run(['cargo','test','-p','setl8-gateway','--locked','--lib'],'gateway-lib.log')
        run(['cargo','clippy','-p','setl8-gateway','--locked','--all-targets','--all-features','--','-D','warnings'],'clippy.log')
        run(['cargo','fmt','-p','setl8-gateway','--check'],'fmt.log')
    except Exception as e:error=str(e)
    finally:
        if started:run([PG/'pg_ctl','-D',data,'stop','-m','fast','-w'],'stop.log')
        for label,url in SOURCES.items():
            prior.SOURCE=url;after=prior.snapshot();before=json.loads((base/(label+'-before.json')).read_text());assert all(all(after[t].get(k)==v for k,v in rows.items())for t,rows in before.items())
            (base/(label+'-after.json')).write_text(json.dumps(after,sort_keys=True));preserved[label]=sum(map(len,before.values()))
        result={'directory':str(base),'passed_logs':passed,'failure':error,'fixture_stopped':started,'preserved_rows':preserved,'focused_http_groups':2,'source_or_prototype_writes':False,'services_activated':False}
        (base/'validation.json').write_text(json.dumps(result,indent=2)+'\n');(ROOT/'.local/purchase-foundation/latest-p30-profile-validation.txt').write_text(str(base));print(json.dumps(result))
    if error:raise SystemExit(1)


if __name__=='__main__':main()
