#!/usr/bin/env python3
"""Fixed local capture driver. No HTTP upload, caller endpoints, supplied price/account JSON or network calls."""
import copy
from pathlib import Path
import subprocess
import p30_acquire as p
import p30_receipt_validate as receipt
import provision_p30_sdk


def validate_record(label,method,params,request_bytes,response_bytes,capture):
    expected_endpoint='https://'+p.OPERATORS[label][0]+p.OPERATORS[label][1]
    request=p.strict(request_bytes)
    if (capture.get('operator')!=label or capture.get('endpoint')!=expected_endpoint or capture.get('method')!=method or capture.get('params')!=params or capture.get('request_sha256')!=p.sha(request_bytes) or capture.get('response_sha256')!=p.sha(response_bytes) or capture.get('status')!=200 or capture.get('truncated') or capture.get('transport_error')):
        raise p.Unavailable('capture_endpoint_request_raw_binding')
    if (set(request)!={'jsonrpc','id','method','params'} or request['jsonrpc']!='2.0' or type(request['id'])is not int or request['method']!=method or request['params']!=params):
        raise p.Unavailable('fixed_request_binding')
    if not str(capture.get('received_unix_ns','')).isascii() or not str(capture['received_unix_ns']).isdigit():raise p.Unavailable('receive_time')
    received=int(capture['received_unix_ns']);p.uint(received)
    if received>p.time.time_ns():raise p.Unavailable('receive_time_future_or_backward_clock')
    value=p.transaction_json(response_bytes) if method=='getTransaction' else p.strict(response_bytes)
    if set(value)!={'jsonrpc','id','result'} or value['jsonrpc']!='2.0' or type(value['id'])is not int or value['id']!=request['id']:raise p.Unavailable('response_id_binding')
    return value['result']


def read(directory,stem,label,method,params,blobs):
    request=(directory/(stem+'.request.json')).read_bytes();response=(directory/(stem+'.response.bin')).read_bytes();raw_meta=(directory/(stem+'.capture.json')).read_bytes();capture=p.strict(raw_meta)
    value=validate_record(label,method,params,request,response,capture)
    for raw in [request,response,raw_meta]:blobs[p.sha(raw)]=raw
    return value,capture


def accounts(directory,owned=False):
    receipt.verified(directory)
    plan=p.helper({'mode':'plan'});d=plan['descriptor'];floor=int(d['observedSlot']);blobs={};pre={}
    for index,label in enumerate(p.OPERATORS):
        sequence=index*2+1
        genesis,_=read(directory,f'{sequence:02d}-{label}-getGenesisHash',label,'getGenesisHash',[],blobs)
        if genesis!=d['genesisHash']:raise p.Unavailable('genesis_changed')
        wallet_role=next(a for a in plan['bundles']['usdc'] if a['role']=='wallet_profile')
        raw,_=read(directory,f'{sequence+1:02d}-{label}-getAccountInfo',label,'getAccountInfo',[wallet_role['address'],{'commitment':'finalized','encoding':'base64','minContextSlot':floor}],blobs)
        slot,value=p.contextual(raw)
        if slot<floor:raise p.Unavailable('wallet_context_floor')
        wallet=p.account('wallet_profile',wallet_role['address'],value)
        pre[label]={'wallet':wallet,'slot':slot,'plan':p.helper({'mode':'plan','wallet_profile':wallet})}
    if p.canonical(pre[list(p.OPERATORS)[0]]['wallet'])!=p.canonical(pre[list(p.OPERATORS)[1]]['wallet']):raise p.Unavailable('wallet_disagreement')
    plan=pre[list(p.OPERATORS)[0]]['plan'];roles={a['address']:a for a in plan['programs']}
    for name in (['usdc']if owned else ['usdc','usdt']):
        for a in plan['bundles'][name]:roles.setdefault(a['address'],a)
    if owned:
        for a in plan['owned_records']:roles[a['address']]=a
    addresses=sorted(roles);observed={};programs={}
    for index,label in enumerate(p.OPERATORS):
        minimum=max(floor,pre[label]['slot'])
        raw,capture=read(directory,f'{5+index:02d}-{label}-getMultipleAccounts',label,'getMultipleAccounts',[addresses,{'commitment':'finalized','encoding':'base64','minContextSlot':minimum}],blobs)
        slot,values=p.contextual(raw,len(addresses))
        if slot<minimum:raise p.Unavailable('batch_context_floor')
        records={address:p.account(roles[address]['role'],address,v) for address,v in zip(addresses,values)}
        if records[pre[label]['wallet']['address']]!=pre[label]['wallet']:raise p.Unavailable('wallet_changed')
        programs[label]=p.helper({'mode':'programs','accounts':[records[a['address']] for a in plan['programs']],'context_slot':str(slot)})
        observed[label]={'accounts':records,'slot':str(slot),'capture':capture}
    if p.canonical(observed[list(p.OPERATORS)[0]]['accounts'])!=p.canonical(observed[list(p.OPERATORS)[1]]['accounts']):raise p.Unavailable('account_dependencies_disagree')
    snapshot=p.sha(p.canonical({k:{'slot':v['slot'],'raw':v['capture']['response_sha256']}for k,v in observed.items()}))
    current=None;absence=[]
    if owned:
        raw_pair=[observed[list(p.OPERATORS)[0]]['accounts'][a['address']]for a in plan['owned_records']]
        absence=[a['role']for a in raw_pair if a['data_base64']is None]
        if not absence:current=p.helper({'mode':'owned','accounts':raw_pair})
    return {'plan':plan,'sources':observed,'programs':programs,'snapshot_id':snapshot,'pair':current,'absent_roles':absence,'blobs':blobs}


def historical():
    provision_p30_sdk.provision(check=True)
    original=accounts(receipt.ORIGINAL)
    # Bind every execution/status input to fixed endpoint/request/raw records, then recompute SDK receipt.
    blobs=original['blobs'];status_params=[[p.SIGNATURE],{'searchTransactionHistory':True}];tx_params=[p.SIGNATURE,{'encoding':'json','commitment':'finalized','maxSupportedTransactionVersion':0}]
    received=[]
    for label,directory,ss,ts in [('solana_public_devnet',receipt.ORIGINAL,'07-solana_public_devnet-getSignatureStatuses','08-solana_public_devnet-getTransaction'),('onfinality_public_devnet',receipt.HISTORY,'02-onfinality_public_devnet-getSignatureStatuses','03-onfinality_public_devnet-getTransaction')]:
        read(directory,ss,label,'getSignatureStatuses',status_params,blobs);_,capture=read(directory,ts,label,'getTransaction',tx_params,blobs);received.append(int(capture['received_unix_ns']))
    request=receipt.prepare()
    for source in request['sources']:
        label=source['label']
        if source['program_observation']!=original['programs'][label]:raise p.Unavailable('program_evidence_not_recomputed')
    raw=p.canonical(request);binary=p.TARGET/'p30-receipt-observer'
    result=subprocess.run([str(binary)],input=raw,capture_output=True,timeout=10)
    if result.returncode:raise p.Unavailable('historical_receipt_replay_refused')
    observation=p.strict(result.stdout)
    if observation['evidence_purpose']!='chain_observation' or observation['challenge_id']!='0':raise p.Unavailable('historical_origin_scope')
    original['receipt_received_unix_ns']=str(max(received))
    return observation,original


def checked_current(directory):
    directory=directory.resolve()
    if directory.parent!=p.BASE.resolve() or not directory.name.startswith('owned-'):raise p.Unavailable('fixed_capture_root')
    return accounts(directory,True)
