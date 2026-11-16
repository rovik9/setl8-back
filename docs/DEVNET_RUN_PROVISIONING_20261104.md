# Immutable first-run provisioning dry run

The standalone Python tool reads public inputs and prints an exact review artifact. It has no database connection, network transport, credential handling or apply command. Its files are outside the gateway's compiled input inventory. The staged recipe is still fresh and its executable still hashes to `003baddd6ebd9ebf789594cb637950e38a954efb7ae8b0ef0ced451339a00296`.

## Reproduce the fixture

```sh
cd /Users/rovik/Documents/setl8-back
python3 tools/devnet_run_dry_run.py --dry-run fixtures/devnet-run/bootstrap-input.json --bootstrap
python3 tools/devnet_run_dry_run.py --dry-run fixtures/devnet-run/provisioning-input.json > /tmp/setl8-first-run-fixture.json
python3 tools/devnet_run_dry_run.py --dry-run fixtures/devnet-run/provisioning-input.json --check /tmp/setl8-first-run-fixture.json
```

The full fixture SHA-256 is `515db2d70fbf8aceb531f9e13063e15e39e5e9b7b1c8a06a7752d2f372839b11`. Its 60,899 immutable plan bytes hash to `076e24a5ed5e6d9ce5bfce998e22009b57903e8ce8e675b545b2cbe1e4287ed1`. All execution flags are false in the fixture. The bootstrap artifact omits the row and provides exact signer observation-plan bytes and bootstrap binding hashes before a signer transport seal is available. Both modes use the same executable and source-profile binding.

The tool derives the five operation IDs using the gateway's domain and the binary run ID. It derives owner-specific PDAs from the accepted SDK seeds and independently matches the expected reviewed PDA. It emits the singleton row, exact UTF-8 plan bytes as hex and their SHA-256, and every one-use RPC slot. The runner creates the slots from those templates as each job advances. The 120-slot ceiling includes 14 purchase-origin reads, 24 verifier-side snapshot reads performed by the backend, 52 unsigned publication reads and 30 publication finality reads. It keeps purchase and publication signatures as separate late-bound values, and compiles fees against the exact message. Signer observation has a separate 72-call limit with 36 per operator. These are proposed authorization caps encoded for review. The fixture spends none of them.

## Assemble a real review artifact

1. Run the bootstrap mode with classification `operator_review`, a new nonzero 32-byte run ID, the owner wallet, freshly verified counter and expected PDA, exact millisecond-aligned start and expiry in nanoseconds, and the reviewed Market quantity cap. The maximum encoded run window is 30 minutes. Bootstrapping emits the exact signer observation-plan bytes. Decode the hex to the original bytes before computing or installing its pin.
2. Under separate authorization, the signer owner supplies the public approval key and custody configuration hash and reviews the bootstrap pins. After the signer config is sealed, record the exact resulting backend signer transport inventory SHA-256. The previous null-pin inventory cannot serve as that input. The source-profile hash is `646e436194addcde2bc76d03218f05bf772fd6db6037b7d5c6ebc4e649d5e7fe`. It binds the reviewed backend executable and profile. It is distinct from the database marker hash.
3. Add the exact finalized configuration SHA-256 from the sealed SDK adapter's `read_configuration` result and its public review reference, the verifier's reviewed config identity and acquisition approval reference, the external verifier-driver seal and signer transport seal, and the separate bounded submission approval SHA-256. Then run the same tool without `--bootstrap` and verify its bytes with `--check`. The `operator_review` artifact describes the proposed enabled row. Its fields and supplied references are for operator review and confer no authority on their own.
4. Review the generated row and compare its subject and time window to the current wallet checkout. Installing the additive devnet extension and inserting the singleton row are separately authorized operations. The existing gateway-only rollback refuses a database with the extension installed. Reconcile that maintenance boundary before any database action.

The accepted deployment already supplies the fixed devnet genesis, LEV and vault programs and ProgramData addresses, BTC market, Clock, configured evaluator, tier size, USDC mint, source identity, exact provider URLs, and SDK and signer policy pins. For owner `J95j3drvYgYNrT3cocwSoR8hWd5zsaqVr12eW7UxL7zC`, the fixture derives `9aLv8BzUCAjYWnAav75K9aeSHnZAKKFu26VmEVyhcYxT` at counter 0. Counter 0 remains a historical assumption until current wallet-profile evidence corroborates it.

The human-only decisions are the bounded current read and purchase scope for this owner, the separate verifier acquisition and exact-packet submission permissions, the public half of the human approval key, and later the actual wallet approval and two exact detached stage approvals. The operator can generate the run ID, derive the public bindings, verify the counter and configuration under the approved read budget, and collect the custody hash and final seals from their respective owners. Do not put secret key material into the inputs.

## External verifier configuration correction

The original external driver compared raw file JSON to the expanded verifier configuration. The verifier loader rejects the expanded fields `catalog` and `normalizer_id`, so no config satisfied both checks. The corrected driver uses the same loader as the verifier runner, checks the normalized result and config identity, and checks that the bounded raw file stayed stable across validation. The valid raw file now passes. Expanded JSON, a changed attempt limit and a wrong identity are rejected in the offline test.

The new external driver seal is `c28ff182d3c4489f81964dfaeec7a4c666f4fb02cb1ad6cba0ccb0e8ce5a1e8b`. The old seal and script are preserved alongside the check logs. The reviewed raw verifier config candidate is staged in the backend evidence directory, with file SHA-256 `a73bc476416bb7e5865c24487f2dcef0504f4c11c3f21026beef67b94b87d2cf` and normalized verifier identity `55a77e94cf1219544b12a70c588aa4d847421e146fe59058496d2163f3841030`. The verifier owner still needs to review and install those exact raw bytes at its fixed config path. The backend did not install that file, issue a GO or run the verifier.

Six focused tests passed. A separate offline check matched eight state addresses and four program addresses against the pinned dev.6 SDK and web3, and matched the trader key bytes. The dry run has not been applied to a database or exercised on providers. This work did not alter the sealed compiled gateway or the serving recipe. It did not install the extension, arm a run, access keys, publish a grant, open a wallet prompt or submit a transaction.

### Verifier-owner follow-up

The verifier owner subsequently prepared its fixed raw config. The corrected backend driver accepted that file directly in a read-only offline check. Its raw file SHA-256 is `b4e4f0a97bd20b82b9791f93503a97dc367bf4ed68090f050b64c7ef91f6c2d7`. It has the same normalized identity as the staged backend candidate. The run uses the normalized identity `55a77e94cf1219544b12a70c588aa4d847421e146fe59058496d2163f3841030`. No acquisition or operational store was started.

The installed-raw binding and updated provisioning fixture are recorded in [the bounded pre-purchase recipe](DEVNET_PREPURCHASE_READ_RECIPE_20261104.md). Use the updated fixture and external driver seal for current dry runs.

### Signer read cap correction

The signer owner confirmed that its sealed transport permits at most 64 calls overall and 32 per provider. Current dry runs emit 60 overall and 30 per provider for the reviewed Market and Close sequence. The earlier 72/36 artifacts are historical. The current disabled fixture SHA-256 is `8adea1b8e4b09ce046efc8b9a84b36d074d3ba5ed3271999c8ace48e49c7161a`. The current bootstrap fixture SHA-256 is `2e26a4090b68fcffe0d06387c0937f328a4d6d7e7fabb1cd887e2f1096240079`. The separate 18-call pre-purchase read recipe and 120-slot backend run plan retain their existing bounds.

For each of Market and Close, signer `prepare` reads genesis, accounts, block height, blockhash validity, exact message fee and unsigned simulation from each provider. `release` repeats all six checks per provider on the original message. Finality reconciliation reads genesis, the original finalized transaction and the finalized account state from each provider. That is `6 + 6 + 3 = 15` per provider per stage and `60` across both stages and providers. Grant readiness uses local work and grant checks. A duplicate acknowledgment with a recorded finality proof uses the retained proof. The 60-read plan funds one complete pass, with no extra provider round. A failed or lost finality acknowledgment requires operator reconciliation. The provisioning tool leaves the separate recovery flags unset, and the current sealed signer CLI has no `reconcile-recover` command.
