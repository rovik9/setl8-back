#!/usr/bin/env python3
"""Offline checks for tools/live_prices.py. No network, no keys, no evidence files written.

Run: python3 tools/check_live_prices.py
"""
import http.client
import json
import re
import subprocess
import sys
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import live_prices as lp  # noqa: E402

SOURCE = Path(lp.__file__).read_text()
ALL_MIDS = json.dumps({s: '100.5' for s in lp.SYMBOLS}).encode()


def candle_body(symbol, interval, count=3):
    base = 1_700_000_000_000
    step = lp.INTERVALS[interval] * 1000
    return json.dumps([{'s': symbol, 'i': interval, 't': base + n * step, 'T': base + (n + 1) * step - 1,
                        'o': '10', 'h': '12', 'l': '9', 'c': '11', 'v': '5'} for n in range(count)]).encode()


class Provider:
    """Scriptable stand-in for the fixed Hyperliquid endpoint."""

    def __init__(self):
        self.up = True
        self.calls = []

    def fetch(self, payload):
        request = json.loads(payload)
        self.calls.append(request)
        if not self.up:
            return 7, b'', b'000'  # curl: could not connect
        if request['type'] == 'allMids':
            return 0, ALL_MIDS, b'200'
        req = request['req']
        return 0, candle_body(req['coin'], req['interval']), b'200'


class Clock:
    def __init__(self):
        self.now = 1000.0

    def __call__(self):
        return self.now

    def advance(self, seconds):
        self.now += seconds


def make_hub():
    provider, clock = Provider(), Clock()
    return lp.Hub(fetch=provider.fetch, clock=clock, evidence=None), provider, clock


class RecoveryTests(unittest.TestCase):
    def test_backoff_is_5_then_15_then_30_and_recovers_automatically(self):
        hub, provider, clock = make_hub()
        self.assertEqual(lp.BACKOFF_SECONDS, (5, 15, 30))
        first = hub.prices()
        self.assertEqual((first['state'], len(first['prices'])), ('ready', len(lp.SYMBOLS)))

        provider.up = False
        clock.advance(2)
        outage = hub.prices()  # failure 1 -> wait 5 s
        self.assertEqual((outage['state'], outage['prices']), ('unreachable', []))
        calls = len(provider.calls)

        # Attempt times after the first failure: +5 s, then +15 s later, then +30 s later, then every 30 s.
        for wait, label in ((5, 'second'), (15, 'third'), (30, 'fourth'), (30, 'fifth')):
            clock.advance(wait - 0.5)  # inside the window: provider must not be contacted
            self.assertEqual(hub.prices()['state'], 'unreachable', label)
            self.assertEqual(hub.prices()['prices'], [], label)
            self.assertEqual(len(provider.calls), calls, 'no provider call inside the %s window' % label)
            clock.advance(0.6)  # window has elapsed: exactly one retry
            self.assertEqual(hub.prices()['state'], 'unreachable', label)
            calls += 1
            self.assertEqual(len(provider.calls), calls, 'one retry after the %s window' % label)

        provider.up = True  # provider returns; nothing is restarted
        clock.advance(29.4)
        self.assertEqual(hub.prices()['state'], 'unreachable')  # still inside the 30 s window
        clock.advance(0.7)
        recovered = hub.prices()
        self.assertEqual(recovered['state'], 'ready')
        self.assertEqual(len(recovered['prices']), len(lp.SYMBOLS))
        self.assertEqual(hub.failures, 0)

        provider.up = False  # a later outage starts again at 5 s, not 30 s
        clock.advance(2)
        hub.prices()
        calls = len(provider.calls)
        clock.advance(4.9)
        hub.prices()
        self.assertEqual(len(provider.calls), calls)
        clock.advance(0.2)
        hub.prices()
        self.assertEqual(len(provider.calls), calls + 1)

    def test_unavailable_state_is_neutral_and_never_serves_old_prices(self):
        hub, provider, clock = make_hub()
        hub.prices()
        provider.up = False
        clock.advance(2)
        data = hub.prices()
        self.assertEqual(data['prices'], [])
        self.assertEqual(data['state'], 'unreachable')
        self.assertEqual(data['execution_mode'], 'observation_only')
        self.assertEqual(hub.candles('BTC', '1m')['candles'], [])

    def test_candle_failure_backs_off_and_recovers(self):
        hub, provider, clock = make_hub()
        self.assertEqual(len(hub.candles('BTC', '1m')['candles']), 3)
        provider.up = False
        clock.advance(6)  # candle cache (5 s) has expired
        down = hub.candles('BTC', '1m')
        self.assertEqual((down['state'], down['candles']), ('unreachable', []))
        calls = len(provider.calls)
        clock.advance(4)
        hub.candles('BTC', '1m')
        self.assertEqual(len(provider.calls), calls)
        provider.up = True
        clock.advance(1.5)
        back = hub.candles('BTC', '1m')
        self.assertEqual((back['state'], len(back['candles'])), ('ready', 3))

    def test_bad_provider_answers_count_as_failures(self):
        for code, body in ((b'500', ALL_MIDS), (b'200', b'not json'), (b'200', b'{"BTC":"0"}'),
                           (b'200', json.dumps({s: '-1' for s in lp.SYMBOLS}).encode()), (b'200', b'[]')):
            hub, provider, clock = make_hub()
            provider.fetch = lambda payload, code=code, body=body: (0, body, code)
            hub.fetch = provider.fetch
            self.assertEqual(hub.prices()['state'], 'unreachable', (code, body[:20]))
            self.assertEqual(hub.failures, 1)


class HttpTests(unittest.TestCase):
    def setUp(self):
        self.hub, self.provider, self.clock = make_hub()
        self.server = ThreadingHTTPServer((lp.HOST, 0), lp.handler(self.hub))
        self.port = self.server.server_port
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def get(self, path, host=None, method='GET'):
        conn = http.client.HTTPConnection(lp.HOST, self.port, timeout=5)
        conn.putrequest(method, path, skip_host=True)
        conn.putheader('Host', host or '%s:%d' % (lp.HOST, self.port))
        conn.endheaders()
        response = conn.getresponse()
        return response.status, json.loads(response.read())

    def test_binds_loopback_only(self):
        self.assertEqual(self.server.server_address[0], '127.0.0.1')
        self.assertEqual(lp.HOST, '127.0.0.1')
        self.assertEqual(lp.PORT, 8795)

    def test_outage_then_recovery_over_http(self):
        status, body = self.get('/v1/live/prices?ids=BTC')
        self.assertEqual((status, body['state'], len(body['prices'])), (200, 'ready', 1))
        self.provider.up = False
        self.clock.advance(2)
        status, body = self.get('/v1/live/prices?ids=BTC')
        self.assertEqual((status, body['state'], body['prices']), (200, 'unreachable', []))
        self.provider.up = True
        self.clock.advance(5.1)
        status, body = self.get('/v1/live/prices?ids=BTC')
        self.assertEqual((body['state'], len(body['prices'])), ('ready', 1))
        self.assertEqual(body['prices'][0]['time_basis'], 'received_time')

    def test_read_only_and_host_checked(self):
        self.assertEqual(self.get('/v1/live/prices?ids=BTC', method='POST')[0], 405)
        self.assertEqual(self.get('/v1/live/prices?ids=BTC', host='evil.example')[0], 403)
        self.assertEqual(self.get('/v1/live/prices?ids=DOGE2')[0], 400)
        self.assertEqual(self.get('/v1/live/other')[0], 404)


class BoundaryTests(unittest.TestCase):
    def test_single_fixed_endpoint_and_no_secrets(self):
        self.assertEqual(re.findall(r'https?://[^\s\'"]+', SOURCE),
                         [lp.ENDPOINT, 'http://127.0.0.1:5173', 'http://localhost:3000'])
        self.assertEqual(lp.ENDPOINT, 'https://api.hyperliquid.xyz/info')
        self.assertIsNone(re.search(r'api[_-]?key|secret|passw|bearer|authorization|private[_ ]key|environ|getenv',
                                    SOURCE, re.I))

    def test_curl_targets_only_the_fixed_endpoint(self):
        completed = subprocess.CompletedProcess([], 0, stdout=b'{}\n200', stderr=b'')
        with mock.patch.object(lp.subprocess, 'run', return_value=completed) as run:
            lp.curl_fetch('{"type":"allMids"}')
        argv = run.call_args.args[0]
        self.assertEqual(argv[0], 'curl')
        self.assertEqual(argv[-1], lp.ENDPOINT)
        self.assertEqual(sum(a.startswith('http') for a in argv), 1)

    def test_curl_failure_is_reported_not_raised(self):
        with mock.patch.object(lp.subprocess, 'run', side_effect=subprocess.TimeoutExpired('curl', 9)):
            self.assertEqual(lp.curl_fetch('{}'), (1, b'', b'000'))
        with mock.patch.object(lp.subprocess, 'run', side_effect=FileNotFoundError('curl')):
            self.assertEqual(lp.curl_fetch('{}'), (1, b'', b'000'))


if __name__ == '__main__':
    unittest.main(verbosity=2)
