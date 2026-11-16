#!/usr/bin/env python3
"""Derive or check one run provisioning artifact. Local public files and stdout only."""
import argparse
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
SDK = ROOT / ".deps/p30-actions/7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2"
BUILD = ROOT / ".local/devnet-staged-build-20261104"
DESCRIPTOR_SHA = "077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6"
EXECUTABLE_SHA = "003baddd6ebd9ebf789594cb637950e38a954efb7ae8b0ef0ced451339a00296"
POLICY_SHA = "bc15ee26b9ff8ac83b96aaf5f8e38d2c0a64daf16ba56f0dc88956753d653c01"
CANDIDATE_SHA = "ac7067ccd66c3462456c7daaf6e357c81ef086dec9ad761fd6a564d00bec62db"
OWNER = "J95j3drvYgYNrT3cocwSoR8hWd5zsaqVr12eW7UxL7zC"
EVALUATOR = "9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7"
MARKET = "8VeHbnGd9jShAcj6MuxAWj1jrKZDKAnTTjNyU2138YNg"
FEED = "c9970690cb8f84ccf28015018833aa73ca3566177b52a85ab6f18593e45f65c8"
OPERATORS = {
    "solana_public_devnet": "https://api.devnet.solana.com/",
    "onfinality_public_devnet": "https://solana-devnet.api.onfinality.io/public",
}
ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
FINAL = {"commitment": "finalized"}
SECOND = 10**9
CAPS = {"getMultipleAccounts": 6291456, "getTransaction": 262144}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def strict_object(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate JSON field")
    return obj


def load(path, cap):
    with path.open("rb") as stream:
        data = stream.read(cap + 1)
    require(len(data) <= cap, f"oversized file {path.name}")
    return data, json.loads(data, object_pairs_hook=strict_object)


def hash_input(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)
            and value != "0" * 64, "expected nonzero SHA-256 hex")
    return value


def decimal(value, maximum):
    require(isinstance(value, str) and re.fullmatch("0|[1-9][0-9]{0,19}", value),
            "expected exact decimal string")
    number = int(value)
    require(number <= maximum, "decimal outside bound")
    return number


def b58(data):
    n = int.from_bytes(data, "big")
    out = ""
    while n:
        n, digit = divmod(n, 58)
        out = ALPHABET[digit] + out
    return "1" * (len(data) - len(data.lstrip(b"\0"))) + out


def pubkey(address):
    require(isinstance(address, str) and 32 <= len(address) <= 44, "public key length")
    n = 0
    for ch in address:
        n = n * 58 + ALPHABET.index(ch)
    data = b"\0" * (len(address) - len(address.lstrip("1"))) + n.to_bytes((n.bit_length() + 7) // 8, "big")
    require(len(data) == 32 and b58(data) == address, "canonical public key required")
    return data


def on_curve(data):
    # Solana's PDA check uses decompression, including small-order Edwards points.
    p = 2**255 - 19
    y = (int.from_bytes(data, "little") & (2**255 - 1)) % p
    d = -121665 * pow(121666, -1, p) % p
    u = (y * y - 1) % p
    v = (d * y * y + 1) % p
    return v != 0 and pow(u * v % p, (p - 1) // 2, p) in (0, 1)


def pda(program, *seeds):
    for bump in reversed(range(256)):
        digest = hashlib.sha256(b"".join((*seeds, bytes([bump]), pubkey(program), b"ProgramDerivedAddress"))).digest()
        if not on_curve(digest):
            return b58(digest)
    raise ValueError("PDA bump exhausted")


def deployment(wallet, counter, descriptor):
    lev, vault = descriptor["levProgramId"], descriptor["vaultProgramId"]
    trader = pubkey(wallet)
    challenge = counter.to_bytes(8, "little")
    loader = "BPFLoaderUpgradeab1e11111111111111111111111"
    require(pda(lev, b"market", b"\0\0") == MARKET, "BTC market derivation")
    addresses = {
        "market": MARKET, "config": descriptor["config"], "ruleset": descriptor["ruleset"],
        "trading": pda(lev, b"acct", trader, challenge), "wallet": pda(lev, b"wallet", trader),
        "registry": descriptor["registry"], "vault": descriptor["vaultState"],
        "trader_state": pda(vault, b"trader_state", pubkey(lev), trader, challenge),
        "clock": "SysvarC1ock11111111111111111111111111111111", "evaluator": EVALUATOR,
    }
    programs = [lev, pda(loader, pubkey(lev)), vault, pda(loader, pubkey(vault))]
    for address in [*programs, *addresses.values()]:
        pubkey(address)
    return addresses, programs


def slot_plan(run_id, expires, addresses, programs):
    operations = ["purchase_origin", "market_source", "whole_close_source", "post_journal:Market", "post_journal:Close"]
    jobs = {op: sha(b"setl8-devnet-job-v1\0" + bytes.fromhex(run_id) + op.encode()) for op in operations}
    slots = []

    def add(op, group, operator, role, method, params):
        sid = f"{group}:{'sol' if operator == 'solana_public_devnet' else 'onf'}:{role}"
        slots.append({"slot_id": sid, "job_id": jobs[op], "operator": operator, "method": method,
                      "params": params, "max_bytes": CAPS.get(method, 16384), "expires_unix_ns": expires})
        return sid

    def capture(op, group, publication=False):
        keys = list(addresses.values())
        if not publication:
            keys.pop()  # The evaluator payer is the last publication-only role.
        settings = FINAL | {"encoding": "base64"}
        return {operator: {
            "genesis": add(op, group, operator, "genesis", "getGenesisHash", []),
            "programs": add(op, group, operator, "programs", "getMultipleAccounts", [programs, settings]),
            "state": add(op, group, operator, "state", "getMultipleAccounts", [keys, settings]),
        } for operator in OPERATORS}

    def receipt(op, group, signature, encoding):
        return {operator: {
            "transaction": add(op, group, operator, "transaction", "getTransaction",
                               [signature, FINAL | {"encoding": encoding, "maxSupportedTransactionVersion": 0}]),
            "status": add(op, group, operator, "status", "getSignatureStatuses",
                          [[signature], {"searchTransactionHistory": True}]),
        } for operator in OPERATORS}

    origin = capture("purchase_origin", "origin")
    origin_rounds = [{"not_before_elapsed_ns": str(delay * SECOND),
                      "slots": receipt("purchase_origin", f"origin{index}", "$PURCHASE_SIGNATURE", "base64")}
                     for index, delay in enumerate((0, 15))]
    stages = {phase + suffix: capture(op, phase + suffix)
              for phase, op in [("open", "market_source"), ("close", "whole_close_source")]
              for suffix in ("", "_after")}
    publication, finality = {}, {}
    for stage, delays in [("Market", (0, 15)), ("Close", (15,))]:
        op = f"post_journal:{stage}"
        publication[stage] = []
        for index, delay in enumerate((0, 4)):
            group = f"compile-{stage}-{index}"
            publication[stage].append({
                "not_before_elapsed_ns": str(delay * SECOND),
                "snapshot_slots": capture(op, group, True),
                "blockhash_slot": add(op, group, "solana_public_devnet", "blockhash", "getLatestBlockhash", [FINAL]),
                "validation_slots": {operator: {
                    "validity": add(op, group, operator, "validity", "isBlockhashValid", ["$CHOSEN_BLOCKHASH", FINAL]),
                    "height": add(op, group, operator, "height", "getBlockHeight", [FINAL]),
                    "fee": add(op, group, operator, "fee", "getFeeForMessage", ["$COMPILED_MESSAGE_BASE64", FINAL]),
                } for operator in OPERATORS},
            })
        finality[stage] = []
        for index, delay in enumerate(delays):
            group = f"finality-{stage}-{index}"
            finality[stage].append({
                "not_before_elapsed_ns": str(delay * SECOND),
                "receipt_slots": receipt(op, group, "$PUBLICATION_SIGNATURE", "json"),
                "snapshot_slots": capture(op, group, True),
            })
    require(len(slots) == len({slot["slot_id"] for slot in slots}) == 120, "fixed slot budget/identity")
    return jobs, {"rpc_slots": slots, "origin_slots": origin, "origin_receipt_rounds": origin_rounds,
                  "stage_slots": stages, "publication_rounds": publication, "publication_finality_rounds": finality}


def derive(inputs, bootstrap=False):
    required = {"classification", "run_id", "wallet", "counter", "expected_account", "created_unix_ns",
                "expires_unix_ns", "market_quantity_max_units"}
    final = {"configuration_sha256", "configuration_review_ref", "verifier_config_sha256", "verifier_config_file_sha256",
             "verifier_acquisition_approval_ref", "verifier_driver_record_sha256",
             "signer_transport_build_sha256", "submission_grant_sha256"}
    require(set(inputs) == (required if bootstrap else required | final), "unexpected or missing provisioning inputs")
    fixture = inputs["classification"] == "offline_fixture"
    require(fixture or inputs["classification"] == "operator_review", "explicit classification required")
    require(inputs["wallet"] == OWNER or fixture, "this candidate is scoped to the reviewed owner")
    run_id = hash_input(inputs["run_id"])
    start = decimal(inputs["created_unix_ns"], 2**64 - 1)
    stop = decimal(inputs["expires_unix_ns"], 2**64 - 1)
    require(0 < stop - start <= 1800 * SECOND and start % 10**6 == stop % 10**6 == 0, "bounded exact millisecond window")
    qty = decimal(inputs["market_quantity_max_units"], 10000)
    require(200 <= qty and qty % 200 == 0, "BTC quantity cap/step")
    counter = decimal(inputs["counter"], 2**64 - 2)
    raw, descriptor = load(SDK / "compatibility/p30-descriptor.json", 65536)
    require(sha(raw) == DESCRIPTOR_SHA, "descriptor hash drift")
    addresses, programs = deployment(inputs["wallet"], counter, descriptor)
    account = addresses["trading"]
    require(account == inputs["expected_account"], "SDK review PDA mismatch")
    account_hex = pubkey(account).hex()
    executable = BUILD / ("setl8-gateway-" + EXECUTABLE_SHA)
    source_profile = {"format": "setl8-devnet-owner-source-profile-v1", "database_marker": "setl8-localhost3000-v1",
                      "backend_executable_sha256": EXECUTABLE_SHA, "backend_source_id": "setl8-back-devnet-owner-v1"}
    observation_plan = {"version": "p30-finite-read-plan-v1", "run_id": run_id, "account": account_hex,
                        "candidate_sha256": CANDIDATE_SHA, "expires_at_ms": stop // 10**6,
                        "max_calls": 60, "max_calls_per_operator": 30}
    profile_sha = sha(canonical(source_profile))
    observation_bytes = canonical(observation_plan)
    out = {"classification": inputs["classification"], "database_write": False, "network_access": False,
           "operator_review_required": True, "addresses": addresses, "program_addresses": programs,
           "signer_bootstrap": {"backend_executable": str(executable), "backend_executable_sha256": EXECUTABLE_SHA,
                                "backend_profile_sha256": profile_sha, "solana_rpc_url": OPERATORS["solana_public_devnet"],
                                "onfinality_rpc_url": OPERATORS["onfinality_public_devnet"],
                                "observation_plan_sha256": sha(observation_bytes)},
           "signer_observation_plan": observation_plan, "signer_observation_plan_utf8_hex": observation_bytes.hex()}
    if bootstrap:
        return out

    for key in final - {"configuration_review_ref", "verifier_acquisition_approval_ref"}:
        hash_input(inputs[key])
    for key in ("configuration_review_ref", "verifier_acquisition_approval_ref"):
        require(isinstance(inputs[key], str) and re.fullmatch("[!-~]{1,180}", inputs[key]), "bounded public review reference")
    jobs, plan = slot_plan(run_id, inputs["expires_unix_ns"], addresses, programs)
    context = {"format": "setl8-btc-devnet-reviewed-context-v1", "genesis_hash": descriptor["genesisHash"],
               "lev_program": descriptor["levProgramId"], "market_address": MARKET, "market_id": "0", "symbol": "BTC",
               "source": "2", "feed_id": FEED, "max_age_seconds": "15", "deployed_market_rules_checked": True,
               "actual_signed_intent_bridge_reviewed": True, "account": account,
               "account_config_sha256": inputs["configuration_sha256"], "review_evidence_ref": inputs["configuration_review_ref"]}
    source_policy = {"format": "setl8-devnet-fixed-first-run-source-policy-v1",
                     "read_operators": OPERATORS, "expected_configuration_sha256": inputs["configuration_sha256"],
                     "market": "0", "source": "2", "feed_id": FEED, "max_age_seconds": "15",
                     "verifier_phases": ["open", "close"], "production_admission": False}
    plan.update({"format": "setl8-devnet-armed-run-v1", "expires_unix_ns": inputs["expires_unix_ns"],
                 "mint": descriptor["usdcMint"], "market_nonce": "1", "close_nonce": "2",
                 "market_quantity_max_units": str(qty), "publication_max_fee_lamports": "10000",
                 "publication_max_run_fee_lamports": "20000", "publication_context_ttl_ns": str(15 * SECOND),
                 "publication_lease_ttl_ms": "120000", "signer_policy_sha256": POLICY_SHA,
                 "verifier_context": context, "verifier_context_sha256": sha(canonical(context)),
                 "submission_policy": {"operator": "solana_public_devnet", "max_attempts": "1", "encoding": "base64",
                                       "maxRetries": 0, "skipPreflight": False, "preflightCommitment": "finalized"}})
    for name, value in (("source_policy", source_policy), ("source_profile", source_profile)):
        body = canonical(value)
        plan.update({name + "_json_utf8_hex": body.hex(), name + "_sha256": sha(body)})
    for key in ("verifier_config_sha256", "verifier_config_file_sha256", "verifier_acquisition_approval_ref", "verifier_driver_record_sha256",
                "signer_transport_build_sha256", "submission_grant_sha256"):
        plan[key] = inputs[key]
    for key in ("read_driver_enabled", "verifier_acquisition_enabled", "intent_admission_enabled",
                "unsigned_publication_enabled", "finality_observation_enabled", "signer_prepare_enabled",
                "authority_release_enabled", "signer_finality_reconciliation_enabled", "transaction_submission_enabled"):
        plan[key] = not fixture
    body = canonical(plan)
    require(len(body) <= 65536, "immutable run plan byte limit")
    row = {"run_id": run_id, "singleton": True, "wallet": pubkey(inputs["wallet"]).hex(), "expected_account": account_hex,
           "expected_account_address": account, "challenge_id": str(counter), "tier_index": 0,
           "size_micro": "2500000000", "created_ns": inputs["created_unix_ns"], "expires_ns": inputs["expires_unix_ns"],
           "backend_instance": "setl8-devnet-" + run_id, "plan_bytes_hex": body.hex(), "plan_sha256": sha(body)}
    return out | {"row": row, "job_ids": jobs, "plan": plan, "maximum_read_slots": len(plan["rpc_slots"])}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", required=True, type=Path, metavar="PUBLIC_INPUTS")
    parser.add_argument("--bootstrap", action="store_true")
    parser.add_argument("--check", type=Path, metavar="EXACT_ARTIFACT")
    args = parser.parse_args()
    try:
        _, inputs = load(args.dry_run, 8192)
        output = canonical(derive(inputs, args.bootstrap)) + b"\n"
        if args.check:
            original, _ = load(args.check, 524288)
            require(original == output, "provisioning artifact byte mismatch")
            print(sha(output))
        else:
            print(output.decode(), end="")
    except (ValueError, TypeError, KeyError, OSError) as error:
        parser.exit(2, f"dry-run rejected: {error}\n")


if __name__ == "__main__":
    main()
