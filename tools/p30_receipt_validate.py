#!/usr/bin/env python3
"""Offline actual-RPC replay and adversarial mutations. Never imports or calls network transport."""
import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
import tomllib
import p30_acquire as p

ORIGINAL=p.BASE/'run-1793503578075041000'
HISTORY=p.BASE/'history-1793503962183467000'


def verified(directory):
    manifest=p.strict((directory/'manifest.json').read_bytes())
    for name,h in manifest['sha256'].items():
        if p.sha((directory/name).read_bytes())!=h:raise RuntimeError('immutable capture manifest mismatch')


def envelope(directory,stem,transaction=False):
    raw=(directory/(stem+'.response.bin')).read_bytes()
    capture=p.strict((directory/(stem+'.capture.json')).read_bytes())
    request=p.strict((directory/(stem+'.request.json')).read_bytes())
    assert p.sha(raw)==capture['response_sha256'] and capture['status']==200 and not capture['truncated'] and not capture['transport_error']
    v=p.transaction_json(raw) if transaction else p.strict(raw)
    assert v['id']==request['id'] and v['jsonrpc']=='2.0' and 'error' not in v
    return v['result'],capture


def projection(tx):
    tx=copy.deepcopy(tx)
    for field in ['preTokenBalances','postTokenBalances']:
        for row in tx['meta'][field]:
            # Display fields are excluded. Exact amount atom strings and decimals stay untouched.
            row['uiTokenAmount'].pop('uiAmount',None)
            row['uiTokenAmount'].pop('uiAmountString',None)
    return tx


def prepare():
    verified(ORIGINAL);verified(HISTORY)
    programs=p.strict((ORIGINAL/'program-observations.json').read_bytes())
    sources=[]
    for label,td,ts,sd,ss,prefix in [
        ('solana_public_devnet',ORIGINAL,'08-solana_public_devnet-getTransaction',ORIGINAL,'07-solana_public_devnet-getSignatureStatuses','05-solana_public_devnet-getMultipleAccounts'),
        ('onfinality_public_devnet',HISTORY,'03-onfinality_public_devnet-getTransaction',HISTORY,'02-onfinality_public_devnet-getSignatureStatuses','06-onfinality_public_devnet-getMultipleAccounts')]:
        tx,capture=envelope(td,ts,True);status,sc=envelope(sd,ss)
        batch,pc=envelope(ORIGINAL,prefix)
        genesis,_=envelope(ORIGINAL,'01-solana_public_devnet-getGenesisHash' if label=='solana_public_devnet' else '03-onfinality_public_devnet-getGenesisHash')
        sources.append({'label':label,'genesis_hash':genesis,'transaction':projection(tx),'signature_status':status,'program_observation':programs[label],'program_context_slot':str(batch['context']['slot']),'raw_transaction_sha256':capture['response_sha256'],'raw_status_sha256':sc['response_sha256'],'raw_program_capture_sha256':pc['response_sha256']})
    return {'schema_version':'1','evidence_purpose':'chain_observation','expected':{'signature':p.SIGNATURE,'wallet':'7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF','challenge_id':'0','tier_index':'0','mint':'usdc','size_s':'2500000000'},'sources':sources}


def main():
    base=p.ROOT/'.local/purchase-foundation'/('receipt-'+str(time.time_ns()));base.mkdir()
    request=prepare();p.immutable(base/'actual-rpc-projection.json',p.canonical(request))
    binary=p.TARGET/'p30-receipt-observer'
    def call(r):
        return subprocess.run([str(binary)],input=p.canonical(r),capture_output=True,timeout=10,cwd=p.ROOT)
    result=call(request)
    (base/'actual-replay.stderr').write_bytes(result.stderr)
    if result.returncode:raise RuntimeError('actual replay failed: '+result.stderr.decode())
    observed=p.strict(result.stdout);p.immutable(base/'historical-origin-observation.json',p.canonical(observed))
    assert observed['challenge_id']=='0' and observed['reported_token_debit_atoms']=='30120000' and observed['reported_pool_credit_atoms']=='19500000' and observed['reported_platform_credit_atoms']=='10500000'
    assert observed['transaction_signatures_verified'] and observed['metadata_cryptographic_proof'] is False and observed['quote_match']=='not_attempted_historical_origin_only' and observed['current_owned_account_verified'] is False
    # Repeat is deterministic, preserving a stable future delivery deduplication key.
    assert call(request).stdout==result.stdout
    def both(r,f):
        for s in r['sources']:f(s)
    cases={
        'wrong_signature':lambda r:r['expected'].__setitem__('signature','1'*88),
        'invalid_signature_over_exact_message':lambda r:(r['expected'].__setitem__('signature','1'*64),both(r,lambda s:s['transaction']['transaction'].__setitem__('signatures',['1'*64]))),
        'message_blockhash':lambda r:both(r,lambda s:s['transaction']['transaction']['message'].__setitem__('recentBlockhash','11111111111111111111111111111111')),
        'wrong_wallet':lambda r:r['expected'].__setitem__('wallet','11111111111111111111111111111111'),
        'wrong_open_program':lambda r:both(r,lambda s:s['transaction']['transaction']['message']['instructions'][0].__setitem__('programIdIndex',9)),
        'wrong_cpi_depth':lambda r:both(r,lambda s:s['transaction']['meta']['innerInstructions'][0]['instructions'][-1].__setitem__('stackHeight',3)),
        'missing_opened':lambda r:both(r,lambda s:s['transaction']['meta']['innerInstructions'][0]['instructions'].pop()),
        'wrong_cpi_authority':lambda r:both(r,lambda s:s['transaction']['meta']['innerInstructions'][0]['instructions'][-1].__setitem__('accounts',[0])),
        'failed_transaction':lambda r:both(r,lambda s:s['transaction']['meta'].__setitem__('err',{'InstructionError':[0,'Custom']})),
        'wrong_token_amount':lambda r:both(r,lambda s:s['transaction']['meta']['postTokenBalances'][1]['uiTokenAmount'].__setitem__('amount','99969880001')),
        'missing_history':lambda r:r['sources'][1].__setitem__('transaction',None),
        'not_finalized':lambda r:r['sources'][1]['signature_status']['value'][0].__setitem__('confirmationStatus','confirmed'),
        'wrong_program_upgrade':lambda r:r['sources'][0]['program_observation']['programs'][0].__setitem__('image_sha256','0'*64),
        'next_counter_quote_not_historical':lambda r:r['expected'].__setitem__('challenge_id','1'),
        'wrong_genesis':lambda r:r['sources'][0].__setitem__('genesis_hash','11111111111111111111111111111111'),
        'unexpected_mint':lambda r:r['expected'].__setitem__('mint','usdt'),
        'truncated_logs':lambda r:both(r,lambda s:s['transaction']['meta'].__setitem__('logMessages',[])),
        'duplicate_token_delta':lambda r:both(r,lambda s:s['transaction']['meta']['postTokenBalances'].__setitem__(0,s['transaction']['meta']['postTokenBalances'][1])),
    }
    checks=[]
    for name,mutate in cases.items():
        bad=copy.deepcopy(request);mutate(bad);output=call(bad)
        if output.returncode==0:raise RuntimeError('adversarial case accepted: '+name)
        checks.append({'case':name,'refused':True,'diagnostic':output.stderr.decode().strip()})
    for name,raw in [('oversize',b' '*600001),('duplicate_fields',p.canonical(request).replace(b'"schema_version":"1"',b'"schema_version":"1","schema_version":"1"'))]:
        output=subprocess.run([str(binary)],input=raw,capture_output=True,timeout=10,cwd=p.ROOT);assert output.returncode
        checks.append({'case':name,'refused':True})
    lock=tomllib.loads((p.ROOT/'tools/p30-snapshot-adapter/Cargo.lock').read_text())
    p.immutable(base/'locked-dependencies.json',p.canonical([{'name':x['name'],'version':x['version'],'source':x.get('source'),'checksum':x.get('checksum')} for x in lock['package']]))
    p.immutable(base/'validation.json',p.canonical({'actual_rpc_replay_passed':True,'deterministic_repeat':True,'adversarial_checks':checks,'metadata_basis':'corroborated named RPC operators; no cryptographic execution proof','network_requests':0,'database_writes':0,'binary_sha256':p.sha(binary.read_bytes())}))
    p.immutable(base/'manifest.json',p.canonical({'sha256':{x.name:p.sha(x.read_bytes()) for x in sorted(base.iterdir()) if x.is_file()}}))
    (p.ROOT/'.local/purchase-foundation/latest-receipt-validation.txt').write_text(str(base))
    print(json.dumps({'directory':str(base),'actual_rpc_replay':True,'adversarial_checks':len(checks),'network_requests':0}))


if __name__=='__main__':main()
