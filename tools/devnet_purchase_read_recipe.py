#!/usr/bin/env python3
"""Print the review-only fixed-provider purchase RPC recipe. No RPC executor."""
from devnet_run_dry_run import (
    DESCRIPTOR_SHA, OPERATORS, OWNER, SDK, canonical, deployment, load, pda,
    pubkey, require, sha,
)

TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
ATA = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"
RENT = "SysvarRent111111111111111111111111111111111"


def recipe():
    raw, d = load(SDK / "compatibility/p30-descriptor.json", 65536)
    require(sha(raw) == DESCRIPTOR_SHA, "descriptor hash drift")
    a, programs = deployment(OWNER, 0, d)
    mint = d["usdcMint"]

    def ata(owner):
        return pda(ATA, pubkey(owner), pubkey(TOKEN), pubkey(mint))

    # Keep this order for deterministic response role mapping.
    accounts = [programs[0], programs[2], programs[1], programs[3], a["config"],
                a["ruleset"], a["registry"], a["vault"], mint, d["usdcPool"],
                a["wallet"], OWNER, ata(OWNER), ata(d["vaultSl8Wallet"]), ata(d["feeWallet"]),
                "$TRADING_PDA", "$TRADER_STATE_PDA", RENT, a["market"], a["clock"]]
    require(len(accounts) == len(set(accounts)) == 20, "account role count")
    slots = []
    sol, onf = OPERATORS

    def add(label, operator, method, params, cap=16384, condition=None):
        slot = {"id": f"setl8-owner-purchase-read-v1:{len(slots) + 1:02d}:{label}",
                "operator": operator, "method": method, "params": params, "max_response_bytes": cap}
        if condition:
            slot["condition"] = condition
        slots.append(slot)

    finalized = {"commitment": "finalized", "encoding": "base64"}
    confirmed = {"commitment": "confirmed", "minContextSlot": "$DECISION_SLOT"}
    for operator in OPERATORS:
        add("genesis", operator, "getGenesisHash", [])
    for operator in OPERATORS:
        add("counter", operator, "getMultipleAccounts", [[a["wallet"]], finalized | {"minContextSlot": 0}])
    for operator in OPERATORS:
        add("dependencies", operator, "getMultipleAccounts", [accounts, finalized | {"minContextSlot": "$COUNTER_SLOT"}],
            cap=6291456)
    add("blockhash", sol, "getLatestBlockhash", [confirmed])
    add("blockhash", onf, "isBlockhashValid", ["$ORIGINAL_BLOCKHASH", confirmed])
    for operator in OPERATORS:
        add("height", operator, "getBlockHeight", [{"commitment": "confirmed"}])
    for operator in OPERATORS:
        add("message-fee", operator, "getFeeForMessage", ["$EXACT_UNSIGNED_MESSAGE_BASE64", confirmed])
        for size in (56, 207, 115):
            add(f"rent-{size}", operator, "getMinimumBalanceForRentExemption",
                [size, {"commitment": "finalized"}], condition="paired_wallet_profile_absent" if size == 56 else None)
    caps = {operator: sum(slot["operator"] == operator for slot in slots) for operator in OPERATORS}
    require(len(slots) == 18 and set(caps.values()) == {9}, "fixed provider caps")
    return {
        "format": "setl8-owner-prepurchase-read-review-v1", "authorized": False, "network_calls": 0,
        "endpoints": OPERATORS, "max_calls": len(slots), "max_calls_per_operator": caps,
        "max_elapsed_ms": 60000, "max_request_elapsed_ms": 5000, "minimum_global_start_spacing_ms": 1000,
        "parallel_calls": False, "max_attempts_per_slot": 1, "retry_on_denial": False,
        "failover": False, "redirects": False, "stop_on_first_failure": True,
        "owner": OWNER, "tier_index": "0", "size_micro": "2500000000", "mint": mint,
        "genesis": d["genesisHash"], "counter_zero_preview": {
            "trading": a["trading"], "trader_state": a["trader_state"]},
        "late_bindings": {
            "$COUNTER_SLOT": "integer max of two matched finalized wallet-profile context slots",
            "$TRADING_PDA": "SDK trading PDA from exact counter decoded from matched profile or zero if both null",
            "$TRADER_STATE_PDA": "SDK vault trader-state PDA from the same wallet and counter",
            "$DECISION_SLOT": "integer max of two matched dependency context slots",
            "$ORIGINAL_BLOCKHASH": "exact confirmed blockhash returned by the sole primary blockhash request",
            "$EXACT_UNSIGNED_MESSAGE_BASE64": "exact SDK-compiled tier-0 legacy message for this owner and original blockhash",
        },
        "slots": slots,
    }


if __name__ == "__main__":
    print(canonical(recipe()).decode())
