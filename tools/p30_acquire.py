#!/usr/bin/env python3
"""One bounded read-only P30 observation. No endpoints/wallets/methods supplied by callers."""
import base64
import calendar
import contextlib
import decimal
import email.utils
import fcntl
import hashlib
import http.client
import json
import multiprocessing
import os
from pathlib import Path
import ssl
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
BASE = ROOT / '.local/p30-acquisition'
TARGET = ROOT / '.local/purchase-foundation/target/debug'
OPERATORS = {
    'solana_public_devnet': ('api.devnet.solana.com', '/'),
    'onfinality_public_devnet': ('solana-devnet.api.onfinality.io', '/public'),
}
SIGNATURE = '5FntrpmrjQD3KKrcm8Y9d46ciYzHgjDSph8Gw4bJeGWAS3dgX971B9W2UqwFEm7xfQ7yCkwKxzDzYNM6UJD4zeiv'
ACCOUNT = 'A3ncHBKQRrRNKVaeH9WuhMmwZ22BNoKyeCFsxK6ZwpvU'
METHODS = {'getGenesisHash', 'getAccountInfo', 'getMultipleAccounts', 'getSignatureStatuses', 'getTransaction', 'getSignaturesForAddress'}
MAX_CALLS = 12
RAW_BUDGET = 12 * 1024 * 1024
IMAGE_CAP = 4 * 1024 * 1024
SMALL_CAP = 65536
TX_CAP = 262144
U64 = (1 << 64) - 1


class Unavailable(Exception):
    pass


def sha(b):
    return hashlib.sha256(b).hexdigest()


def canonical(v):
    return json.dumps(v, sort_keys=True, separators=(',', ':'), ensure_ascii=True).encode()


def unique(pairs):
    out = {}
    for k, v in pairs:
        if k in out:
            raise Unavailable('duplicate_json_field')
        out[k] = v
    return out


def reject_number(_):
    raise Unavailable('noninteger_json_number')


def strict(b):
    try:
        return json.loads(b, object_pairs_hook=unique, parse_float=reject_number, parse_constant=reject_number)
    except (ValueError, RecursionError) as e:
        raise Unavailable('malformed_json') from e


def transaction_json(b):
    """Retain exact JSON display decimals; never use them for atoms or decisions."""
    try:
        v = json.loads(b, object_pairs_hook=unique, parse_float=decimal.Decimal, parse_constant=reject_number)
    except (ValueError, RecursionError, decimal.InvalidOperation) as e:
        raise Unavailable('malformed_transaction_json') from e
    def check(value, path=()):
        if isinstance(value, decimal.Decimal):
            if not (len(path) == 6 and path[:2] == ('result','meta') and path[2] in ('preTokenBalances','postTokenBalances') and type(path[3]) is int and path[4:] == ('uiTokenAmount','uiAmount')):
                raise Unavailable('unexpected_noninteger_transaction_field')
            if not value.is_finite():
                raise Unavailable('nonfinite_display_decimal')
        elif isinstance(value, dict):
            for k, x in value.items():check(x,path+(k,))
        elif isinstance(value, list):
            for i, x in enumerate(value):check(x,path+(i,))
    check(v)
    return v


def uint(v):
    if type(v) is not int or not 0 <= v <= U64:
        raise Unavailable('invalid_u64')
    return v


def immutable(path, data):
    with path.open('xb') as out:
        out.write(data)
        out.flush()
        os.fsync(out.fileno())
    path.chmod(0o444)


def atomic(path, v):
    temp = path.with_suffix('.tmp')
    with temp.open('wb') as f:
        f.write(canonical(v))
        f.flush()
        os.fsync(f.fileno())
    os.replace(temp, path)
    fd = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def retry_after(value, now_ns):
    if value is None or len(value) > 200:
        raise Unavailable('retry_after_unknown_review_required')
    if value.isascii() and value.isdigit() and len(value) <= 20:
        return now_ns + uint(int(value)) * 1_000_000_000
    try:
        date = email.utils.parsedate_to_datetime(value)
        if date.utcoffset() is None:
            raise ValueError('timezone')
        import datetime
        utc = date.astimezone(datetime.timezone.utc)
        return max(now_ns, calendar.timegm(utc.utctimetuple()) * 1_000_000_000)
    except (ValueError, TypeError, OverflowError) as e:
        raise Unavailable('retry_after_invalid_review_required') from e


def _network_worker(label, request, path, cap, channel):
    """Child has a parent-enforced 15s total lifetime, including DNS/TLS/body reads."""
    conn = None
    result = {'status': None, 'headers': {}, 'transport_error': None, 'truncated': False}
    try:
        host, target = OPERATORS[label]
        conn = http.client.HTTPSConnection(host, timeout=14, context=ssl.create_default_context())
        conn.request('POST', target, body=request, headers={'Content-Type': 'application/json', 'Accept': 'application/json', 'Accept-Encoding': 'identity', 'User-Agent': 'setl8-p30-read-observer/1'})
        response = conn.getresponse()
        result['status'] = response.status
        for name in ['retry-after', 'content-type', 'content-encoding', 'location', 'date']:
            values = response.headers.get_all(name, [])
            if len(values) > 1 or any(len(x) > 2048 for x in values):
                raise Unavailable('ambiguous_response_headers')
            if values:
                # Location is not persisted: redirects are refused, never followed.
                if name != 'location':
                    result['headers'][name] = values[0]
        remaining = cap + 1
        with path.open('xb') as out:
            while remaining:
                chunk = response.read(min(65536, remaining))
                if not chunk:
                    break
                out.write(chunk)
                out.flush()
                remaining -= len(chunk)
            os.fsync(out.fileno())
        result['truncated'] = remaining == 0
    except Exception as e:
        # No arbitrary exception URL/headers/body in logs.
        result['transport_error'] = type(e).__name__
    finally:
        if conn:
            conn.close()
        with contextlib.suppress(Exception):
            channel.send(result)
        channel.close()


def transport(label, request, path, cap):
    ctx = multiprocessing.get_context('spawn')
    parent, child = ctx.Pipe(duplex=False)
    worker = ctx.Process(target=_network_worker, args=(label, request, path, cap, child))
    worker.start()
    child.close()
    worker.join(15)
    if worker.is_alive():
        worker.terminate()
        worker.join(2)
        if worker.is_alive():
            worker.kill()
            worker.join()
        result = {'status': None, 'headers': {}, 'transport_error': 'total_timeout', 'truncated': True}
    else:
        result = parent.recv() if parent.poll() else {'status': None, 'headers': {}, 'transport_error': 'worker_incomplete', 'truncated': True}
    parent.close()
    if not path.exists():
        path.touch(exist_ok=False)
    path.chmod(0o444)
    return result


def validate_params(method, params):
    if method not in METHODS or not isinstance(params, list):
        raise Unavailable('method_not_allowed')
    finalized = lambda x: isinstance(x, dict) and x.get('commitment') == 'finalized'
    if method == 'getGenesisHash':
        ok = params == []
    elif method in ('getAccountInfo', 'getMultipleAccounts'):
        ok = len(params) == 2 and finalized(params[1]) and set(params[1]) <= {'commitment', 'encoding', 'minContextSlot'} and params[1].get('encoding') == 'base64'
        keys = params[0] if method == 'getMultipleAccounts' and params else [params[0]] if params else []
        ok = ok and isinstance(keys, list) and 1 <= len(keys) <= 20 and all(isinstance(k, str) and 32 <= len(k) <= 44 and k.isascii() and k.isalnum() for k in keys) and len(set(keys)) == len(keys)
        if ok and 'minContextSlot' in params[1]:
            uint(params[1]['minContextSlot'])
    elif method == 'getSignatureStatuses':
        ok = params == [[SIGNATURE], {'searchTransactionHistory': True}]
    elif method == 'getTransaction':
        ok = params == [SIGNATURE, {'encoding': 'json', 'commitment': 'finalized', 'maxSupportedTransactionVersion': 0}]
    else:
        ok = params == [ACCOUNT, {'commitment': 'finalized', 'limit': 20}]
    if not ok:
        raise Unavailable('parameters_not_allowed')


class Client:
    """Caller must hold exclusive control/job.lock. Main enforces that across all P30 jobs."""
    def __init__(self, control, job, _transport=transport, _now=time.time_ns, _sleep=time.sleep):
        self.control, self.job = control, job
        self.state_path = control / 'state.json'
        self.state = strict(self.state_path.read_bytes()) if self.state_path.exists() else {'schema': 1, 'operators': {}}
        if self.state.get('schema') != 1:
            raise Unavailable('state_schema')
        self.calls, self.raw_bytes = 0, 0
        self.transport, self.now, self.sleep = _transport, _now, _sleep

    def save(self):
        atomic(self.state_path, self.state)

    def block(self, reason):
        self.state['blocked_reason'] = reason
        self.save()
        raise Unavailable(reason)

    def call(self, label, method, params, cap=SMALL_CAP):
        validate_params(method, params)
        allowed_cap = IMAGE_CAP if method == 'getMultipleAccounts' else TX_CAP if method == 'getTransaction' else SMALL_CAP
        if label not in OPERATORS or type(cap) is not int or not 1 <= cap <= allowed_cap:
            raise Unavailable('operator_or_cap_not_allowed')
        if self.calls >= MAX_CALLS or self.raw_bytes + cap + 1 > RAW_BUDGET:
            raise Unavailable('job_budget')
        if self.state.get('blocked_reason'):
            raise Unavailable('policy_blocked_pending_review')
        s = self.state['operators'].setdefault(label, {})
        if s.get('inflight'):
            self.block('interrupted_acquisition_pending_review')
        now = self.now()
        until = int(s.get('not_before_ns', '0'))
        if until > now:
            if until - now > 1_000_000_000:
                raise Unavailable('provider_cooldown_active')
            self.sleep((until-now) / 1_000_000_000)
            now = self.now()
            if now < until:
                raise Unavailable('provider_cooldown_active')
        self.calls += 1
        request = canonical({'jsonrpc': '2.0', 'id': self.calls, 'method': method, 'params': params})
        if len(request) > 8192:
            raise Unavailable('request_byte_limit')
        stem = f'{self.calls:02d}-{label}-{method}'
        immutable(self.job / (stem+'.request.json'), request)
        s.update(inflight=True, last_started_ns=str(now), not_before_ns=str(now+1_000_000_000))
        self.save()
        path = self.job / (stem+'.response.bin')
        result = self.transport(label, request, path, cap)
        received = self.now()
        b = path.read_bytes()
        self.raw_bytes += len(b)
        result.update(operator=label, endpoint='https://'+OPERATORS[label][0]+OPERATORS[label][1], method=method, params=params, commitment='finalized' if method not in ('getGenesisHash','getSignatureStatuses') else None, request_sha256=sha(request), response_sha256=sha(b), response_bytes=str(len(b)), started_unix_ns=str(now), received_unix_ns=str(received), response_limit_bytes=str(cap))
        immutable(self.job / (stem+'.capture.json'), canonical(result))
        s['inflight'] = False
        s['not_before_ns'] = str(max(int(s['not_before_ns']), received+1_000_000_000))
        status = result['status']
        if status == 403 or (status is not None and 300 <= status < 400):
            self.block('provider_denied_or_redirected_pending_review')
        if status == 429:
            try:
                s['not_before_ns'] = str(max(int(s['not_before_ns']), retry_after(result['headers'].get('retry-after'), received)))
            except Unavailable:
                self.block('rate_limit_without_valid_retry_after_pending_review')
            self.save()
            raise Unavailable('http429_cooldown_persisted_no_retry')
        if result.get('transport_error') or result.get('truncated') or len(b) > cap or status != 200:
            s['not_before_ns'] = str(max(int(s['not_before_ns']), received+60_000_000_000))
            self.save()
            raise Unavailable('transport_or_http_unavailable_no_retry')
        self.save()
        try:
            if result['headers'].get('content-encoding', 'identity').lower() != 'identity' or not result['headers'].get('content-type','').lower().startswith('application/json'):
                raise Unavailable('unsupported_response_encoding')
            v = transaction_json(b) if method == 'getTransaction' else strict(b)
            if not isinstance(v, dict) or set(v) not in ({'jsonrpc','id','result'}, {'jsonrpc','id','error'}) or v['jsonrpc'] != '2.0' or type(v['id']) is not int or v['id'] != self.calls:
                raise Unavailable('unexpected_jsonrpc_envelope')
        except (Unavailable, KeyError, TypeError):
            self.block('invalid_rpc_envelope_pending_review')
        if 'error' in v:
            s['not_before_ns'] = str(received+60_000_000_000)
            self.save()
            raise Unavailable('rpc_error_unavailable_no_retry')
        return v['result'], result


def account(role, address, v):
    if v is None:
        return {'role': role, 'address': address, 'owner': None, 'data_base64': None, 'executable': False}
    if not isinstance(v, dict) or not {'owner','data','executable','lamports','rentEpoch'} <= set(v) or set(v) - {'owner','data','executable','lamports','rentEpoch','space'}:
        raise Unavailable('invalid_account_shape')
    uint(v['lamports']); uint(v['rentEpoch'])
    if type(v['executable']) is not bool or not isinstance(v['owner'], str) or not isinstance(v['data'], list) or len(v['data']) != 2 or v['data'][1] != 'base64' or not isinstance(v['data'][0], str):
        raise Unavailable('invalid_account_encoding')
    data = v['data'][0]
    try:
        b = base64.b64decode(data, validate=True)
    except ValueError as e:
        raise Unavailable('invalid_account_base64') from e
    if base64.b64encode(b).decode() != data or ('space' in v and uint(v['space']) != len(b)):
        raise Unavailable('noncanonical_or_truncated_account')
    return {'role': role, 'address': address, 'owner': v['owner'], 'data_base64': data, 'executable': v['executable']}


def contextual(v, count=None):
    if not isinstance(v, dict) or set(v) != {'context','value'} or not isinstance(v['context'], dict) or set(v['context']) - {'slot','apiVersion'}:
        raise Unavailable('context_shape')
    slot = uint(v['context']['slot'])
    if count is not None and (not isinstance(v['value'], list) or len(v['value']) != count):
        raise Unavailable('account_batch_count')
    return slot, v['value']


def helper(v, checker=True):
    executable = TARGET / ('p30-observation-check' if checker else 'setl8-p30-snapshot-adapter')
    raw = canonical(v)
    if len(raw) > (6*1024*1024 if checker else 65536):
        raise Unavailable('offline_helper_input_limit')
    result = subprocess.run([str(executable)], input=raw, capture_output=True, timeout=10, cwd=ROOT)
    if result.returncode or len(result.stdout) > 65536:
        raise Unavailable('checked_snapshot_or_program_unavailable')
    return strict(result.stdout)


def status_presence(v):
    _, values = contextual(v,1)
    s = values[0]
    if s is None:return False
    if not isinstance(s,dict) or not {'slot','confirmations','err','confirmationStatus'} <= set(s) or s['confirmationStatus'] not in ('processed','confirmed','finalized'):
        raise Unavailable('signature_status_shape')
    uint(s['slot'])
    if s['confirmations'] is not None:uint(s['confirmations'])
    return True


def transaction_presence(tx):
    if tx is None:return False
    if not isinstance(tx,dict) or not {'slot','transaction','meta','blockTime'} <= set(tx):
        raise Unavailable('transaction_shape')
    uint(tx['slot'])
    if tx['blockTime'] is not None and type(tx['blockTime']) is not int:
        raise Unavailable('transaction_timestamp_type')
    t = tx['transaction']
    if not isinstance(t,dict) or not isinstance(t.get('signatures'),list) or not 1<=len(t['signatures'])<=64 or t['signatures'][0] != SIGNATURE or not isinstance(t.get('message'),dict) or (tx['meta'] is not None and not isinstance(tx['meta'],dict)):
        raise Unavailable('transaction_identity_or_shape')
    # Matching supplied signature text is availability only, not Ed25519/message/CPI verification.
    return True


def address_history_count(v):
    if not isinstance(v,list) or len(v)>20:
        raise Unavailable('address_history_shape')
    for row in v:
        if not isinstance(row,dict) or not {'signature','slot','err','blockTime'} <= set(row) or not isinstance(row['signature'],str) or not 64<=len(row['signature'])<=88:
            raise Unavailable('address_history_row_shape')
        uint(row['slot'])
        if row['blockTime'] is not None and type(row['blockTime']) is not int:
            raise Unavailable('address_history_timestamp_type')
    return str(len(v))


def acquire(c):
    plan = helper({'mode':'plan'})
    d = plan['descriptor']
    floor = uint(int(d['observedSlot']))
    pre = {}
    for label in OPERATORS:
        genesis, _ = c.call(label, 'getGenesisHash', [])
        if genesis != d['genesisHash']:
            c.block('genesis_identity_disagreement_pending_review')
        wallet_role = next(a for a in plan['bundles']['usdc'] if a['role']=='wallet_profile')
        v, capture = c.call(label,'getAccountInfo',[wallet_role['address'],{'commitment':'finalized','encoding':'base64','minContextSlot':floor}])
        slot, value = contextual(v)
        if slot < floor:
            c.block('context_below_floor_pending_review')
        wallet = account('wallet_profile',wallet_role['address'],value)
        resolved = helper({'mode':'plan','wallet_profile':wallet})
        pre[label] = {'wallet':wallet,'slot':slot,'plan':resolved}
    if canonical(pre[next(iter(OPERATORS))]['wallet']) != canonical(pre[list(OPERATORS)[1]]['wallet']):
        c.block('wallet_sources_disagree_pending_review')
    plan = pre[next(iter(OPERATORS))]['plan']
    by_address = {a['address']:a for a in plan['programs']}
    for name in ['usdc','usdt']:
        for a in plan['bundles'][name]:
            by_address.setdefault(a['address'],a)
    addresses = sorted(by_address)
    if len(addresses) != 20:
        raise Unavailable('dependency_count')
    observed, attestations = {}, {}
    for label in OPERATORS:
        minimum = max(floor,pre[label]['slot'])
        v, capture = c.call(label,'getMultipleAccounts',[addresses,{'commitment':'finalized','encoding':'base64','minContextSlot':minimum}],IMAGE_CAP)
        slot, values = contextual(v,len(addresses))
        if slot < minimum:
            c.block('batch_context_below_floor_pending_review')
        accounts = {address:account(by_address[address]['role'],address,raw) for address,raw in zip(addresses,values)}
        wallet_address = pre[label]['wallet']['address']
        if canonical(accounts[wallet_address]) != canonical(pre[label]['wallet']):
            raise Unavailable('wallet_changed_during_acquisition_no_reservation')
        program_accounts = [accounts[a['address']] for a in plan['programs']]
        try:
            attestations[label] = helper({'mode':'programs','accounts':program_accounts,'context_slot':str(slot)})
        except Unavailable:
            c.block('program_image_upgrade_identity_unavailable_pending_review')
        observed[label] = {'accounts':accounts,'context_slot':str(slot),'capture':capture}
    if canonical(observed[next(iter(OPERATORS))]['accounts']) != canonical(observed[list(OPERATORS)[1]]['accounts']):
        c.block('dependency_sources_disagree_pending_review')
    immutable(c.job/'program-observations.json',canonical(attestations))
    candidates = {}
    for name in ['usdc','usdt']:
        providers = []
        for label in OPERATORS:
            o = observed[label]
            roles = []
            for a in plan['bundles'][name]:
                roles.append({**o['accounts'][a['address']],'role':a['role']})
            providers.append({'label':label,'genesis_hash':d['genesisHash'],'commitment':'finalized','context_slot':o['context_slot'],'received_unix_ns':o['capture']['received_unix_ns'],'raw_response_sha256':o['capture']['response_sha256'],'accounts':roles})
        request = {'schema_version':'1','evidence_purpose':'unadmitted_rpc','descriptor':d,'wallet':plan['wallet'],'mint':name,'tier_index':'0','minimum_context_slot':str(max(floor,max(x['slot'] for x in pre.values()))),'providers':providers}
        immutable(c.job/(name+'-snapshot-input.json'),canonical(request))
        try:
            candidates[name] = helper(request,False)
        except Unavailable:
            candidates[name] = {'status':'unavailable','authoritative_quote':False,'serving_capability':'disabled','reason':'checked_snapshot_refused_no_synthetic_fallback'}
        immutable(c.job/(name+'-candidate.json'),canonical(candidates[name]))
    availability = {}
    for label in OPERATORS:
        status, _ = c.call(label,'getSignatureStatuses',[[SIGNATURE],{'searchTransactionHistory':True}])
        status_present = status_presence(status)
        tx, _ = c.call(label,'getTransaction',[SIGNATURE,{'encoding':'json','commitment':'finalized','maxSupportedTransactionVersion':0}],TX_CAP)
        tx_present = transaction_presence(tx)
        signatures, _ = c.call(label,'getSignaturesForAddress',[ACCOUNT,{'commitment':'finalized','limit':20}])
        # Availability evidence only. No receipt, message, signature or CPI authentication here.
        availability[label] = {'signature_status_present':status_present,'transaction_present':tx_present,'address_signature_count':address_history_count(signatures),'receipt_authenticated':False,'history_completeness':'unknown'}
    immutable(c.job/'history-availability.json',canonical(availability))
    return {'status':'recorded_unadmitted','context_slots':{k:v['context_slot'] for k,v in observed.items()},'candidates':{k:('decoded_disabled' if v.get('format') else 'unavailable') for k,v in candidates.items()},'history':availability,'operator_infrastructure_independence':'not_established','receipt_authenticated':False}


def main():
    # No arbitrary endpoint/wallet/method/archive CLI. One explicit invocation is one job.
    import sys
    if len(sys.argv) != 1:
        raise SystemExit('No arguments supported; fixed public read-only profile only')
    BASE.mkdir(parents=True,exist_ok=True)
    control = BASE/'control'; control.mkdir(exist_ok=True)
    with (control/'job.lock').open('a+b') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        if sum(p.stat().st_size for p in BASE.rglob('*') if p.is_file()) > 256*1024*1024:
            raise SystemExit('archive_capacity_review_required')
        job = BASE/('run-'+str(time.time_ns())); job.mkdir()
        immutable(job/'profile.json',canonical({'profile':'p30-read-observer-v1','evidence_purpose':'unadmitted_rpc','operators':OPERATORS,'max_calls':MAX_CALLS,'raw_budget':RAW_BUDGET,'request_limit':8192,'response_limits':{'accounts_and_images':IMAGE_CAP,'transaction':TX_CAP,'other':SMALL_CAP},'total_timeout_seconds':15,'public_signature':SIGNATURE,'public_account':ACCOUNT,'serving_capability':'disabled','source_hashes':{str(p.relative_to(ROOT)):sha(p.read_bytes()) for p in [Path(__file__),TARGET/'p30-observation-check',TARGET/'setl8-p30-snapshot-adapter']}}))
        c = Client(control,job)
        try:
            result = acquire(c)
        except Exception as e:
            result = {'status':'unknown_blocked','reason':str(e) if isinstance(e,Unavailable) else type(e).__name__,'serving_capability':'disabled','receipt_authenticated':False}
        result.update(network_calls=c.calls,raw_response_bytes=str(c.raw_bytes),source_or_prototype_writes=False,transactions_submitted=0)
        immutable(job/'result.json',canonical(result))
        immutable(job/'manifest.json',canonical({'sha256':{p.name:sha(p.read_bytes()) for p in sorted(job.iterdir()) if p.is_file()},'result':'result.json'}))
        print(json.dumps({'directory':str(job),**result}))


if __name__ == '__main__':
    main()
