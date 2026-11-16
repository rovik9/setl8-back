#!/usr/bin/env python3
"""Observation-only Hyperliquid public midpoint sidecar. No order or wallet API."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from decimal import Decimal, InvalidOperation
from pathlib import Path
from urllib.parse import urlsplit, parse_qs
import hashlib
import json
import subprocess
import threading
import time

HOST, PORT = '127.0.0.1', 8795
PROVIDER = 'Hyperliquid'
ENDPOINT = 'https://api.hyperliquid.xyz/info'
SYMBOLS = ('BTC', 'ETH', 'BNB', 'XRP', 'SOL', 'TRX', 'ZEC', 'HYPE', 'XMR', 'DOGE', 'LINK', 'ADA', 'XLM', 'BCH', 'NEAR', 'UNI', 'LTC', 'AVAX', 'SUI', 'HBAR')
INTERVALS = {'1m': 60, '5m': 300, '15m': 900, '30m': 1800, '1h': 3600, '4h': 14400, '1d': 86400}
ORIGINS = {'http://127.0.0.1:5173', 'http://localhost:3000'}
EVIDENCE = Path(__file__).resolve().parents[1] / '.local/live-prices-20261108'
# After an acquisition failure the provider is not contacted again for 5 s, then 15 s, then every 30 s
# until one acquisition succeeds. Requests made during that wait get the neutral unavailable state.
BACKOFF_SECONDS = (5, 15, 30)

def normalize(raw, received_ms):
    data = json.loads(raw)
    rows = []
    for symbol in SYMBOLS:
        value = data.get(symbol)
        if not isinstance(value, str) or len(value) > 60:
            raise ValueError('symbol_or_price_invalid')
        price = Decimal(value)
        if not price.is_finite() or price <= 0:
            raise ValueError('price_invalid')
        rows.append({'id': symbol, 'symbol': symbol + '/USD', 'price': value,
                     'provider_timestamp_ms': None, 'received_timestamp_ms': str(received_ms),
                     'time_basis': 'received_time', 'price_kind': 'perpetual_midpoint'})
    return rows

def normalize_candles(raw, symbol, interval):
    data = json.loads(raw)
    if not isinstance(data, list) or not data or len(data) > 502:
        raise ValueError('candles_missing')
    rows = []
    previous = -1
    for c in data:
        if c.get('s') != symbol or c.get('i') != interval:
            raise ValueError('candle_identity_mismatch')
        start, end = c.get('t'), c.get('T')
        if type(start) is not int or type(end) is not int or start <= previous or end < start:
            raise ValueError('candle_time_invalid')
        values = []
        for key in ('o', 'h', 'l', 'c', 'v'):
            value = c.get(key)
            if not isinstance(value, str) or len(value) > 60:
                raise ValueError('candle_value_invalid')
            n = Decimal(value)
            if not n.is_finite() or n < 0 or (key != 'v' and n == 0):
                raise ValueError('candle_value_invalid')
            values.append(n)
        o, h, l, close, volume = values
        if h < max(o, close) or l > min(o, close) or l > h:
            raise ValueError('candle_range_invalid')
        rows.append({'time': start // 1000, 'end_ms': str(end), 'open': str(o), 'high': str(h),
                     'low': str(l), 'close': str(close), 'volume': str(volume)})
        previous = start
    return rows

def curl_fetch(payload):
    """The only network call: one fixed POST to the Hyperliquid public info endpoint."""
    try:
        result = subprocess.run(['curl', '--silent', '--show-error', '--max-time', '7',
            '--max-filesize', '1000000', '--write-out', '\n%{http_code}',
            '--header', 'Content-Type: application/json', '--data', payload, ENDPOINT],
            capture_output=True, timeout=9)
    except (OSError, subprocess.TimeoutExpired):
        return 1, b'', b'000'
    body, _, code = result.stdout.rpartition(b'\n')
    return result.returncode, body, code

class Hub:
    def __init__(self, fetch=curl_fetch, clock=time.monotonic, evidence=EVIDENCE):
        self.fetch = fetch
        self.clock = clock
        self.evidence = evidence
        self.lock = threading.Lock()
        self.latest = []
        self.last_attempt = None
        self.failures = 0
        self.retry_at = 0.0
        self.candle_cache = {}

    @property
    def blocked(self):
        return self.failures > 0

    def fail(self):
        self.failures += 1
        self.retry_at = self.clock() + BACKOFF_SECONDS[min(self.failures, len(BACKOFF_SECONDS)) - 1]
        self.latest = []
        self.candle_cache.clear()

    def succeed(self):
        self.failures = 0
        self.retry_at = 0.0

    def waiting(self):
        """True while a failed acquisition is backing off; the provider must not be contacted."""
        return self.failures > 0 and self.clock() < self.retry_at

    def status(self):
        return {'api_version': '1', 'provider': PROVIDER, 'state': 'unreachable' if self.blocked else 'ready',
                'execution_mode': 'observation_only', 'time_basis': 'received_time',
                'provider_timestamp_available': False, 'poll_interval_ms': 1000}

    def acquire(self, request, name, extra):
        returncode, body, code = self.fetch(json.dumps(request))
        received = time.time_ns() // 1000000
        if self.evidence is not None:
            self.evidence.mkdir(parents=True, exist_ok=True)
            (self.evidence / (str(received) + name + '.response.json')).write_bytes(body)
            (self.evidence / (str(received) + name + '.capture.json')).write_text(json.dumps({
                'provider': PROVIDER, 'endpoint': ENDPOINT, 'http_status': code.decode(errors='replace'),
                'curl_exit': returncode, 'received_timestamp_ms': str(received), 'request': request,
                'sha256': hashlib.sha256(body).hexdigest(), 'provider_timestamp_ms': None, **extra}, indent=2))
        if returncode or code != b'200':
            raise ValueError('provider_unreachable')
        return body, received

    def candles(self, symbol, interval):
        key = (symbol, interval)
        prior = self.candle_cache.get(key)
        if self.waiting():
            return self.status() | {'candles': [], 'id': symbol, 'interval': interval}
        if prior and self.clock() - prior[0] < 5:
            return prior[1]
        end = time.time_ns() // 1000000
        request = {'type': 'candleSnapshot', 'req': {'coin': symbol,
            'interval': interval, 'startTime': end - INTERVALS[interval] * 1000 * 400, 'endTime': end}}
        try:
            body, received = self.acquire(request, '-candles-' + symbol + '-' + interval, {})
            candles = normalize_candles(body, symbol, interval)
        except (ValueError, InvalidOperation, TypeError, AttributeError):
            self.fail()
            return self.status() | {'candles': [], 'id': symbol, 'interval': interval}
        self.succeed()
        data = self.status() | {'id': symbol, 'symbol': symbol + '/USD', 'interval': interval,
            'received_timestamp_ms': str(received), 'candles': candles,
            'candle_source': 'Hyperliquid exchange OHLCV'}
        self.candle_cache[key] = (self.clock(), data)
        return data

    def prices(self):
        if self.waiting():
            return self.status() | {'prices': []}
        if self.failures == 0 and self.last_attempt is not None and self.clock() - self.last_attempt < 1:
            return self.status() | {'prices': self.latest}
        self.last_attempt = self.clock()
        try:
            body, received = self.acquire({'type': 'allMids'}, '', {})
            self.latest = normalize(body, received)
        except (ValueError, InvalidOperation, TypeError, AttributeError):
            self.fail()
            return self.status() | {'prices': []}
        self.succeed()
        return self.status() | {'prices': self.latest}

def handler(hub):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            origin = self.headers.get('Origin')
            if self.headers.get('Host') != f'{HOST}:{self.server.server_port}' or (origin and origin not in ORIGINS):
                self.reply(403, {'error': 'origin_or_host_rejected'})
                return
            path = urlsplit(self.path)
            query = parse_qs(path.query, keep_blank_values=True)
            with hub.lock:
                if path.path == '/v1/live/status' and not query:
                    data = hub.status()
                elif path.path == '/v1/live/markets' and not query:
                    data = hub.status() | {'markets': [{'id': s, 'symbol': s + '/USD', 'price_kind': 'perpetual_midpoint'} for s in SYMBOLS]}
                elif path.path == '/v1/live/candles' and set(query) == {'id', 'interval'}:
                    if any(len(query[k]) != 1 for k in query) or query['id'][0] not in SYMBOLS or query['interval'][0] not in INTERVALS:
                        self.reply(400, {'error': 'unsupported_symbol_or_interval'})
                        return
                    data = hub.candles(query['id'][0], query['interval'][0])
                elif path.path == '/v1/live/prices' and set(query) == {'ids'} and len(query['ids']) == 1:
                    ids = query['ids'][0].split(',')
                    if not ids or len(ids) > len(SYMBOLS) or len(set(ids)) != len(ids) or any(s not in SYMBOLS for s in ids):
                        self.reply(400, {'error': 'unsupported_symbol'})
                        return
                    data = hub.prices()
                    data = data | {'prices': [r for r in data['prices'] if r['id'] in ids]}
                else:
                    self.reply(404, {'error': 'route_unavailable'})
                    return
            self.reply(200, data)

        def reply(self, code, data):
            raw = json.dumps(data).encode()
            self.send_response(code)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(raw)))
            self.send_header('Cache-Control', 'no-store')
            if self.headers.get('Origin') in ORIGINS:
                self.send_header('Access-Control-Allow-Origin', self.headers['Origin'])
            self.end_headers()
            self.wfile.write(raw)

        def do_POST(self):
            self.reply(405, {'error': 'read_only'})
    return Handler

if __name__ == '__main__':
    ThreadingHTTPServer((HOST, PORT), handler(Hub())).serve_forever()
