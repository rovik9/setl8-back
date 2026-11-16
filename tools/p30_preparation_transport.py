#!/usr/bin/env python3
"""Inactive candidate transport: fixed two operators, no history or broadcast methods.
Shared denial/cooldown state and exclusive lock with the accepted acquisition driver.
"""
import base64
import time
from p30_acquire import (Unavailable, OPERATORS, RAW_BUDGET, IMAGE_CAP, SMALL_CAP,
    canonical, strict, immutable, atomic, sha, uint, retry_after, transport)
MAX_CALLS = 24
TX_CAP = SMALL_CAP

def validate_params(method, params):
    if not isinstance(params,list): raise Unavailable('parameters_not_allowed')
    config=lambda c: isinstance(c,dict) and c.get('commitment')=='finalized' and set(c)<={'commitment','minContextSlot'} and ('minContextSlot' not in c or type(c['minContextSlot'])is int and 0<=c['minContextSlot']<=2**64-1)
    if method=='getGenesisHash': ok=params==[]
    elif method in ('getAccountInfo','getMultipleAccounts'):
        from p30_acquire import validate_params as old
        old(method,params); return
    elif method in ('getLatestBlockhash','getBlockHeight'): ok=len(params)==1 and config(params[0])
    elif method=='isBlockhashValid': ok=len(params)==2 and isinstance(params[0],str) and 32<=len(params[0])<=44 and params[0].isascii() and params[0].isalnum() and config(params[1])
    elif method=='getFeeForMessage':
        ok=len(params)==2 and isinstance(params[0],str) and len(params[0])<=1644 and config(params[1])
        if ok:
            try: b=base64.b64decode(params[0],validate=True); ok=len(b)<=1167 and base64.b64encode(b).decode()==params[0]
            except ValueError: ok=False
    elif method=='getMinimumBalanceForRentExemption': ok=len(params)==2 and type(params[0])is int and params[0]in (56,115,207) and params[1]=={'commitment':'finalized'}
    elif method=='simulateTransaction':
        ok=len(params)==2 and isinstance(params[0],str) and len(params[0])<=1644 and isinstance(params[1],dict) and set(params[1])=={'commitment','minContextSlot','encoding','sigVerify','replaceRecentBlockhash'} and config({k:params[1][k]for k in ('commitment','minContextSlot')}) and params[1]['encoding']=='base64' and params[1]['sigVerify']is False and params[1]['replaceRecentBlockhash']is False
        if ok:
            try: b=base64.b64decode(params[0],validate=True); ok=65<len(b)<=1232 and b[:65]==b'\x01'+bytes(64) and base64.b64encode(b).decode()==params[0]
            except ValueError: ok=False
    else: ok=False
    if not ok: raise Unavailable('parameters_not_allowed')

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
        allowed_cap = IMAGE_CAP if method == 'getMultipleAccounts' else SMALL_CAP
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
            v = strict(b)
            if not isinstance(v, dict) or set(v) not in ({'jsonrpc','id','result'}, {'jsonrpc','id','error'}) or v['jsonrpc'] != '2.0' or type(v['id']) is not int or v['id'] != self.calls:
                raise Unavailable('unexpected_jsonrpc_envelope')
        except (Unavailable, KeyError, TypeError):
            self.block('invalid_rpc_envelope_pending_review')
        if 'error' in v:
            s['not_before_ns'] = str(received+60_000_000_000)
            self.save()
            raise Unavailable('rpc_error_unavailable_no_retry')
        return v['result'], result

