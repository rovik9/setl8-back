"""Exercises the external driver's real verifier loader without starting the runner."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

import devnet_verifier_driver as driver


class ConfigContract(unittest.TestCase):
    def test_exact_raw_loads_and_expanded_tampered_or_wrong_pin_fail(self):
        # Import after the external source and both frozen inventories were verified.
        driver.source_guard()
        # the driver puts the verifier on the import path only in its main(); the test does the same
        if str(driver.VERIFIER) not in sys.path:
            sys.path.insert(0, str(driver.VERIFIER))
        from verifier.btc_burst import configuration
        from verifier.config import DEFAULTS, identity
        from verifier.util import canonical

        expected = configuration(driver.VERIFIER / "data/devnet-btc-on-demand-v1")
        raw = {key: expected[key] for key in DEFAULTS}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "reviewed.json"
            path.write_bytes(canonical(raw))
            self.assertEqual(driver.reviewed_config(path, identity(expected), driver.sha(path.read_bytes())), expected)
            with self.assertRaisesRegex(RuntimeError, "fixed operational config"):
                driver.reviewed_config(path, "0" * 64, driver.sha(path.read_bytes()))
            with self.assertRaisesRegex(RuntimeError, "file hash mismatch"):
                driver.reviewed_config(path, identity(expected), "0" * 64)
            path.write_bytes(canonical(expected))
            with self.assertRaisesRegex(ValueError, "unknown configuration field"):
                driver.reviewed_config(path, identity(expected), driver.sha(path.read_bytes()))
            path.write_text(json.dumps(raw | {"max_attempts": 2}))
            with self.assertRaisesRegex(RuntimeError, "fixed operational config"):
                driver.reviewed_config(path, identity(expected), driver.sha(path.read_bytes()))


if __name__ == "__main__":
    unittest.main()
