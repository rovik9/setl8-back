#!/usr/bin/env python3
"""One reviewed clearance, four remaining fixed public history reads. No generic reset."""
import fcntl
import json
from pathlib import Path
import sys
import time
import p30_acquire as p

EXPECTED_STATE_SHA = '5952a91c404b1ad56473f48c94fb76a73262b7f8531a0539231433b0c98d8add'
REVIEWED_SOURCE_SHA = 'e7f177802e1f7ad8b50e898edcd7a1409f4d44b34c430654e98d9f80f82fc1cb'
RAW_TRANSACTION_SHA = 'bd145edda1d19a0dc871a23483e517a33c50bd12f891e4c7f9682027feda2bd8'
ORIGINAL = p.BASE/'run-1793503578075041000'
REVIEW = Path('/Users/rovik/Documents/ChatGPT/Setl8/coordination/reviews/backend-p30-acquisition-preliminary.json')


def verify_state(raw):
    v = p.strict(raw)
    if p.sha(raw) != EXPECTED_STATE_SHA or v.get('blocked_reason') != 'invalid_rpc_envelope_pending_review' or any(s.get('inflight') is not False for s in v['operators'].values()):
        raise p.Unavailable('reviewed_control_state_differs_no_clearance')
    return v


def main():
    if len(sys.argv) != 1:raise SystemExit('No arguments; one reviewed fixed continuation only')
    control=p.BASE/'control'
    with (control/'job.lock').open('a+b') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        marker=control/'history-clearance-v1.json'
        if marker.exists():raise SystemExit('reviewed_clearance_already_consumed_no_retry')
        before=(control/'state.json').read_bytes()
        verify_state(before)
        if p.sha(Path(p.__file__).read_bytes()) != REVIEWED_SOURCE_SHA or p.sha((ORIGINAL/'08-solana_public_devnet-getTransaction.response.bin').read_bytes()) != RAW_TRANSACTION_SHA:
            raise SystemExit('reviewed_source_or_raw_differs_no_clearance')
        manifest=p.strict((ORIGINAL/'manifest.json').read_bytes())
        for name,h in manifest['sha256'].items():
            if p.sha((ORIGINAL/name).read_bytes()) != h:raise SystemExit('original_manifest_mismatch_no_clearance')
        job=p.BASE/('history-'+str(time.time_ns()));job.mkdir()
        p.immutable(job/'state-before.json',before)
        clearance={'authority':'Origin chat01a163e5-7a42-7e13-b9fd-418a3336624e explicitly authorized one exact known parser-block clearance and four fixed remaining reads after checkpoint','review_record_sha256':p.sha(REVIEW.read_bytes()),'expected_state_sha256':EXPECTED_STATE_SHA,'reviewed_source_sha256':REVIEWED_SOURCE_SHA,'raw_transaction_sha256':RAW_TRANSACTION_SHA,'original_manifest_sha256':p.sha((ORIGINAL/'manifest.json').read_bytes()),'continuation_source_sha256':p.sha(Path(__file__).read_bytes()),'max_network_calls':4,'completed_eight_calls_not_repeated':True,'serving_capability':'disabled'}
        p.immutable(job/'clearance.json',p.canonical(clearance))
        # Persist consumed authorization before clearing. A crash cannot automatically reuse it.
        p.immutable(marker,p.canonical({**clearance,'job':str(job)}))
        c=p.Client(control,job)
        del c.state['blocked_reason']
        c.save()
        try:
            solana,_=c.call('solana_public_devnet','getSignaturesForAddress',[p.ACCOUNT,{'commitment':'finalized','limit':20}])
            solana_count=p.address_history_count(solana)
            status,_=c.call('onfinality_public_devnet','getSignatureStatuses',[[p.SIGNATURE],{'searchTransactionHistory':True}])
            status_present=p.status_presence(status)
            transaction,_=c.call('onfinality_public_devnet','getTransaction',[p.SIGNATURE,{'encoding':'json','commitment':'finalized','maxSupportedTransactionVersion':0}],p.TX_CAP)
            tx_present=p.transaction_presence(transaction)
            onfinality,_=c.call('onfinality_public_devnet','getSignaturesForAddress',[p.ACCOUNT,{'commitment':'finalized','limit':20}])
            count=p.address_history_count(onfinality)
            result={'status':'recorded_unadmitted','solana_address_signature_count':solana_count,'onfinality_signature_status_present':status_present,'onfinality_transaction_present':tx_present,'onfinality_address_signature_count':count,'history_completeness':'unknown','receipt_authenticated':False}
        except Exception as e:
            result={'status':'unknown_blocked','reason':str(e) if isinstance(e,p.Unavailable) else type(e).__name__,'receipt_authenticated':False}
        result.update(network_calls=c.calls,raw_response_bytes=str(c.raw_bytes),transactions_submitted=0,serving_capability='disabled')
        p.immutable(job/'state-after.json',(control/'state.json').read_bytes())
        p.immutable(job/'result.json',p.canonical(result))
        p.immutable(job/'manifest.json',p.canonical({'sha256':{x.name:p.sha(x.read_bytes()) for x in sorted(job.iterdir()) if x.is_file()}}))
        print(json.dumps({'directory':str(job),**result}))


if __name__=='__main__':main()
