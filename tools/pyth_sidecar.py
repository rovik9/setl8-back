#!/usr/bin/env python3
"""Fixed loopback Pyth market-data service. Provider credentials remain server-side."""
from collections import deque
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import threading
import time
from urllib.parse import parse_qs, urlsplit

import pyth_feed as provider

HOST = "127.0.0.1"
PORT = 8794
ORIGINS = {"http://127.0.0.1:5173", "http://localhost:3000"}
INTERVALS = {1, 5, 15, 60, 300, 900, 3600}


class Hub:
    def __init__(self, output, fetch=provider.fetch, clock=time.time_ns):
        self.output = Path(output)
        self.fetch = fetch
        self.clock = clock
        self.lock = threading.Lock()
        self.meta = {}
        self.catalog_time = 0
        self.price_time = 0
        self.latest = None
        self.latest_ids = []
        self.samples = deque(maxlen=2000)
        self.seen = set()
        self.sequence = 0
        self.blocked = None
        self.recorded_bytes = sum(p.stat().st_size for p in self.output.glob("*") if p.is_file())

    def state(self):
        if self.blocked:
            return "provider_blocked"
        return "ready" if os.environ.get("PYTH_API_KEY") else "credential_missing"

    def status(self):
        return {"api_version": "1", "source": "pyth_price_feeds", "state": self.state(),
                "required_environment": "PYTH_API_KEY", "provider_error": self.blocked,
                "channel": provider.CHANNEL, "poll_interval_ms": "1000",
                "execution_mode": "market_data_only", "canonical_trading_supported": False,
                "historical_backfill": False}

    def _record(self, body, capture):
        metadata=provider.canonical(capture)+b"\n"
        provider.require(self.recorded_bytes+len(body)+len(metadata)<=64*1024*1024, "capture_storage_limit")
        self.output.mkdir(parents=True, exist_ok=True)
        identity = capture["received_unix_ns"] + "-" + provider.digest(body)
        (self.output/(identity+".response.json")).write_bytes(body)
        (self.output/(identity+".capture.json")).write_bytes(metadata)
        self.recorded_bytes+=len(body)+len(metadata)

    def _call(self, method, endpoint, payload=None):
        provider.require(self.blocked is None, "provider_blocked")
        try:
            body, capture = self.fetch(method, endpoint, payload)
            self._record(body, capture)
            return body, capture
        except (ValueError, OSError):
            # No transparent retry after any failed provider attempt. Restart requires owner review.
            self.blocked = "provider_request_failed_review_required"
            raise ValueError(self.blocked) from None

    def markets(self):
        if self.state() != "ready":
            return self.status() | {"markets": []}
        now = self.clock()
        if not self.meta or now-self.catalog_time >= 900_000_000_000:
            body, _capture = self._call("GET", provider.SYMBOLS)
            try:
                self.meta = provider.catalog(body)
            except ValueError:
                self.blocked = "provider_catalog_invalid_review_required"
                raise
            self.catalog_time = now
        return self.status() | {"markets": list(self.meta.values())}

    def prices(self, ids):
        provider.latest_request(ids)
        provider.require(self.state() == "ready", self.state())
        self.markets()
        provider.require(all(i in self.meta for i in ids), "feed_not_in_catalog")
        now = self.clock()
        # One shared provider request per second across all clients and selections.
        if now-self.price_time < 1_000_000_000:
            provider.require(self.latest is not None and self.latest_ids == ids, "selection_refresh_throttled")
            return self.latest | {"state": self.state()}
        self.price_time = now
        body, capture = self._call("POST", provider.LATEST, provider.latest_request(ids))
        try:
            batch = provider.normalize(body, ids, capture["received_unix_ns"], self.meta)
        except ValueError:
            self.blocked = "provider_prices_invalid_review_required"
            raise
        for sample in batch["samples"]:
            identity = (sample["feed_id"], sample["source_unix_ns"], sample["price_integer"], sample["price_exponent"])
            if identity in self.seen:
                continue
            if len(self.samples) == self.samples.maxlen:
                old = self.samples[0]
                self.seen.discard((old["feed_id"], old["source_unix_ns"], old["price_integer"], old["price_exponent"]))
            self.sequence += 1
            self.samples.append(sample | {"recording_sequence": str(self.sequence)})
            self.seen.add(identity)
        self.latest_ids = ids[:]
        self.latest = batch
        return batch | {"state": self.state()}

    def candles(self, feed, interval, start, end):
        provider.require(interval in INTERVALS and 0 <= start < end and end-start <= 86400,
                         "bounded_candle_range_required")
        cutoff = self.sequence
        rows = [s for s in self.samples if s["feed_id"] == str(feed)
                and start*1_000_000_000 <= int(s["source_unix_ns"]) < end*1_000_000_000]
        rows.sort(key=lambda s: (int(s["source_unix_ns"]), int(s["received_unix_ns"]),
                                 s["raw_sha256"], int(s["recording_sequence"])))
        candles = {}
        for sample in rows:
            second = int(sample["source_unix_ns"])//1_000_000_000
            bucket = (second//interval)*interval
            price = int(sample["price_e18"])
            if bucket not in candles:
                candles[bucket] = {"time_unix_s": str(bucket), "open_e18": str(price), "high_e18": str(price),
                                   "low_e18": str(price), "close_e18": str(price), "sample_count": "0"}
            candle = candles[bucket]
            candle["high_e18"] = str(max(int(candle["high_e18"]), price))
            candle["low_e18"] = str(min(int(candle["low_e18"]), price))
            candle["close_e18"] = str(price)
            candle["sample_count"] = str(int(candle["sample_count"])+1)
        provider.require(len(candles) <= 500, "candle_point_limit_500")
        return self.status() | {"feed_id": str(feed), "interval_s": str(interval),
                "from_unix_s": str(start), "to_unix_s": str(end), "cutoff_sequence": str(cutoff),
                "candles": list(candles.values()), "coverage": {"samples_retained": str(len(self.samples)),
                "selected_samples": str(len(rows)), "maximum_samples_retained": "2000",
                "range_may_be_partial": True, "empty_intervals": "omitted",
                "basis": "observed_pyth_price_samples", "finality": "recomputed_from_recorded_observations"}}


def make_handler(hub):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, _format, *_args):
            pass

        def send(self, code, body):
            raw = provider.canonical(body)
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Vary", "Origin")
            origin = self.headers.get("Origin")
            if origin in ORIGINS:
                self.send_header("Access-Control-Allow-Origin", origin)
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            if self.headers.get_all("Host") != [f"{HOST}:{self.server.server_port}"] or (
                    self.headers.get("Origin") is not None and self.headers.get("Origin") not in ORIGINS):
                self.send(403, {"api_version": "1", "error": "origin_or_host_rejected"})
                return
            if len(self.path) > 2048:
                self.send(414, {"api_version": "1", "error": "uri_limit"})
                return
            parsed = urlsplit(self.path)
            query = parse_qs(parsed.query, keep_blank_values=True)
            try:
                provider.require(all(len(v) == 1 for v in query.values()), "duplicate_query")
                with hub.lock:
                    if parsed.path == "/v1/pyth/status":
                        provider.require(not query, "unexpected_query")
                        body = hub.status()
                    elif parsed.path == "/v1/pyth/markets":
                        provider.require(not query, "unexpected_query")
                        body = hub.markets()
                    elif parsed.path == "/v1/pyth/prices":
                        provider.require(set(query) == {"ids"}, "ids_required")
                        ids = [int(s) for s in query["ids"][0].split(",")]
                        body = hub.prices(ids)
                    elif parsed.path == "/v1/pyth/candles":
                        provider.require(set(query) == {"feed_id", "interval_s", "from_s", "to_s"}, "candle_query_required")
                        body = hub.candles(*(int(query[k][0]) for k in ["feed_id", "interval_s", "from_s", "to_s"]))
                    else:
                        self.send(404, {"api_version": "1", "error": "route_missing"})
                        return
                self.send(200, body)
            except (ValueError, OSError) as error:
                state = hub.state()
                code = 503 if state != "ready" else 400
                # The provider module's exception text never includes headers or credentials.
                self.send(code, hub.status() | {"error": str(error)})

        def do_POST(self):
            self.send(405, {"api_version": "1", "error": "method_not_allowed"})

    return Handler


def main():
    output = Path(__file__).resolve().parents[1]/".local/pyth-sidecar/captures"
    hub = Hub(output)
    server = ThreadingHTTPServer((HOST, PORT), make_handler(hub))
    print(json.dumps({"address": f"http://{HOST}:{PORT}", "state": hub.state(),
                      "source": "pyth_price_feeds", "canonical_trading_supported": False}), flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
