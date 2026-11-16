import hashlib
import json
import unittest

from devnet_run_dry_run import canonical, derive, load, ROOT


class Provisioning(unittest.TestCase):
    def setUp(self):
        _, self.inputs = load(ROOT / "fixtures/devnet-run/provisioning-input.json", 8192)
        self.artifact = derive(self.inputs)

    def test_plan_bytes_and_singleton_subject(self):
        row = self.artifact["row"]
        body = bytes.fromhex(row["plan_bytes_hex"])
        self.assertEqual(json.loads(body), self.artifact["plan"])
        self.assertEqual(body, canonical(self.artifact["plan"]))
        self.assertEqual(hashlib.sha256(body).hexdigest(), row["plan_sha256"])
        self.assertLessEqual(len(body), 65536)
        self.assertEqual(row["expected_account_address"], self.inputs["expected_account"])
        self.assertEqual(row["size_micro"], "2500000000")
        self.assertTrue(row["singleton"])
        self.assertEqual(derive(self.inputs), self.artifact)
        self.assertTrue(all(value is False for key, value in self.artifact["plan"].items() if key.endswith("_enabled")))

    def test_all_references_resolve_once_to_the_correct_job(self):
        plan = self.artifact["plan"]
        slots = {s["slot_id"]: s for s in plan["rpc_slots"]}
        self.assertEqual(len(slots), 120)
        referenced = set()

        def walk(value, job):
            if isinstance(value, dict):
                for child in value.values():
                    walk(child, job)
            elif isinstance(value, list):
                for child in value:
                    walk(child, job)
            elif value in slots:
                self.assertNotIn(value, referenced)
                self.assertEqual(slots[value]["job_id"], self.artifact["job_ids"][job])
                self.assertEqual(slots[value]["expires_unix_ns"], self.inputs["expires_unix_ns"])
                referenced.add(value)

        walk(plan["origin_slots"], "purchase_origin")
        walk(plan["origin_receipt_rounds"], "purchase_origin")
        for phase, group in plan["stage_slots"].items():
            walk(group, "market_source" if phase.startswith("open") else "whole_close_source")
        for stage in ("Market", "Close"):
            for field in ("publication_rounds", "publication_finality_rounds"):
                walk(plan[field][stage], "post_journal:" + stage)
        self.assertEqual(referenced, slots.keys())

    def test_original_signature_and_exact_compile_templates(self):
        slots = self.artifact["plan"]["rpc_slots"]
        transactions = [s["params"] for s in slots if s["method"] == "getTransaction"]
        self.assertEqual(len(transactions), 10)
        for signature, options in transactions:
            self.assertEqual(options["commitment"], "finalized")
            self.assertEqual(options["encoding"], {"$PURCHASE_SIGNATURE": "base64", "$PUBLICATION_SIGNATURE": "json"}[signature])
        for slot in slots:
            if slot["method"] == "isBlockhashValid":
                self.assertEqual(slot["params"][0], "$CHOSEN_BLOCKHASH")
            if slot["method"] == "getFeeForMessage":
                self.assertEqual(slot["params"][0], "$COMPILED_MESSAGE_BASE64")
        self.assertEqual(sum(s["operator"] == "solana_public_devnet" for s in slots), 62)

    def test_bootstrap_bindings_unchanged_when_plan_is_completed(self):
        _, inputs = load(ROOT / "fixtures/devnet-run/bootstrap-input.json", 8192)
        bootstrap = derive(inputs, True)
        self.assertNotIn("row", bootstrap)
        self.assertEqual(bootstrap["signer_observation_plan"]["max_calls"], 60)
        self.assertEqual(bootstrap["signer_observation_plan"]["max_calls_per_operator"], 30)
        self.assertEqual(bootstrap["signer_bootstrap"], self.artifact["signer_bootstrap"])
        self.assertEqual(bootstrap["signer_observation_plan_utf8_hex"], self.artifact["signer_observation_plan_utf8_hex"])
        self.assertEqual(bootstrap["signer_bootstrap"]["backend_profile_sha256"], self.artifact["plan"]["source_profile_sha256"])

    def test_rejects_changed_public_inputs(self):
        for key, value in {"counter": "1", "market_quantity_max_units": "9999",
                           "submission_grant_sha256": "0" * 64, "expires_unix_ns": "1800001800001000000",
                           "expected_account": "11111111111111111111111111111111",
                           "created_unix_ns": "1800000000000000001"}.items():
            with self.subTest(key=key), self.assertRaises(ValueError):
                derive(self.inputs | {key: value})


if __name__ == "__main__":
    unittest.main()
