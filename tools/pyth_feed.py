#!/usr/bin/env python3
"""Bounded official Pyth REST adapter. Exact integers, raw evidence, server-only key."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import time
import urllib.error
import urllib.request

SYMBOLS = "https://pyth.dourolabs.app/v1/symbols"
LATEST = "https://pyth-lazer.dourolabs.app/v1/latest_price"
CHANNEL = "fixed_rate@1000ms"
MAX_BODY = 8 * 1024 * 1024
MAX_FEEDS = 22


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def digest(body):
    return hashlib.sha256(body).hexdigest()


def strict_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate provider JSON field")
    return result


def parsed(body):
    require(len(body) <= MAX_BODY, "provider body limit")
    def reject_float(_text):
        raise ValueError("floating provider value")
    return json.loads(body, object_pairs_hook=strict_object, parse_float=reject_float)


def integer(value, signed=False):
    require(isinstance(value, str) and len(value) <= 40
            and re.fullmatch(r"-?(0|[1-9][0-9]*)" if signed else r"0|[1-9][0-9]*", value),
            "exact decimal integer required")
    return int(value)


def catalog(body):
    rows = parsed(body)
    require(isinstance(rows, list) and len(rows) <= 10000, "catalog bound")
    result = {}
    for row in rows:
        ident = row.get("pyth_lazer_id")
        require(type(ident) is int and 0 < ident <= 2**32-1 and ident not in result, "unique numeric feed identity")
        symbol = row.get("symbol")
        require(isinstance(symbol, str) and 1 <= len(symbol) <= 160, "catalog symbol")
        require(type(row.get("exponent")) is int and -38 <= row["exponent"] <= 18, "catalog exponent")
        result[ident] = {
            "feed_id": str(ident), "symbol": symbol, "name": row.get("name"),
            "asset_type": row.get("asset_type"), "quote_currency": row.get("quote_currency"),
            "exponent": str(row["exponent"]), "state": row.get("state"),
            "minimum_channel": row.get("min_channel"), "catalog_sha256": digest(body),
        }
    return result


def e18(mantissa, exponent):
    """Representable e18 only, with no rounding or floating point."""
    value = integer(mantissa, signed=True)
    require(value > 0 and type(exponent) is int and -38 <= exponent <= 18, "positive bounded price")
    shift = exponent + 18
    if shift >= 0:
        scaled = value * 10**shift
    else:
        divisor = 10**(-shift)
        require(value % divisor == 0, "price is not exactly representable at e18")
        scaled = value // divisor
    require(0 < scaled <= 2**127-1, "price exceeds accepted integer scale")
    return str(scaled)


def normalize(body, selected, received_ns, metadata):
    require(1 <= len(selected) <= MAX_FEEDS and len(set(selected)) == len(selected), "selected feed bound")
    receive = integer(received_ns)
    require(0 < receive <= 2**64-1, "receive timestamp range")
    require(len(body) <= 1024 * 1024, "latest response limit")
    value = parsed(body)
    update = value.get("parsed")
    require(isinstance(update, dict), "parsed price update missing")
    batch_us = integer(update.get("timestampUs"))
    rows = update.get("priceFeeds")
    require(isinstance(rows, list) and len(rows) == len(selected), "exact requested feed coverage")
    seen = set()
    samples = []
    for row in rows:
        ident = row.get("priceFeedId")
        require(type(ident) is int and ident in selected and ident not in seen and ident in metadata,
                "unexpected/duplicate/unmapped price feed")
        seen.add(ident)
        exponent = row.get("exponent")
        require(str(exponent) == metadata[ident]["exponent"], "catalog exponent disagreement")
        source_us = row.get("feedUpdateTimestamp", batch_us)
        require(type(source_us) is int and source_us > 0 and source_us <= batch_us, "feed timestamp")
        source_ns = source_us * 1000
        require(source_ns <= 2**64-1 and source_ns <= receive, "future or overflowing provider timestamp")
        confidence = row.get("confidence")
        require(confidence is None or (type(confidence) is int and confidence >= 0), "exact confidence")
        samples.append(metadata[ident] | {
            "provider": "pyth_price_feeds", "channel": CHANNEL, "price_integer": row["price"],
            "price_exponent": str(exponent), "price_e18": e18(row["price"], exponent),
            "provider_timestamp_us": str(source_us), "batch_timestamp_us": str(batch_us),
            "timestamp_basis": "feed_update_microseconds" if "feedUpdateTimestamp" in row else "batch_update_microseconds",
            "received_unix_ns": received_ns, "source_unix_ns": str(source_ns),
            "confidence_integer": None if confidence is None else str(confidence),
            "market_session": row.get("marketSession"), "raw_sha256": digest(body),
            "canonical_admission": "blocked_pyth_source_unsupported",
        })
    return {"api_version": "1", "pyth_version": "1", "source": "pyth_price_feeds",
            "execution_mode": "market_data_only", "samples": sorted(samples, key=lambda row: int(row["feed_id"])),
            "raw_sha256": digest(body), "historical_backfill": False,
            "chart_basis": "recorded_price_samples", "canonical_trading_supported": False}


def config_status():
    return {"provider": "pyth_price_feeds", "configured": bool(os.environ.get("PYTH_API_KEY")),
            "required_environment": "PYTH_API_KEY", "key_exposed": False, "endpoint": LATEST,
            "public_hermes": "held_after_reported_http_403", "canonical_trading_supported": False}


def fetch(method, url, payload=None):
    token = os.environ.get("PYTH_API_KEY")
    require(bool(token) or (method == "GET" and url == SYMBOLS), "PYTH_API_KEY missing; no provider request sent")
    headers = {"Accept": "application/json", "Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    request = urllib.request.Request(url, data=None if payload is None else canonical(payload), headers=headers, method=method)
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, response_headers, newurl):
            return None
    started = str(time.time_ns())
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=5) as response:
            cap = MAX_BODY if url == SYMBOLS else 1024 * 1024
            body = response.read(cap+1)
            require(len(body) <= cap, "provider body limit")
            return body, {"provider": "pyth_price_feeds", "endpoint": url, "method": method,
                          "started_unix_ns": started, "received_unix_ns": str(time.time_ns()),
                          "http_status": response.status, "raw_sha256": digest(body)}
    except urllib.error.HTTPError as error:
        # Never retry, rotate endpoints, expose authorization headers or format the request.
        raise ValueError(f"Pyth HTTP {error.code}; acquisition stopped, no retry. Retry-After={error.headers.get('Retry-After', 'absent')}") from None


def latest_request(ids):
    require(1 <= len(ids) <= MAX_FEEDS and len(set(ids)) == len(ids)
            and all(type(i) is int and 0 < i <= 2**32-1 for i in ids), "feed request bound")
    return {"channel": CHANNEL, "formats": [], "properties": ["price", "exponent", "confidence", "feedUpdateTimestamp", "marketSession"],
            "priceFeedIds": ids, "parsed": True}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("command", choices=["status", "catalog", "latest"])
    p.add_argument("--ids", help="up to22 exact numeric IDs from the captured official catalog")
    p.add_argument("--catalog-file", type=Path)
    p.add_argument("--output-dir", type=Path)
    a = p.parse_args()
    if a.command == "status":
        print(json.dumps(config_status()))
        return
    require(a.output_dir is not None and not a.output_dir.exists(), "new explicit evidence directory required")
    metadata = None
    ids = None
    if a.command == "latest":
        require(a.ids is not None and a.catalog_file is not None, "latest needs catalog evidence and exact feed IDs")
        ids = [int(s) for s in a.ids.split(",")]
        metadata = catalog(a.catalog_file.read_bytes())
        require(all(i in metadata for i in ids), "feed absent from captured official catalog")
    body, capture = fetch("GET", SYMBOLS) if a.command == "catalog" else fetch("POST", LATEST, latest_request(ids))
    result = {"markets": list(catalog(body).values())} if a.command == "catalog" else normalize(body, ids, capture["received_unix_ns"], metadata)
    a.output_dir.mkdir(parents=True)
    (a.output_dir/"response.json").write_bytes(body)
    (a.output_dir/"capture.json").write_bytes(canonical(capture)+b"\n")
    (a.output_dir/"normalized.json").write_bytes(canonical(result)+b"\n")
    print(json.dumps({"output_directory": str(a.output_dir), "raw_sha256": digest(body), "canonical_trading_supported": False}))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        print(json.dumps({"status": "blocked", "reason": str(error), "canonical_trading_supported": False}), file=sys.stderr)
        sys.exit(2)
