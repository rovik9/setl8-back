#!/usr/bin/env python3
"""Trusted, service-owned candidate preparation. No client proof upload or HTTP signer.
Input is exclusively the authenticated gateway's durable job. CLI actual validation is separate.
"""
import base64
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from p30_acquire import (ROOT, BASE, Unavailable, canonical, strict, sha, uint, immutable,
                         account, contextual, OPERATORS, IMAGE_CAP)
from p30_preparation_transport import Client

HELPER=ROOT/'.local/p30-preparation/target/debug/setl8-p30-preparation-candidate'
AGE=60_000_000_000
LIFETIME=30_000_000_000
SOURCE='b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f'
DESCRIPTOR='077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6'
GATE={'capability':'candidate_only','wallet_action_authorized':False,'transaction_submission':'absent','next_action':'await_code_flow_review_and_separate_user_authorization'}
DEPLOYMENT={'deployment_id':'p30-devnet-rehearsal-v1','environment':'devnet_rehearsal','genesis_hash':'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG','lev_program':'HmkvQfgCMnihGzdZE1FTKVacZN76JS9bfEu2QBJBAdvY','vault_program':'qmeDsSeK7eFSU8aNoqLFJxZstoMA3EgMrcsuMFjsF2Z','owner_manifest_sha256':'ccce15b4f0d25b5e6a93c43813f0d553cae4c02ea6cd702de54c3ea5aa4ecf54','sdk_release':'0.1.0-dev.5','sdk_profile':'p30-devnet-2026-10-31-v1','sdk_artifact_sha256':SOURCE,'compatibility':'approved_for_purchase_reads','production':False}
VERSION={'api_version':'1','preparation_version':'2','format':'setl8-purchase-preparation-v2','evidence_purpose':'unadmitted_rpc','action_gate':GATE}

def dec(s):
    if type(s)is not str or not 1<=len(s)<=20 or not s.isascii() or not s.isdigit() or str(int(s))!=s: raise Unavailable('exact_decimal_required')
    return uint(int(s))

def helper(v):
    raw=canonical(v)
    if len(raw)>6*1024*1024:raise Unavailable('helper_input_limit')
    p=subprocess.run([str(HELPER)],input=raw,capture_output=True,timeout=10,cwd=ROOT)
    if p.returncode or len(p.stdout)>65536:raise Unavailable('sdk_validation_unavailable')
    return strict(p.stdout)

def hexkey(address):
    alphabet='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'; n=0
    if not isinstance(address,str)or not 32<=len(address)<=44:raise Unavailable('public_key')
    for c in address:
        if c not in alphabet:raise Unavailable('public_key')
        n=n*58+alphabet.index(c)
    raw=b'\0'*(len(address)-len(address.lstrip('1')))+(n.to_bytes((n.bit_length()+7)//8,'big')if n else b'')
    if len(raw)!=32:raise Unavailable('public_key_size')
    return raw.hex()

def config(slot):return {'commitment':'finalized','minContextSlot':uint(slot)}

def fresh(receives, now, previous=0):
    if not receives or now<previous or any(type(t)is not int or t<=0 or t>now or now-t>=AGE for t in receives):raise Unavailable('missing_stale_future_or_backward_evidence')
    return min(now+LIFETIME,min(receives)+AGE)

class Producer:
    def __init__(self,client,job,now=time.time_ns):self.c,self.job,self.now=client,job,now;self.captures=[]
    def call(self,label,method,params,cap=65536):
        value,capture=self.c.call(label,method,params,cap);self.captures.append(capture);return value,capture
    def snapshot(self,wallet,tier='0'):
        plan=helper({'mode':'plan','wallet':wallet,'wallet_profile':None});d=plan['descriptor']; pre=[]
        for label in OPERATORS:
            genesis,_=self.call(label,'getGenesisHash',[])
            if genesis!=d['genesisHash']:self.c.block('genesis_mismatch_pending_review')
            a=next(a for a in plan['bundles']['usdc']if a['role']=='wallet_profile')
            result,_=self.call(label,'getAccountInfo',[a['address'],{'commitment':'finalized','encoding':'base64'}])
            slot,value=contextual(result);pre.append((slot,account(a['role'],a['address'],value)))
        if canonical(pre[0][1])!=canonical(pre[1][1]):raise Unavailable('wallet_counter_observations_disagree')
        plan=helper({'mode':'plan','wallet':wallet,'wallet_profile':pre[0][1]})
        roles=plan['programs']+plan['bundles']['usdc']; addresses=[a['address']for a in roles]
        if len(addresses)>20 or len(set(addresses))!=len(addresses):raise Unavailable('unsupported_account_alias_or_size')
        providers=[]; extras=[]; receives=[]
        for label,(floor,_)in zip(OPERATORS,pre):
            result,cap=self.call(label,'getMultipleAccounts',[addresses,{'commitment':'finalized','encoding':'base64','minContextSlot':floor}],IMAGE_CAP)
            slot,values=contextual(result,len(roles))
            if slot<floor:raise Unavailable('context_below_floor')
            accounts=[account(a['role'],a['address'],v)for a,v in zip(roles,values)]
            helper({'mode':'programs','accounts':[a for a in accounts if a['role'].endswith('_program')or a['role'].endswith('_program_data')],'context_slot':str(slot)})
            mapped={a['role']:a for a in accounts}
            if mapped['wallet_profile']!=pre[0][1]:raise Unavailable('wallet_counter_changed_during_acquisition')
            vr=mapped['next_vault_record']
            if vr['owner']is not None or vr['data_base64']is not None or vr['executable']:raise Unavailable('next_vault_record_exists')
            payer=values[next(i for i,a in enumerate(roles)if a['role']=='payer')]
            if payer is None:
                lamports=None
            else:
                if payer['owner']!='11111111111111111111111111111111'or payer['data']!=['','base64']or payer['executable']:raise Unavailable('unsupported_payer_account')
                lamports=uint(payer['lamports'])
            extras.append({'payer_lamports':lamports,'next_vault_record':vr,'payer':mapped['payer']})
            providers.append({'label':label,'genesis_hash':d['genesisHash'],'commitment':'finalized','context_slot':str(slot),'received_unix_ns':cap['received_unix_ns'],'raw_response_sha256':cap['response_sha256'],'accounts':[a for a in accounts if a['role']not in ('payer','next_vault_record')and not a['role'].startswith(('lev_','vault_program'))]})
            receives.append(int(cap['received_unix_ns']))
        if canonical(extras[0])!=canonical(extras[1]):raise Unavailable('payer_or_next_vault_disagreement')
        request={'schema_version':'1','evidence_purpose':'unadmitted_rpc','descriptor':d,'wallet':wallet,'mint':'usdc','tier_index':tier,'minimum_context_slot':str(max(x[0]for x in pre)),'providers':providers}
        decoded=helper({'mode':'snapshot','request':request})
        # Raw methods before batches also constrain the evidence deadline.
        receives=[int(c['received_unix_ns'])for c in self.captures]
        fresh(receives,self.now())
        # Stable values exclude receive/slot/balances, but include every immutable config/payment account hash and counter.
        values={'wallet':wallet,'next_challenge_id':decoded['next_challenge_id'],'expected_account_address':decoded['expected_account_address'],'offers':decoded['offers'],'accounts':[a for a in decoded['account_evidence']if a['role']not in ('trader_token','pool_token','vault_platform_token','fee_token')],'payment_accounts':[{k:a[k]for k in ('role','address','owner','presence')}for a in decoded['account_evidence']if a['role']in ('trader_token','pool_token','vault_platform_token','fee_token')]}
        return {'decoded':decoded,'plan':plan,'payer_lamports':extras[0]['payer_lamports'],'received':receives,'values_sha256':sha(canonical(values)),'snapshot_request':request}
    def evidence(self,snapshot):
        receives=[int(c['received_unix_ns'])for c in self.captures]; fresh(receives,self.now())
        manifest={'format':'setl8-p30-preparation-evidence-v1','captures':self.captures,'helper_sha256':sha(HELPER.read_bytes()),'source_archive_sha256':SOURCE,'descriptor_sha256':DESCRIPTOR}
        raw=canonical(manifest); digest=sha(raw);immutable(self.job/(digest+'.manifest.json'),raw)
        return {'evidence_ref':digest,'wallet':snapshot['plan']['wallet'],'operators':list(OPERATORS),'context_slots':[p['context_slot']for p in snapshot['snapshot_request']['providers']],'received_unix_ns':[p['received_unix_ns']for p in snapshot['snapshot_request']['providers']],'oldest_received_unix_ns':str(min(receives)),'expires_unix_ns':str(min(receives)+AGE),'timestamp_basis':'server_receive_time','commitment':'finalized','request_response_manifest_sha256':digest,'sdk_source_archive_sha256':SOURCE,'sdk_descriptor_sha256':DESCRIPTOR,'exact_bank_pin':False,'infrastructure_independence':'not_established'}
    def offers(self,s):
        d=s['decoded']; p=s['plan']; rules=next(a for a in p['bundles']['usdc']if a['role']=='ruleset')['address']
        return [{'tier_index':o['tier_index'],'account_size_micro_usd':o['account_size_micro_usd'],'ruleset_address':rules,'ruleset_version':'1','charge':{'mint':{'address':d['mint_address'],'decimals':'6','display_symbol':'USDC','test_token':True},**{k:o[k]for k in ('tier_price_atoms','purchase_fee_bps','purchase_fee_atoms','total_token_debit_atoms')},'formula':'tier_price_atoms + ceil(tier_price_atoms * purchase_fee_bps / 10000)'}}for o in d['offers']]
    def context(self,wallet):
        s=self.snapshot(wallet); d=s['decoded']; offers=self.offers(s)
        reasons=[]
        if d['source_token_balance_atoms']is None:reasons.append('missing_usdc_ata')
        elif not any(int(d['source_token_balance_atoms'])>=int(o['charge']['total_token_debit_atoms'])for o in offers):reasons.append('insufficient_usdc_for_any_offer')
        if s['payer_lamports']is None:reasons.append('missing_sol_payer')
        elif s['payer_lamports']==0:reasons.append('zero_sol_payer')
        return {**VERSION,'deployment':DEPLOYMENT,'wallet':wallet,'state':'unavailable'if reasons else 'ready','reasons':reasons,'offers':offers,'next_challenge_id':d['next_challenge_id'],'expected_account':hexkey(d['expected_account_address']),'expected_account_address':d['expected_account_address'],'evidence':self.evidence(s),'_material':s}
    def block(self,s,bound=None):
        floor=max(int(p['context_slot'])for p in s['snapshot_request']['providers'])
        labels=list(OPERATORS)
        if bound is None:
            result,_=self.call(labels[0],'getLatestBlockhash',[config(floor)]); slot,v=contextual(result)
            if slot<floor or set(v)!={'blockhash','lastValidBlockHeight'}:raise Unavailable('latest_hash_context')
            hexkey(v['blockhash']); bound={'selected_operator':labels[0],'blockhash':v['blockhash'],'last_valid_block_height':str(uint(v['lastValidBlockHeight'])),'selected_context_slot':str(slot),'exact_bank_pin':False}
        else:
            bound=json.loads(json.dumps(bound));slot=dec(bound['selected_context_slot']);floor=max(floor,slot)
            result,_=self.call(labels[0],'isBlockhashValid',[bound['blockhash'],config(floor)])
            bs,valid=contextual(result)
            if bs<floor or valid is not True:raise Unavailable('original_blockhash_not_valid')
        floor=max(floor,slot)
        result,_=self.call(labels[1],'isBlockhashValid',[bound['blockhash'],config(floor)]);bs,valid=contextual(result)
        if bs<floor or valid is not True:raise Unavailable('selected_hash_not_corroborated')
        heights=[uint(self.call(label,'getBlockHeight',[config(floor)])[0])for label in labels]
        if any(h>dec(bound['last_valid_block_height'])for h in heights):raise Unavailable('original_blockhash_expired')
        bound.update(corroborating_validity={'operator':labels[1],'context_slot':str(bs),'valid':True},block_heights=[str(h)for h in heights]);return bound,floor
    def costs(self,s,message,floor):
        fee=[]
        for label in OPERATORS:
            result,_=self.call(label,'getFeeForMessage',[message['unsigned_message_base64'],config(floor)]);slot,v=contextual(result)
            if slot<floor or v is None:raise Unavailable('exact_message_fee_unavailable')
            fee.append(uint(v))
        if fee[0]!=fee[1]:raise Unavailable('exact_message_fee_disagreement')
        p=s['plan']; d=s['decoded']; roles={a['role']:a['address']for a in p['bundles']['usdc']}
        # Source-bound sizes: SDK lifecycle-generated wallet56/account207; immutable vault TraderState::SPACE115.
        rents=[]
        for role,size,required in [('wallet_profile',56,d['wallet_profile_state']=='absent_at_supplied_snapshot'),('next_account',207,True),('next_vault_record',115,True)]:
            amount=0
            if required:
                values=[uint(self.call(label,'getMinimumBalanceForRentExemption',[size,{'commitment':'finalized'}])[0])for label in OPERATORS]
                if values[0]!=values[1]:raise Unavailable('size_specific_rent_disagreement')
                amount=values[0]
            rents.append({'role':role,'address':roles[role],'data_size_bytes':str(size),'creation_required':required,'rent_lamports':str(amount),'rpc_context_slot':None})
        rent=sum(int(r['rent_lamports'])for r in rents)
        if rent>2**64-1:raise Unavailable('rent_overflow')
        payer=s['payer_lamports'];token=d['source_token_balance_atoms']
        return {'fee_for_exact_message_lamports_total':str(fee[0]),'fee_message_sha256':message['message_sha256'],'fee_includes_priority':True,'rent_lamports_total':str(rent),'rent_accounts':rents,'payer_balance_lamports':str(payer or 0),'token_balance_atoms':token or '0','balances_cover_estimated_costs':payer is not None and payer>=fee[0]+rent and d['source_balance_covers_candidate'],'rent_basis':'corroborated_size_specific_rpc_estimate','reservation':False}
    def simulation(self,message,floor):
        slots=[];reasons=[]
        for label in OPERATORS:
            result,_=self.call(label,'simulateTransaction',[message['unsigned_transaction_base64'],{**config(floor),'encoding':'base64','sigVerify':False,'replaceRecentBlockhash':False}]);slot,v=contextual(result)
            if slot<floor or not isinstance(v,dict)or 'err'not in v:raise Unavailable('simulation_context_or_shape')
            if v.get('replacementBlockhash')is not None:raise Unavailable('unexpected_replacement_hash')
            slots.append(str(slot))
            if v['err']is not None:reasons.append(label+'_unsigned_simulation_failed')
        return {'state':'failed'if reasons else 'passed','exact_message_sha256':message['message_sha256'],'context_slots':slots,'sig_verify':False,'replace_recent_blockhash':False,'broadcasts':False,'is_execution_or_payment_proof':False,'reasons':reasons}
    def quote(self,wallet,request,context,attempt=None,_validation_snapshot=None):
        if context['wallet']!=wallet or context['state']!='ready':raise Unavailable('context_unavailable')
        tier=request['tier_index'];dec(tier)
        priority=request['priority_fee_micro_lamports']
        if priority is not None:dec(priority)
        old=context['_material'];fresh(old['received'],self.now())
        s=self.snapshot(wallet,tier)if _validation_snapshot is None else _validation_snapshot
        if old['values_sha256']!=s['values_sha256']:raise Unavailable('configuration_or_counter_changed_requires_rereview')
        d=s['decoded']
        if d['source_token_balance_atoms']is None:raise Unavailable('missing_usdc_ata')
        if not d['source_balance_covers_candidate']:raise Unavailable('insufficient_usdc')
        if s['payer_lamports']is None:raise Unavailable('missing_sol_payer')
        if attempt:
            fresh([int(attempt['evidence']['oldest_received_unix_ns'])],self.now(),int(attempt['created_unix_ns']))
            if self.now()>=int(attempt['expires_unix_ns']):raise Unavailable('quote_expired_requires_rereview')
        block,floor=self.block(s,attempt['block_context']if attempt else None)
        message=helper({'mode':'message','request':{'wallet':wallet,'counter':d['next_challenge_id'],'tier_index':tier,'blockhash':block['blockhash'],'priority_fee_micro_lamports':priority,'browser_message_base64':request.get('message_base64')}})
        costs=self.costs(s,message,floor)
        if not costs['balances_cover_estimated_costs']:raise Unavailable('insufficient_sol_for_exact_fee_and_rent')
        simulation=self.simulation(message,floor)
        if simulation['state']!='passed':raise Unavailable('unsigned_simulation_failed')
        now=self.now();expiry=fresh([int(c['received_unix_ns'])for c in self.captures],now)
        if attempt:
            if self.now()>=int(attempt['expires_unix_ns']):raise Unavailable('quote_expired_during_revalidation')
            # Reprice actual browser bytes; changed costs are review-sensitive too.
            if costs['fee_for_exact_message_lamports_total']!=attempt['costs']['fee_for_exact_message_lamports_total']or costs['rent_lamports_total']!=attempt['costs']['rent_lamports_total']:raise Unavailable('costs_changed_requires_rereview')
            expiry=min(expiry,int(attempt['expires_unix_ns']))
        values=sha(canonical({'configuration':s['values_sha256'],'tier_index':tier,'priority_fee_micro_lamports':priority,'block_context':{k:block[k]for k in ('blockhash','last_valid_block_height')},'fee_lamports':costs['fee_for_exact_message_lamports_total'],'rent_lamports':costs['rent_lamports_total']}))
        if attempt and values!=attempt['values_sha256']:raise Unavailable('reviewed_values_changed')
        return {**VERSION,'wallet':wallet,'deployment':DEPLOYMENT,'state':'ready','reasons':[],'offer':self.offers(s)[int(tier)],'created_unix_ns':str(now),'expires_unix_ns':str(expiry),'values_sha256':values,'next_challenge_id':d['next_challenge_id'],'expected_account':hexkey(d['expected_account_address']),'expected_account_address':d['expected_account_address'],'block_context':block,'transaction':message,'costs':costs,'simulation':simulation,'evidence':self.evidence(s),'guarantees':{'on_chain_debit_cap':False,'on_chain_quote_expiry':False,'reserves_funds_or_counter':False,'simulation_is_execution_proof':False},'_material':s}

def execute(input):
    if set(input)!={'operation','wallet','request','parent','job_id'}or input['operation']not in ('context','quote','attempt'):raise Unavailable('service_job_shape')
    hexkey(input['wallet'])
    if len(input['job_id'])!=64 or any(c not in '0123456789abcdef'for c in input['job_id']):raise Unavailable('job_id')
    control=BASE/'control';control.mkdir(parents=True,exist_ok=True)
    directory=ROOT/'.local/p30-preparation/captures'/input['job_id'];directory.mkdir(parents=True,exist_ok=False)
    with (control/'job.lock').open('a+b')as lock:
        try:fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        except BlockingIOError:raise Unavailable('acquisition_busy_no_fanout')
        c=Client(control,directory);p=Producer(c,directory)
        if input['operation']=='context':out=p.context(input['wallet'])
        else:
            parent=input['parent']; request=input['request']
            if input['operation']=='quote':out=p.quote(input['wallet'],request,parent)
            else:
                if request['reviewed_values_sha256']!=parent['values_sha256']:raise Unavailable('reviewed_values_mismatch')
                context={'wallet':input['wallet'],'state':'ready','_material':parent['_material']}
                q={'tier_index':parent['offer']['tier_index'],'priority_fee_micro_lamports':parent['transaction']['priority_fee_micro_lamports'],'message_base64':request['message_base64']}
                out=p.quote(input['wallet'],q,context,parent)
        raw=canonical(out);immutable(directory/'result.json',raw);return out

if __name__=='__main__':
    try:
        raw=sys.stdin.buffer.read(262145)
        if len(raw)>262144:raise Unavailable('input_limit')
        out=execute(strict(raw));print(canonical(out).decode())
    except (Unavailable,ValueError,KeyError,TypeError,OSError,subprocess.SubprocessError)as e:
        # No provider response/body or arbitrary internal values in public failures.
        reason=str(e)if isinstance(e,Unavailable)else 'candidate_dependency_unavailable'
        print(canonical({'state':'unavailable','reasons':[reason],'action_gate':GATE}).decode())
