#!/usr/bin/env python3
"""Trusted fixed capture import into only the marked isolated store. No HTTP upload or caller data file."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import p30_acquire as p
import p30_trusted_evidence as trusted

URL='postgresql://127.0.0.1:55452/setl8_p30_isolated'
PG=Path('/opt/homebrew/opt/postgresql@15/bin')
DEPLOYMENT='p30-devnet-rehearsal-v1'


def q(value):return "'"+value.replace("'","''")+"'"
def j(value):return q(p.canonical(value).decode())+'::jsonb'


def rows():
    origin,old=trusted.historical();plan=old['plan'];wallet=plan['wallet_hex'];account=plan['owned_account_hex']
    if origin['account']!=plan['owned_records'][0]['address']or origin['wallet']!=plan['wallet']:raise p.Unavailable('historical_fixed_owner_binding')
    base={'account':account,'account_address':origin['account'],'trader':origin['wallet'],'challenge_id':origin['challenge_id'],'tier_index':origin['tier_index'],'account_size_micro_usd':origin['account_size_micro_usd'],'opened_phase':'1','opened_time_unix_s':origin['opened_time_unix_s'],'origin':{'commitment':'finalized','slot':origin['transaction_slot'],'transaction_signature':origin['transaction_signature'],'evidence_ref':'p30-origin:'+origin['wire_transaction_sha256'],'kind':'purchase','history':'verified_origin_only'},'current_chain_state':None,'evaluator':{'registration':'blocked','phase':None,'status_code':None,'processed_through':None,'blocked_reasons':['runtime_profile_unavailable'],'phase_matches_chain':None,'lifecycle_application':'operator_only'},'terminal_admission':{'enabled':False,'reasons':['live_admission_disabled','runtime_profile_unavailable','quote_preparation_disabled']},'origin_evidence':origin,'current_pair_verified':False,'current_state_guarantee':False}
    output=[('p30-origin:'+origin['transaction_signature'],'ownership',base,{'kind':'historical_origin','source_evidence':origin['source_evidence'],'metadata_cryptographic_proof':False,'raw_blob_sha256':sorted(old['blobs'])})]
    blobs=old['blobs'];pointer=p.BASE/'control/owned-checked-v1.json';current=None
    if pointer.exists():
        ref=p.strict(pointer.read_bytes());directory=Path(ref['job'])
        if p.sha((directory/'manifest.json').read_bytes())!=ref['manifest_sha256']:raise p.Unavailable('owned_capture_pointer_hash')
        current=trusted.checked_current(directory);blobs.update(current['blobs']);pair=current['pair']
        if pair is not None:
            if pair['account_hex']!=account or pair['wallet_hex']!=wallet or pair['challenge_id']!=origin['challenge_id']or pair['account_size_micro_usd']!=origin['account_size_micro_usd']:raise p.Unavailable('current_origin_pair_binding')
            sources=current['sources'];first=sources[list(p.OPERATORS)[0]];evidence=[]
            for a in first['accounts'].values():
                raw=__import__('base64').b64decode(a['data_base64'],validate=True)if a['data_base64']is not None else None
                evidence.append({'address':a['address'],'availability':'present'if raw is not None else'absent','owner_program':a['owner'],'role':a['role'],'data_sha256':p.sha(raw)if raw is not None else None})
            received=[v['capture']['received_unix_ns']for v in sources.values()]
            snapshot={'observation_id':current['snapshot_id'],'context_slots':[v['slot']for v in sources.values()],'minimum_context_slot':str(min(v['capture']['params'][1]['minContextSlot']for v in sources.values())),'rpc_response_sha256':[v['capture']['response_sha256']for v in sources.values()],'commitment':'finalized','received_unix_ns':str(min(map(int,received))),'timestamp_basis':'server_receive_time','trust_policy_sha256':p.sha(Path(trusted.__file__).read_bytes()),'evidence':evidence,'corroboration':'two_approved_rpc_sources','received_unix_ns_per_source':received}
            updated=json.loads(json.dumps(base));updated['current_chain_state']={'phase':pair['phase'],'status_code':pair['status_code'],'ruleset_version':pair['ruleset_version'],'snapshot':snapshot,'basis':'finalized_account_data'};updated['current_pair_verified']=True;updated['current_pair_validated_at_unix_ns']=str(min(map(int,received)));updated['current_pair_evidence_expires_unix_ns']=str(min(map(int,received))+60_000_000_000)
            output.append(('p30-pair:'+current['snapshot_id'],'ownership',updated,{'kind':'checked_current_pair','capture_job':str(directory.relative_to(p.ROOT)),'snapshot':snapshot,'programs':current['programs'],'freshness_is_not_continuing_state_guarantee':True,'raw_blob_sha256':sorted(current['blobs'])}))
    coverage={'discovery':'partial','finalized_scanned_through_slot':None,'missing_history':True,'blocked_reasons':['bounded_fixed_A1_observation_not_wallet_scan','quote_preparation_disabled','current_snapshot_requires_revalidation_before_wallet']}
    key='p30-coverage:'+(current['snapshot_id']if current else origin['wire_transaction_sha256'])
    output.append((key,'coverage',coverage,{'kind':'bounded_observation_coverage','current_pair_absent_roles':current['absent_roles']if current else['current_acquisition_missing'],'raw_blob_sha256':sorted(current['blobs']if current else old['blobs'])}))
    return {'wallet':wallet,'account':account,'rows':output,'blobs':blobs,'origin':origin,'receipt_received_unix_ns':old['receipt_received_unix_ns'],'current_pair_verified':current is not None and current['pair']is not None,'snapshot_id':current['snapshot_id']if current else 'origin-only','source_purpose':'chain_observation'}


def actual_charge(origin):
    """Determine bps only when uniquely implied by the accepted ceil rule and actual atom deltas."""
    price=int(origin['reported_pool_credit_atoms'])+int(origin['reported_platform_credit_atoms']);fee=int(origin['reported_fee_atoms']);total=int(origin['reported_token_debit_atoms'])
    for value in [price,fee,total]:p.uint(value)
    if price+fee!=total or price==0:return None
    lower=0 if fee==0 else ((fee-1)*10000)//price+1
    upper=min(65535,(fee*10000)//price)
    if lower!=upper:return None
    if (price*lower+9999)//10000!=fee:return None
    return {'mint':{'address':origin['token_mint'],'decimals':origin['token_decimals'],'display_symbol':'TEST_USDC','test_token':True},'tier_price_atoms':str(price),'purchase_fee_bps':str(lower),'purchase_fee_atoms':str(fee),'total_token_debit_atoms':str(total),'formula':'tier_price_atoms + ceil(tier_price_atoms * purchase_fee_bps / 10000)'}


def reconcile_sql(bundle):
    o=bundle['origin'];wallet=bundle['wallet'];account=bundle['account'];charge=actual_charge(o);pair=bundle['current_pair_verified'];received=bundle['receipt_received_unix_ns'];snapshot=bundle['snapshot_id']
    provenance={'kind':'purchase_match','receipt_wire_sha256':o['wire_transaction_sha256'],'receipt_message_sha256':o['message_sha256'],'current_pair_snapshot':snapshot,'fee_bps_basis':'unique_solution_under_canonical_ceil_rule'if charge else'ambiguous','metadata_cryptographic_proof':False}
    source_hash=p.sha(p.canonical(provenance))
    return f"""DO $$ DECLARE link record; prior jsonb; quote_payload jsonb; context_payload jsonb; out_payload jsonb; reason text; matched boolean; obs text; h text; rev bigint; old purchase_chain_imports%ROWTYPE;
 BEGIN
 FOR link IN SELECT purchase_id FROM purchase_signatures WHERE wallet={q(wallet)} AND deployment={q(DEPLOYMENT)} AND signature={q(o['transaction_signature'])} LOOP
 SELECT payload INTO prior FROM purchase_versions WHERE wallet={q(wallet)} AND deployment={q(DEPLOYMENT)} AND kind='purchase' AND entity=link.purchase_id ORDER BY revision DESC LIMIT 1;
 SELECT payload->'context' INTO context_payload FROM purchase_records WHERE wallet={q(wallet)} AND deployment={q(DEPLOYMENT)} AND kind='attempt' AND id=link.purchase_id;
 SELECT payload INTO quote_payload FROM purchase_records WHERE wallet={q(wallet)} AND deployment={q(DEPLOYMENT)} AND kind='quote' AND id=prior->>'quote_id';
 matched:= context_payload->>'message_sha256' IS NOT DISTINCT FROM {q(o['message_sha256'])} AND context_payload->>'expected_account' IS NOT DISTINCT FROM {q(account)} AND quote_payload->'offer'->>'tier_index' IS NOT DISTINCT FROM {q(o['tier_index'])} AND quote_payload->>'next_challenge_id' IS NOT DISTINCT FROM {q(o['challenge_id'])} AND quote_payload->>'expected_account' IS NOT DISTINCT FROM {q(account)} AND quote_payload->'offer'->>'account_size_micro_usd' IS NOT DISTINCT FROM {q(o['account_size_micro_usd'])} AND jsonb_build_array(quote_payload->'offer'->'charge'->'mint'->>'address',quote_payload->'offer'->'charge'->'mint'->>'decimals',quote_payload->'offer'->'charge'->>'tier_price_atoms',quote_payload->'offer'->'charge'->>'purchase_fee_bps',quote_payload->'offer'->'charge'->>'purchase_fee_atoms',quote_payload->'offer'->'charge'->>'total_token_debit_atoms') IS NOT DISTINCT FROM {j([charge['mint']['address'],charge['mint']['decimals'],charge['tier_price_atoms'],charge['purchase_fee_bps'],charge['purchase_fee_atoms'],charge['total_token_debit_atoms']]if charge else [])};
 reason:=CASE WHEN context_payload->>'message_sha256' IS DISTINCT FROM {q(o['message_sha256'])} THEN 'message_context_mismatch' WHEN context_payload->>'expected_account' IS DISTINCT FROM {q(account)} THEN 'account_context_mismatch' ELSE 'quote_charge_differs' END;
 out_payload:=prior||jsonb_build_object('chain',jsonb_build_object('state','finalized','commitment','finalized','slot',{q(o['transaction_slot'])},'blockhash',NULL,'transaction_error_code',NULL,'message_sha256',{q(o['message_sha256'])},'evidence_ref',{q('p30-origin:'+o['wire_transaction_sha256'])}),'verification',jsonb_build_object('state',CASE WHEN matched AND {str(pair).lower()} AND {str(charge is not None).lower()} THEN 'verified' ELSE 'blocked' END,'reasons',CASE WHEN {str(charge is None).lower()} THEN jsonb_build_array('actual_charge_parameter_ambiguous') WHEN NOT matched THEN jsonb_build_array(reason) WHEN NOT {str(pair).lower()} THEN jsonb_build_array('current_checked_pair_unavailable') ELSE '[]'::jsonb END,'actual_charge',{j(charge)},'quote_match',CASE WHEN {str(charge is None).lower()} THEN 'not_checked' WHEN matched THEN 'matched' ELSE 'different' END),'indexing',jsonb_build_object('state','indexed','finalized_scanned_through_slot',NULL,'ownership_origin_ref',{q('p30-origin:'+o['wire_transaction_sha256'])},'blocked_reasons',jsonb_build_array('history_partial','evaluator_profile_unavailable')),'verified_account',CASE WHEN matched AND {str(pair).lower()} AND {str(charge is not None).lower()} THEN to_jsonb({q(account)}::text) ELSE 'null'::jsonb END,'updated_unix_ns',{q(received)});
 h:=encode(sha256(convert_to(purchase_json_canonical(out_payload),'UTF8')),'hex');
 obs:='p30-match:'||encode(sha256(convert_to({q(o['transaction_signature'])}||':'||link.purchase_id||':'||{q(snapshot)},'UTF8')),'hex');
 SELECT * INTO old FROM purchase_chain_imports WHERE observation_key=obs;
 IF FOUND THEN IF old.payload_sha256<>h OR old.bundle_sha256<>{q(source_hash)} THEN RAISE EXCEPTION 'purchase match idempotency conflict'; END IF;
 ELSE
 UPDATE purchase_clock SET revision=revision+1 WHERE singleton RETURNING revision INTO rev;
 INSERT INTO purchase_versions(revision,kind,entity,wallet,deployment,payload,sha256) VALUES(rev,'purchase',link.purchase_id,{q(wallet)},{q(DEPLOYMENT)},out_payload,h);
 INSERT INTO purchase_chain_imports(observation_key,bundle_sha256,wallet,account,provenance,payload_sha256,revision) VALUES(obs,{q(source_hash)},{q(wallet)},{q(account)},{j(provenance)},h,rev);
 INSERT INTO purchase_observation_keys(wallet,deployment,kind,observation_key,entity,payload_sha256,revision) VALUES({q(wallet)},{q(DEPLOYMENT)},'purchase',obs,link.purchase_id,h,rev);
 END IF;
 END LOOP; END $$;"""


def sql(bundle,_fixture_guard=False):
    directory=str((p.ROOT/'.local/p30-isolated/postgres').resolve())
    guard=f"current_database()<>'setl8_p30_isolated' OR host(inet_server_addr())<>'127.0.0.1' OR inet_server_port()<>55452 OR current_setting('setl8.profile',true) IS DISTINCT FROM 'p30-isolated-v1' OR current_setting('data_directory')<>{q(directory)}"
    if _fixture_guard:
        # Internal validation only; main has no fixture CLI/database override.
        prefix=str((p.ROOT/'.local/purchase-foundation').resolve())+'/%/postgres'
        guard=f"current_database()<>'setl8_purchase_fixture' OR host(inet_server_addr())<>'127.0.0.1' OR inet_server_port()<>55451 OR current_setting('setl8.validation_fixture',true) IS DISTINCT FROM 'purchase-foundation-v1' OR current_setting('data_directory') NOT LIKE {q(prefix)}"
    statements=["BEGIN; SET LOCAL statement_timeout='10s'; SET LOCAL lock_timeout='2s';",f"DO $$ BEGIN IF {guard} THEN RAISE EXCEPTION 'wrong isolated store'; END IF; END $$;","SELECT revision FROM purchase_clock WHERE singleton FOR UPDATE;","DO $$ BEGIN IF (SELECT COALESCE(sum(octet_length(raw)),0) FROM purchase_evidence_blobs)>268435456 OR (SELECT count(*) FROM purchase_chain_imports)>100000 THEN RAISE EXCEPTION 'evidence capacity'; END IF; END $$;"]
    if sum(map(len,bundle['blobs'].values()))>16*1024*1024:raise p.Unavailable('import_job_byte_budget')
    statements.append(f"DO $$ BEGIN IF (SELECT COALESCE(sum(octet_length(raw)),0) FROM purchase_evidence_blobs)+{sum(map(len,bundle['blobs'].values()))}>268435456 THEN RAISE EXCEPTION 'evidence capacity'; END IF; END $$;")
    for digest,raw in bundle['blobs'].items():
        if p.sha(raw)!=digest or len(raw)>p.IMAGE_CAP+1:raise p.Unavailable('blob_hash_or_size')
        statements.append(f"INSERT INTO purchase_evidence_blobs(sha256,raw) VALUES({q(digest)},decode({q(raw.hex())},'hex')) ON CONFLICT DO NOTHING;")
    for key,kind,payload,provenance in bundle['rows']:
        digest=p.sha(p.canonical(payload));provenance={**provenance,'source_purpose':'chain_observation'};source_hash=p.sha(p.canonical(provenance));provenance={**provenance,'first_import_driver_sha256':p.sha(Path(__file__).read_bytes()),'first_import_validator_sha256':p.sha(Path(trusted.__file__).read_bytes())};wallet=bundle['wallet'];account=bundle['account'];entity=account if kind=='ownership'else wallet
        if len(p.canonical(payload))>32768 or len(p.canonical(provenance))>65536:raise p.Unavailable('import_record_budget')
        statements.append(f"""DO $$ DECLARE rev bigint; old purchase_chain_imports%ROWTYPE; BEGIN
 SELECT * INTO old FROM purchase_chain_imports WHERE observation_key={q(key)};
 IF FOUND THEN IF old.wallet<>{q(wallet)} OR old.account<>{q(account)} OR old.payload_sha256<>{q(digest)} OR old.bundle_sha256<>{q(source_hash)} THEN RAISE EXCEPTION 'observation idempotency conflict'; END IF;
 ELSE
 UPDATE purchase_clock SET revision=revision+1 WHERE singleton RETURNING revision INTO rev;
 INSERT INTO purchase_versions(revision,kind,entity,wallet,deployment,payload,sha256) VALUES(rev,{q(kind)},{q(entity)},{q(wallet)},{q(DEPLOYMENT)},{j(payload)},{q(digest)});
 INSERT INTO purchase_chain_imports(observation_key,bundle_sha256,wallet,account,provenance,payload_sha256,revision) VALUES({q(key)},{q(source_hash)},{q(wallet)},{q(account)},{j(provenance)},{q(digest)},rev);
 INSERT INTO purchase_observation_keys(wallet,deployment,kind,observation_key,entity,payload_sha256,revision) VALUES({q(wallet)},{q(DEPLOYMENT)},{q(kind)},{q(key)},{q(entity)},{q(digest)},rev);
 END IF; END $$;""")
    statements+=[reconcile_sql(bundle),'COMMIT;','SELECT jsonb_build_object(\'revision\',revision,\'lineage\',lineage) FROM purchase_clock;']
    return '\n'.join(statements).encode()


def main():
    if sys.argv[1:]not in [[],['--verify-only']]:raise SystemExit('only fixed trusted capture import or --verify-only; no caller data files')
    bundle=rows();summary={'source_purpose':bundle['source_purpose'],'wallet_hex':bundle['wallet'],'account_hex':bundle['account'],'record_count':len(bundle['rows']),'raw_blobs':len(bundle['blobs']),'raw_bytes':sum(map(len,bundle['blobs'].values())),'quote_preparation':'disabled','evaluator_registration':False}
    if sys.argv[1:]==['--verify-only']:print(json.dumps(summary));return
    result=subprocess.run([str(PG/'psql'),URL,'-X','-qAt','-v','ON_ERROR_STOP=1'],input=sql(bundle),capture_output=True,env={**os.environ,'PGOPTIONS':'-c timezone=UTC -c statement_timeout=10000'})
    if result.returncode:raise SystemExit('isolated import failed; retained transaction/evidence, no retry: '+result.stderr.decode()[-1000:])
    base=p.ROOT/'.local/p30-isolated';p.immutable(base/('import-'+str(time.time_ns())+'.json'),p.canonical({**summary,'result':result.stdout.decode().strip().splitlines()[-1],'driver_sha256':p.sha(Path(__file__).read_bytes())}))
    print(json.dumps(summary))


if __name__=='__main__':main()
