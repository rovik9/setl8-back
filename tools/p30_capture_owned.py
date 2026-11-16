#!/usr/bin/env python3
"""Single authorized fixed A1/USDC read-only job, six calls (hard maximum eight), no history."""
import fcntl
import json
import sys
import time
import p30_acquire as p
import p30_trusted_evidence as trusted


def main():
    if len(sys.argv)!=1:raise SystemExit('fixed A1/USDC scope only; no arguments')
    control=p.BASE/'control'
    with (control/'job.lock').open('a+b')as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        marker=control/'owned-acquisition-authorized-v1.json'
        if marker.exists():raise SystemExit('one authorized owned acquisition already consumed; no automatic retry')
        job=p.BASE/('owned-'+str(time.time_ns()));job.mkdir()
        p.immutable(job/'authorization.json',p.canonical({'authority':'Origin accepted receipt/stage and authorized one fixed A1 USDC current pair acquisition, max8 calls, no history','source_sha256':p.sha(__import__('pathlib').Path(__file__).read_bytes()),'max_calls':8,'scope':'fixed_public_A1_and_derived_vault_record_plus_USDC_program_config_dependencies','quote_admission':False}))
        c=p.Client(control,job)
        if c.state.get('blocked_reason')or any(x.get('inflight')for x in c.state['operators'].values()):raise SystemExit('control state blocked; no clearance or bypass')
        p.immutable(marker,p.canonical({'job':str(job),'authorization_sha256':p.sha((job/'authorization.json').read_bytes())}))
        plan=p.helper({'mode':'plan'});d=plan['descriptor'];floor=int(d['observedSlot']);pre={}
        try:
            for label in p.OPERATORS:
                genesis,_=c.call(label,'getGenesisHash',[])
                if genesis!=d['genesisHash']:c.block('owned_genesis_disagreement_pending_review')
                a=next(a for a in plan['bundles']['usdc']if a['role']=='wallet_profile')
                raw,_=c.call(label,'getAccountInfo',[a['address'],{'commitment':'finalized','encoding':'base64','minContextSlot':floor}])
                slot,value=p.contextual(raw)
                if slot<floor:c.block('owned_wallet_context_pending_review')
                wallet=p.account('wallet_profile',a['address'],value);pre[label]={'slot':slot,'wallet':wallet,'plan':p.helper({'mode':'plan','wallet_profile':wallet})}
            if p.canonical(pre[list(p.OPERATORS)[0]]['wallet'])!=p.canonical(pre[list(p.OPERATORS)[1]]['wallet']):c.block('owned_wallet_disagreement_pending_review')
            plan=pre[list(p.OPERATORS)[0]]['plan'];roles={a['address']:a for a in plan['programs']+plan['bundles']['usdc']+plan['owned_records']};addresses=sorted(roles)
            if len(addresses)!=17:raise p.Unavailable('owned_fixed_account_count')
            for label in p.OPERATORS:
                raw,_=c.call(label,'getMultipleAccounts',[addresses,{'commitment':'finalized','encoding':'base64','minContextSlot':max(floor,pre[label]['slot'])}],p.IMAGE_CAP)
                slot,values=p.contextual(raw,len(addresses))
                if slot<max(floor,pre[label]['slot']):c.block('owned_batch_context_pending_review')
            result={'status':'captured_unadmitted','quote_admission':False}
        except Exception as e:
            result={'status':'unknown_blocked','reason':str(e)if isinstance(e,p.Unavailable)else type(e).__name__,'quote_admission':False}
        assert c.calls<=8
        result.update(network_calls=c.calls,raw_response_bytes=str(c.raw_bytes),history_requests=0,transactions_submitted=0)
        p.immutable(job/'result.json',p.canonical(result));p.immutable(job/'manifest.json',p.canonical({'sha256':{x.name:p.sha(x.read_bytes())for x in sorted(job.iterdir())if x.is_file()}}))
        # Derivation and byte checks are recomputed from immutable capture records, never supplied labels.
        if result['status']=='captured_unadmitted':
            checked=trusted.checked_current(job)
            summary={'snapshot_id':checked['snapshot_id'],'pair':checked['pair'],'absent_roles':checked['absent_roles'],'contexts':{k:v['slot']for k,v in checked['sources'].items()}}
            p.immutable(control/'owned-checked-v1.json',p.canonical({'job':str(job),'manifest_sha256':p.sha((job/'manifest.json').read_bytes()),'summary':summary}))
        print(json.dumps({'directory':str(job),**result}))


if __name__=='__main__':main()
