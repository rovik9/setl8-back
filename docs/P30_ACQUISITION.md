# P30 bounded read-only acquisition

This is an isolated observer and offline consumer checkpoint. It does not activate a serving gateway or authoritative quote, authenticate a receipt, sign/submit a transaction, fund an account, create token accounts or apply evaluator/lifecycle inputs. Origin accepted the preceding [offline adapter checkpoint](P30_SNAPSHOT_ADAPTER.md), then approved the narrow observer baseline in `/Users/rovik/Documents/ChatGPT/Setl8/coordination/P30_RPC_POLICY_PROPOSAL.md`. Actual evidence and current artifact hashes are separately recorded in [p30-acquisition-evidence.json](p30-acquisition-evidence.json).

## Implemented acquisition profile

`python3 tools/p30_acquire.py` has no caller endpoint, wallet, signature, method or output-path arguments. Its exact allowlist is Solana public devnet `https://api.devnet.solana.com/` and OnFinality public devnet `https://solana-devnet.api.onfinality.io/public`. These are separately named operators; matching bytes do not prove disjoint infrastructure, consensus independence or protection against collusion. Normal system TLS validation is required, environment proxies are not used, credentials are absent, and redirects are never followed. The earlier refused dRPC endpoint is absent.

The reusable observation transport's normal TLS/no-redirect/raw-capture principles were retained. Its existing generic 8 MiB transport bound and market backoff do not establish the P30 trust profile or shared restart cooldowns. This standalone standard-library worker adds method-specific caps, strict JSON, an exclusive process lock and durable control state without involving an existing indexer CLI or database. No dependency versions in the original gateway/runtime workspace changed. The existing adapter's separate workspace adds exact official `solana-loader-v3-interface=3.0.0` (serde) and `bincode=1.3.3`; the root lockfile/pins and all canonical source stay unchanged.

| Bound | Value |
| --- | --- |
| Calls per explicit job | At most 12; no retry loop |
| Concurrency | One job and one request globally, stricter than one per operator |
| Operator pacing | At most one request/second, with at least one second after each response |
| Request size | 8 KiB |
| Account/image response | 4 MiB, at most 20 accounts |
| Transaction response | 256 KiB |
| Other response | 64 KiB |
| Raw response budget | 12 MiB per job; checks reserve the next response cap |
| Request lifetime | Parent-enforced 15 seconds including DNS/TLS/body; only its own child worker may be terminated |
| Archive capacity | Refuse a new job when existing archive usage exceeds 256 MiB; no purge |

Oversize capture retains at most the cap plus one evidence byte and marks it truncated/unavailable. Request/response bytes, hashes, fixed endpoint identity, method/parameters, allowlisted headers, status, source context, start/receive times and errors are recorded. Only `getGenesisHash`, `getAccountInfo`, `getMultipleAccounts`, `getSignatureStatuses`, `getTransaction` and `getSignaturesForAddress` are implemented. History methods accept only the fixed existing public rehearsal signature/account. There is no generic RPC proxy or broadcast method.

`.local/p30-acquisition/control/state.json` persists per-operator pacing/cooldowns and unfinished-request state under an exclusive file lock. HTTP429 honors full integer seconds or HTTP-date Retry-After across jobs/restarts; no 300-second truncation. Invalid/missing Retry-After, HTTP403, redirects, malformed envelopes or identity disagreement block the whole profile pending review. Other transport/RPC failures stop the job and persist a 60-second cooldown. An interrupted in-flight operation also requires review. No automatic reset or endpoint rotation is provided. Operators constitute corroboration; the second is never a fallback after denial by the first.

Duplicate JSON fields, invalid IDs, unsupported encoding, malformed account/context shapes and noninteger decision fields are refused. Standard transaction `preTokenBalances`/`postTokenBalances` `uiTokenAmount.uiAmount` display decimals are the sole decimal exception: the corrected parser retains them as exact decimal objects, ignores them for atom calculations, and rejects decimals elsewhere. Integer account bytes/atoms are the purchase input; no float arithmetic or display-to-atom conversion is used.

## Coherent acquisition and immutable recovery

The fixed public rehearsal A1 wallet is `7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF`, from the owner's public `handover/devnet-demo.md`. No wallet/key file is read. Each operator first supplies current genesis and finalized wallet profile. The checked SDK reader resolves the next counter. Wallet bytes must corroborate and remain unchanged in the final response; changes fail closed, with no counter reservation.

Each operator then supplies one finalized 20-account `getMultipleAccounts` response: config, ruleset, registry, vault, wallet profile, expected next account, both mints and their trader/pool/platform/fee token dependencies, plus both executable programs and both ProgramData accounts. Thus each operator's code identity and quote dependencies share a context slot. `minContextSlot` is a floor (including the wallet pre-read), never an exact-bank pin. Relevant owner/data/executable identity bytes must agree across the two responses; context slots remain distinct. Lamports/rent metadata is preserved in raw evidence and is not substituted for token balances.

The official Solana loader state reader checks executable/owner flags, derived ProgramData PDA and root link, ProgramData state, upgrade authority/slot, exact reviewed image length/hash and any zero-only allocation padding. Unsupported loaders, nonzero extra bytes or disagreement block acquisition. The immutable descriptor is only the expected tuple. Actual image checks are distinct evidence.

Both mint-specific SDK snapshot requests are written with `evidence_purpose:"unadmitted_rpc"`, then consumed by the existing checked offline adapter. Missing dependencies remain explicit absence; RPC failure never becomes a zero account. All catalogue results remain disabled and non-authoritative. Account creation and insufficient/missing token-account handling are not implemented.

Job files are exclusively created, flushed, marked read-only and listed by SHA256 in an immutable manifest. They can be independently replayed through the SDK adapter without RPC or a database. They are local hash-audited files, not a claim of tamperproof storage. Control state is intentionally separate and mutable. There is no materialized SQL model, migration or acquisition listener. The observer and all child workers exit after the bounded job.

## Actual run: 1 November 2026, 03:26:19–03:26:35 UTC

Run directory: `.local/p30-acquisition/run-1793503578075041000`. Exactly **8 read calls**, **3,751,199 raw response bytes**, all HTTP200, no redirect, no transport truncation. No retry or further network run occurred.

- Both fresh genesis responses match the expected devnet genesis.
- Finalized batch contexts are **517359269** (Solana) and **517359279** (OnFinality). All 20 relevant dependency identities/bytes match; their slots are not relabeled as one bank.
- Lev image: `03b0333240a531af718f297d803d512efaf2cb5cd1edf21712e0734e179343ee`, 862704 bytes; ProgramData `3yb1VTr3Vnkesw1KZpv7ix74doyXEow373AxWR5inxF5`, upgrade slot517131208.
- Vault image: `ef6bbe719c466006795c43eb1cf708a9e1fec42c92b4e29e7c66a9bf61a0f15c`, 535712 bytes; ProgramData `AkTjG81Ky68b7S1EcvoC1vpBcysUAjRkzHxv8pBypRVb`, upgrade slot517131100.
- Both authorities match `GxDJcsyKDk7iS3eAhDGigsTWmuBvzY5z8WkNhVPP2a9p`; both responses have no image allocation padding.
- USDC decoded ten catalogue candidates and a disabled tier0 candidate: price `30000000`, fee `120000`, total `30120000` token atoms, decimals `6`. Wallet counter1/active_count1, source balance `99969880000`; expected next account `27Sq2SyLcKzfS6h44KFnuyrBKzbJU6PkvuguLqDYXdhp` is absent at these snapshots. This is not a reservation, readiness promise, actual charge or authoritative quote.
- USDT remains unavailable. Both responses show absent `trader_token` and `fee_token` dependencies; no account was created and no fixture filled either absence. The expected next account is also absent by design.

The original run ends **`unknown_blocked / invalid_rpc_envelope_pending_review`** at the Solana `getTransaction` response. This was an overly strict backend parser rejecting standard optional decimal UI display fields, **not a provider identity disagreement or invalid chain response**. The exact executed source is preserved at `.local/purchase-foundation/p30-acquire-executed-source.py`; its hash matches the run profile. The run manifest/result were not rewritten after correction. Its persisted review block remains in place.

The corrected parser was validated **offline only** against saved response SHA `bd145edda1d19a0dc871a23483e517a33c50bd12f891e4c7f9682027feda2bd8`. Replay establishes that Solana returned the existing rehearsal transaction at slot517131781 and a present signature status. It does not authenticate Ed25519 signatures, message contents, CPI origin, Opened events, fees or ownership. OnFinality's history methods and both bounded address-history reads were **not attempted** after the stop. History completeness remains unknown. No receipt correlation/matcher or ownership write was performed.

## Checks and preservation

- Thirteen acquisition Python test groups pass: strict JSON/IDs, exact optional display decimals, request/method/operator/cap limits, captures, per-operator spacing, persisted Retry-After/date, HTTP403/redirect global block, interruptions, errors, absence, context and typed receipt availability.
- Three official-loader/PDA tests pass, including valid synthetic images and wrong owner/executable/link/state/slot/authority/hash/padding refusal. Seven existing adapter consumer tests pass with the additive lockfile. These test fixtures remain synthetic; the actual run above is separate.
- Scoped all-target Clippy with warnings denied, locked offline executable build, formatting, diff whitespace, original SDK294-file check, runtime57-file check and additive SDK312-member check pass. AST-only graphify update completed. The accepted foundation and SDK campaigns were not rerun.
- Read-only checks preserve **10,899 source** and **429 prototype** existing immutable rows. Source lineage `0e2f496f-9d0e-42c9-b024-e38a96257b29` revision8805 and prototype lineage `ca1c84b4-d43f-40fd-b5d5-cabf01ec23bc` revision416 remain unchanged, floor0, migration12, no purchase tables. A first status query used an incorrect table name and failed read-only; the corrected query used `read_revision_clock`. No database mutation resulted.
- Source PostgreSQL94665/gateway50081 and prototype PostgreSQL58162/gateway59588 remain running. No other service was started/stopped. The previously recorded unattributed root disk executable exception remains `2f0bb5913979bcc0b277e680a9355ead2f3b6f8ad1714a8fda76fc1848f64147`; no restoration, attribution, loaded-byte hash or process restart is asserted. Root lockfile and prototype executable hashes match the accepted prior baseline.

## Exact remaining gates and next isolated serving plan

1. Origin reviews the corrected parser and saved actual evidence before any review-block clearance or further bounded read job. No automatic reread is scheduled. Remaining history availability is unknown; cached snapshots are historical evidence only.
2. Implement a separate receipt observer/matcher around the accepted SDK receipt correlation: exact transaction signature/message authentication, successful finalized execution, expected Opened CPI program/identities and corroborated owned-account snapshots. Preserve missing/pruned/history failures as unknown. Do not infer ownership from the quote, terminal lifecycle, or evaluator readiness.
3. Before any quote-serving activation, prepare a separate empty purchase store and explicit `p30-devnet-2026-10-31-v1` audience/profile, fixed numeric loopback listener, own session cookie name/signing material and schema13 installation. Proposed review addresses are `127.0.0.1:8791` gateway and `127.0.0.1:55452` dedicated PostgreSQL, subject to confirming they are unused. No ports are claimed, database created or configuration changed in this task. Existing source/prototype stores and sessions remain separate.
4. Review a concrete producer-to-foundation capability constructor that accepts only fresh reviewed acquisition records, enforces unavailable/expiry/counter revalidation, preserves raw lineage and never admits this offline candidate directly. Only then consider authenticated read catalogue/quotes. No wallet prompt/submission path becomes available by default. USDT must remain unavailable while required destinations are absent; any future creation policy is a separate decision.
5. Review serving configuration and bounded auth/read checks before activation. Runtime lifecycle remains operator-only, historical configuration application blocked, live data admission disabled and production reorder policy unset. No reset, scale, payout, partial TP workaround or independent verdict is added.

The additive frontend integration remains the offline declaration `contracts/p30-snapshot-v1.d.ts`; no new gateway route or changed frontend behavior was activated. The already accepted purchase-foundation draft stays unchanged. No other repository edits, commits, pushes, deployment, keys, signatures or transaction submissions occurred.
