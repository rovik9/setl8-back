#!/usr/bin/env python3
"""Bounded executable smoke; no wallet keys/cookies, providers or chain calls."""
import json
import os
import signal
import socket
import subprocess
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DATABASE = 'postgresql://127.0.0.1:55438/setl8_back_local'

def request(path, *, method='GET', origin=None, host='127.0.0.1:8788'):
    headers = {'Host': host}
    if origin is not None:
        headers['Origin'] = origin
    r = urllib.request.Request('http://127.0.0.1:8788' + path, headers=headers, method=method)
    try:
        response = urllib.request.urlopen(r, timeout=2)
    except urllib.error.HTTPError as exc:
        response = exc
    with response:
        body = response.read(262145)
        return response.status, dict(response.headers), json.loads(body) if body else None

def main():
    with socket.socket() as sock:
        sock.settimeout(1)
        if sock.connect_ex(('127.0.0.1', 8788)) == 0:
            raise RuntimeError('port 8788 already used; refusing to touch another listener')
    local = ROOT / '.local'
    local.mkdir(exist_ok=True)
    process = None
    results = {}
    with (local / 'm4-gateway-binary.log').open('w') as log:
        try:
            process = subprocess.Popen([str(ROOT / 'target/debug/setl8-gateway'), 'serve', 'config/gateway-local.json'],
                                       cwd=ROOT, env={**os.environ, 'SETL8_DATABASE_URL': DATABASE},
                                       stdout=log, stderr=log)
            deadline = time.monotonic() + 10
            while True:
                if process.poll() is not None:
                    raise RuntimeError('gateway startup failed; inspect binary log')
                try:
                    results['health'] = request('/healthz')[0]
                    break
                except (OSError, urllib.error.URLError):
                    if time.monotonic() >= deadline:
                        raise
                    time.sleep(0.05)
            results['unauthenticated_readiness'] = request('/readyz')[0]
            results['unauthenticated_profile'] = request('/v1/status')[0]
            results['wrong_origin'] = request('/v1/auth/session', origin='http://evil.test')[0]
            results['wrong_host'] = request('/healthz', host='evil.test')[0]
            status, headers, _ = request('/v1/auth/challenge', method='OPTIONS', origin='http://127.0.0.1:5173')
            results['preflight'] = status
            results['credentialed_cors'] = headers.get('access-control-allow-credentials') == 'true'
            assert results == {'health': 200, 'unauthenticated_readiness': 401, 'unauthenticated_profile': 401,
                               'wrong_origin': 403, 'wrong_host': 403, 'preflight': 204, 'credentialed_cors': True}, results
            process.send_signal(signal.SIGINT)
            assert process.wait(timeout=12) == 0
            results.update(scope='actual local gateway executable; no real wallet/browser or chain/provider calls',
                           shutdown_exit=0, temporary_gateway_stopped=True)
        finally:
            if process is not None and process.poll() is None:
                process.kill()
                process.wait(timeout=5)
    # Explicitly test the local restore-lineage/auth reset with no gateway
    # running. This does not restore/promote any backup or alter trading data.
    def scalar(sql):
        return subprocess.check_output(['/opt/homebrew/opt/postgresql@15/bin/psql', '-h', '127.0.0.1', '-p', '55438',
                                        '-d', 'setl8_back_local', '-tAc', sql], text=True).strip()
    before = scalar("SELECT jsonb_build_object('inputs',(SELECT count(*) FROM ordered_inputs),'results',(SELECT count(*) FROM processing_results),'events',(SELECT count(*) FROM chain_events),'deliveries',(SELECT count(*) FROM chain_deliveries),'updates',(SELECT count(*) FROM account_read_updates))")
    old_feed = scalar("SELECT feed_id FROM read_revision_clock WHERE singleton")
    reset = json.loads(subprocess.check_output([str(ROOT / 'target/debug/setl8-gateway'), 'reset-read-lineage'],
                                             cwd=ROOT, env={**os.environ, 'SETL8_DATABASE_URL': DATABASE}, text=True))
    assert reset['feed_id'] != old_feed
    assert scalar("SELECT count(*) FROM auth_sessions WHERE revoked_at IS NULL") == '0'
    assert scalar("SELECT count(*) FROM auth_challenges WHERE consumed_at IS NULL") == '0'
    after = scalar("SELECT jsonb_build_object('inputs',(SELECT count(*) FROM ordered_inputs),'results',(SELECT count(*) FROM processing_results),'events',(SELECT count(*) FROM chain_events),'deliveries',(SELECT count(*) FROM chain_deliveries),'updates',(SELECT count(*) FROM account_read_updates))")
    assert before == after
    results['local_read_lineage_reset'] = {'new_feed_identity': True, 'all_sessions_revoked': True,
        'outstanding_challenges_invalidated': True, 'trading_and_observation_history_counts_unchanged': True}
    (local / 'm4-binary-smoke.json').write_text(json.dumps(results, indent=2) + '\n')
    print(json.dumps(results, indent=2))

if __name__ == '__main__':
    main()
