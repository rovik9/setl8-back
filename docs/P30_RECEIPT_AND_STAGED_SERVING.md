# P30 historical receipt and staged serving checkpoint

This checkpoint completes the four approved remaining history reads, implements an offline historical-origin observer/matcher and makes an isolated disabled producer/configuration concrete. No listener or database was created, no gateway capability was enabled and no account ownership was written. Prior [acquisition checkpoint](P30_ACQUISITION.md) and [evidence](p30-acquisition-evidence.json) remain unchanged, including their historical blocked result. Current validation/artifact hashes are separate in [p30-receipt-and-staged-serving-evidence.json](p30-receipt-and-staged-serving-evidence.json).

## One reviewed continuation, no repeated acquisition

Origin authorized exactly one clearance of the known client parser block after reviewing the corrected exact-decimal display parser. `tools/p30_complete_history.py` requires the exact original control SHA `5952a91c404b1ad56473f48c94fb76a73262b7f8531a0539231433b0c98d8add`, exact corrected acquisition source SHA `e7f177802e1f7ad8b50e898edcd7a1409f4d44b34c430654e98d9f80f82fc1cb`, exact saved transaction response hash and verified original capture manifest. It refuses changed state, another block, in-flight work or an already consumed clearance. Preflight adversarial state checks passed without mutation/network.

The previous control state, review/source/raw hashes and clearance are immutable evidence; `control/history-clearance-v1.json` consumes the authorization before clearing that single reason. It is not a generic reset. This approved continuation supersedes the earlier checkpoint's statement that the control block was still present, without rewriting that historical checkpoint. The previous failed run/result/source remain intact.

Actual continuation: `.local/p30-acquisition/history-1793503962183467000`, **1 November 2026 03:32:43–03:32:52 UTC**, exactly **4 reads**, **15,488 raw response bytes**, all HTTP200, no redirect/truncation/retry:

1. Solana `getSignaturesForAddress` for the existing public A1 account, limit20.
2. OnFinality `getSignatureStatuses` for the same existing open-account signature, history search enabled.
3. OnFinality `getTransaction`, finalized, JSON, max version0.
4. OnFinality `getSignaturesForAddress` for A1, limit20.

Both operators returned the same 18-entry `(signature, slot, error)` set and a present successful finalized existing transaction. This is bounded availability evidence, not proof of complete history. None of the first eight requests was repeated. Combined acquisition is **12 reads / 3,766,687 raw response bytes**. No further RPC work occurred; no automatic next job is scheduled.

## Offline receipt observer

Implementation: `tools/p30-snapshot-adapter/src/receipt.rs`, bounded CLI `p30-receipt-observer`, manifest-verifying replay/validation driver `tools/p30_receipt_validate.py`. Inputs come from the two immutable capture jobs. The driver verifies each capture manifest and raw hash, retains exact atom strings, and removes only optional UI display fields from the integer decision projection. Actual raw bytes remain untouched. The helper rejects duplicate JSON fields, floating-point projections, oversized input and unsupported shapes. It is an offline supplied-evidence component; raw capture binding and endpoint identity must be established by the manifest-verifying driver, not caller labels or claimed hashes. It is not exposed as a gateway API.

The official Solana `Message`/`Transaction` types reconstruct and sanitize the exact legacy message and signed transaction. All required Ed25519 signatures are verified with the official transaction verifier; serialization and packet bounds use the official serializer. The signed open_account data, every account address and writable/signer flag must match the immutable P30 SDK instruction. No signing method or key material is used.

For each source, the observer requires a successful finalized status for the exact signature and transaction slot; it checks the recorded program image/ProgramData/upgrade tuple against the immutable P30 profile, with upgrade slot no later than the transaction and program observation context no earlier than it. Both integer decision projections must match. The current program evidence is an RPC report of the latest upgrade tuple, not a cryptographic history proof.

The runtime invoke/success trace is checked against inner instruction ordering and stack heights. Exactly one Opened CPI must come from the lev program's self-CPI under the signed open-account call, with the canonical event authority. The accepted SDK receipt reader correlates account, trader, challenge, tier, phase, ruleset, size and **canonical account journal genesis**. That journal genesis is derived with the accepted SDK journal function and is kept distinct from the network genesis hash.

Official classic SPL `TransferChecked` decoding checks the trader source, mint, authority, destinations, decimals and expected lev/vault CPI parent. Exact pre/post atom balances, token owners/mint/program and all three transfer amounts must reconcile: trader debit equals fee plus pool and platform credits, with checked integer sums. No current quote price is substituted for transaction deltas.

**Trust boundary:** signatures cryptographically authenticate the exact message. Execution success/finality, CPI trace and token-balance metadata depend on matching reports from two named RPC operators. They are not signed execution proofs and the operators' infrastructure independence is unproven. Output explicitly says `metadata_cryptographic_proof:false`, with raw hashes and that basis. Local hashes audit recorded evidence; they do not turn arbitrary supplied JSON into authenticated endpoint responses.

Supported receipt slice is intentionally narrow: one legacy open_account top-level instruction, one Opened event, the bounded canonical SPL transfer path and complete needed metadata. Versioned/address-table transactions, compute-budget/multiple-top-level-instruction plans, unsupported token paths, truncated logs or incomplete balances remain unknown/refused. The standard SDK's budgeted purchase plan is therefore **not yet admitted by this observer**. That limitation must be resolved before any wallet-request path relies on it.

## Actual historical result

The existing public rehearsal signature `5FntrpmrjQD3KKrcm8Y9d46ciYzHgjDSph8Gw4bJeGWAS3dgX971B9W2UqwFEm7xfQ7yCkwKxzDzYNM6UJD4zeiv` reconstructs to a **742-byte** signed transaction at slot **517131781**.

- Exact message SHA256: `c7123ca6d73b49e53f762402521722cfb065ea8def78d4f13c81a91a4c1f62b7`.
- Exact serialized transaction SHA256: `573de71f6ab483a4ccd6538159a404235f468ddf8df868a54b0f9e972825b0ba`.
- SDK-correlated origin: A1 `A3ncHBKQRrRNKVaeH9WuhMmwZ22BNoKyeCFsxK6ZwpvU`, wallet `7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF`, challenge **0**, tier0, size `2500000000` micro-USD.
- Corroborated reported test-USDC debit **`30120000` atoms**, fee **`120000`**, pool credit **`19500000`**, platform credit **`10500000`**, mint decimals6. These are historical transaction deltas, not a new charge or a payment verdict for a current quote.
- Journal genesis hex: `077fb20a839d3ca5f3df2864b360ed230f4b0a10e3a1e345bd86e689d72b4242`.

This is **historical origin-only evidence**. Challenge0 is not the previously captured next-counter1 quote. `quote_match:"not_attempted_historical_origin_only"`, `payment_match:null`, `current_owned_account_verified:false`, `ownership_sql_written:false`, `evaluator_registration:false`, `lifecycle_application:false` and `serving_capability:"disabled"` remain explicit. No current TradingAccount/TraderState pair was newly acquired. Stable `signature:account:opened-event-ordinal` deduplication keys are produced for future durable uniqueness; no delivery or SQL uniqueness application is claimed here.

## Concrete disabled serving profile and frontend boundary

`config/p30-isolated-serving.staged.json` is a new file. `DisabledProducer::new` validates it and provides only disabled candidate production and a startup contract. `admit_quote()` and `apply_receipt()` always refuse. `p30-staged-profile` reads the bounded configuration and prints the review contract; it has no socket/database opening code. Existing gateway factories and purchase routes are unchanged and remain disabled. The current gateway does not yet accept this new audience or construct a real P30 capability.

| Proposed identity | Exact staged value |
| --- | --- |
| Gateway/listen/audience | `127.0.0.1:8791` / `http://127.0.0.1:8791` |
| Browser Origin | `http://127.0.0.1:5174`, proposed, requires Origin/frontend coordination |
| Dedicated store | `postgresql://127.0.0.1:55452/setl8_p30_isolated` |
| Required store marker | `p30-isolated-v1` |
| Login/session cookies | `setl8_p30_login` / `setl8_p30_session` |
| Required schema | 13, only in the future new store |
| Activation | `disabled`; enabling the config is refused |

Read-only port inventory found no listener on8791 or55452; neither is reserved. Port5174/frontend work was not started or changed. Source8788 and prototype8790 identities, cookies and databases are not reused. Candidate inputs require `unadmitted_rpc` and the two exact named labels, but labels do not grant trust or quote admission. A synthetic-fixture test proves changing labels/purpose still yields only disabled output. No freshness window was invented.

Frontend handoff is **additive offline types only**: [p30-receipt-observation-v1.d.ts](../contracts/p30-receipt-observation-v1.d.ts), alongside the existing [p30-snapshot-v1.d.ts](../contracts/p30-snapshot-v1.d.ts). There is no new HTTP route or active base URL to integrate yet. The frozen purchase draft/types are unchanged. Future frontend integration must coordinate the exact allowed Origin and distinct cookie/audience configuration before a staged profile is wired into the gateway; observing this JSON must never add a purchased account or indicate payment success by itself.

## Validation, dependencies and preservation

The saved actual-RPC replay passes and repeats deterministically. **20 adversarial cases** refuse altered expected or actual signatures, message/blockhash, wallet/program, CPI depth/authority, missing Opened, failed transaction, token deltas, missing history, non-finalized status, wrong image/upgrade, substituting nextcounter1, wrong genesis/mint, truncated logs, duplicate token balance, oversized input and duplicate JSON fields. Mutated cases are test fixtures; their outputs are not actual chain evidence.

Two disabled-profile unit groups and eight focused snapshot/candidate tests pass. Scoped all-target Clippy with warnings denied, locked offline builds, strict additive TypeScript, formatting, whitespace and AST graph update pass. Accepted foundation and SDK full campaigns were not rerun.

The new official dependency graph is isolated in the tool workspace/lockfile. Missing registry archives initially blocked offline builds; Origin clarified that exact locked public build-package provisioning was authorized. One normal `cargo fetch --locked` fetched eight packages: pbkdf2 0.11.0, solana-signer 2.2.1, solana-transaction 2.2.3, solana-keypair 2.2.3, solana-seed-phrase 2.2.1, solana-signature 2.3.0, zerocopy-derive 0.8.63 and serde-big-array 0.5.1. Cargo's registry/checksum validation was retained; no ad hoc source-tree or wire-encoding substitute was used. The lock inventory includes source/checksum per package. Normal active `cargo tree -i solana-keypair` reports no active dependency path. No key generation, key file read, signing or submission is invoked. All subsequent builds/tests were locked/offline in `.local/purchase-foundation/target`.

Acquisition executables were copied to `.local/purchase-foundation/acquisition-build-preserved/` before the independent reader build. Previously accepted reports/manifests and raw evidence remain intact; current tool source/lock/build hashes are in this checkpoint's separate evidence. Original dev.4 SDK, vendor content, original SDK/runtime pins and root lockfile stay unchanged.

Final read-only preservation again verifies **10,899 source** and **429 prototype** existing immutable rows; both original lineage UUIDs/revisions (8805/416, floor0), migration12 and zero purchase tables remain. Original PostgreSQL94665/gateway50081 and prototype PostgreSQL58162/gateway59588 stay running with their original start times. No new service remains running. The historical unattributed root on-disk executable exception stays explicitly recorded at SHA `2f0bb5913979bcc0b277e680a9355ead2f3b6f8ad1714a8fda76fc1848f64147`; no restoration, attribution, restart or loaded-byte hash is asserted.

## Remaining activation gates

Origin must review this receipt scope, trust distinction and staged configuration. Before any serving activation: support/review the actual budgeted transaction forms, acquire/corroborate current owned-account pairs where needed, implement durable receipt/ownership processing with provenance/deduplication, wire the new profile to the existing session/Host/Origin/CSRF/rate bounds, establish an explicit quote freshness/revalidation policy, inspect unused ports and install schema13 only in a new marked store. Current snapshots are historical; USDT still lacks required trader/fee token accounts. No generic clearance, repeated acquisition or automatic deployment follows this report.

Live market admission remains disabled, production reorder policy unset, lifecycle operator-only, historical configuration barriers blocked. No pending runtime API workaround, partial TP workaround, reset/scale/payout/Live behavior, independent verdict, other-repository edit, commit, push, deployment or transaction submission occurred.
