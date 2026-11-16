import json
import os
import unittest
from unittest.mock import patch

from pyth_feed import catalog, canonical, config_status, e18, fetch, normalize


class PythAdapter(unittest.TestCase):
    def setUp(self):
        # Deliberate offline fixtures. Numeric IDs and values are not a live catalog claim.
        self.body = canonical([{"pyth_lazer_id": 9001, "symbol": "Crypto.FIXTURE/USD",
                                "name": "FIXTURE/USD", "exponent": -8, "asset_type": "crypto",
                                "quote_currency": "USD", "state": "stable", "min_channel": "fixed_rate@1000ms"}])
        self.meta = catalog(self.body)
        self.response = {"parsed": {"timestampUs": "1800000000000000", "priceFeeds": [
            {"priceFeedId": 9001, "price": "9007199254740993", "exponent": -8,
             "confidence": 1, "feedUpdateTimestamp": 1799999999999999, "marketSession": "regular"}]}}

    def test_exact_large_integer_and_provider_time(self):
        result = normalize(canonical(self.response), [9001], "1800000000000000000", self.meta)
        sample = result["samples"][0]
        self.assertEqual(sample["price_e18"], "90071992547409930000000000")
        self.assertEqual(sample["source_unix_ns"], "1799999999999999000")
        self.assertEqual(sample["timestamp_basis"], "feed_update_microseconds")
        self.assertFalse(result["canonical_trading_supported"])

    def test_nonrepresentable_price_and_overflow_rejected(self):
        self.assertEqual(e18("100", -20), "1")
        for mantissa, exponent in [("101", -20), ("0", -8), ("1.0", -8), ("1", 19), ("9"*39, 18)]:
            with self.subTest(mantissa=mantissa), self.assertRaises(ValueError):
                e18(mantissa, exponent)

    def test_duplicate_unmapped_missing_or_future_rejected(self):
        with self.assertRaises(ValueError):
            normalize(canonical(self.response), [9002], "1800000000000000000", self.meta)
        self.response["parsed"]["priceFeeds"].append(self.response["parsed"]["priceFeeds"][0])
        with self.assertRaises(ValueError):
            normalize(canonical(self.response), [9001], "1800000000000000000", self.meta)
        with self.assertRaises(ValueError):
            normalize(b'{"parsed":{"timestampUs":"1","priceFeeds":[]}}', [9001], "2000", self.meta)

    def test_missing_key_sends_no_request(self):
        with patch.dict(os.environ, {}, clear=True), patch("urllib.request.build_opener") as network:
            self.assertFalse(config_status()["configured"])
            with self.assertRaisesRegex(ValueError, "PYTH_API_KEY missing"):
                fetch("POST", "https://pyth-lazer.dourolabs.app/v1/latest_price", {})
            network.assert_not_called()

    def test_duplicate_catalog_and_float_rejected(self):
        with self.assertRaises(ValueError):
            catalog(self.body[:-1] + b"," + self.body[1:])
        with self.assertRaises(ValueError):
            catalog(b'[{"pyth_lazer_id":9001,"symbol":"X","exponent":-8.0}]')


if __name__ == "__main__":
    unittest.main()
