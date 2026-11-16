import unittest

from devnet_purchase_read_recipe import recipe


class PurchaseReadRecipe(unittest.TestCase):
    def test_budget_and_no_execution_methods(self):
        plan = recipe()
        slots = plan["slots"]
        self.assertEqual(len({slot["id"] for slot in slots}), 18)
        self.assertEqual(plan["max_calls_per_operator"], {
            "solana_public_devnet": 9, "onfinality_public_devnet": 9,
        })
        self.assertEqual({slot["method"] for slot in slots}, {
            "getGenesisHash", "getMultipleAccounts", "getLatestBlockhash",
            "isBlockhashValid", "getBlockHeight", "getFeeForMessage",
            "getMinimumBalanceForRentExemption",
        })
        self.assertFalse(plan["authorized"])
        self.assertFalse(plan["retry_on_denial"])

    def test_dependency_roles_and_conditional_rent(self):
        slots = recipe()["slots"]
        self.assertEqual(slots[4]["params"], slots[5]["params"])
        keys = slots[4]["params"][0]
        self.assertEqual(len(set(keys)), 20)
        self.assertEqual(keys[12], "Fo6ASykY9yr5phVCFTFt3HiV79jK3g7QHBpy76z7jHCM")
        self.assertEqual(keys[15:17], ["$TRADING_PDA", "$TRADER_STATE_PDA"])
        self.assertEqual([slot["params"][0] for slot in slots if "condition" in slot], [56, 56])
        self.assertEqual(slots[7]["params"][0], "$ORIGINAL_BLOCKHASH")


if __name__ == "__main__":
    unittest.main()
