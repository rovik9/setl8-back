# Purchase and ownership read contract — draft v1

**Proposal only, 2026-10-31. None of these new endpoints is implemented or activated.** Types: [purchase-draft-v1.d.ts](../contracts/purchase-draft-v1.d.ts). They deliberately do not augment the implemented `ReadRoutes`/`PostRoutes`. Existing [FRONTEND_API.md](FRONTEND_API.md) and accepted runtime/SDK pins remain authoritative for running services.

Scope: exact catalogue/quote, tracking an externally submitted trader purchase, and wallet-owned account reads independent of evaluator readiness. Performance, payout/reset actions, full outcomes, runtime adapters, automatic lifecycle and live trading are outside this milestone. This draft grants no signing/submission or deployment activation authority.

## Selected environment and prerequisites

Origin selected existing **P30 devnet rehearsal**, proposed backend deployment key `p30-devnet-rehearsal-v1` (a backend scope key, not an invented SDK profile). Read-only owner references:

- `/Users/rovik/Documents/setl8-lev-trading/handover/devnet-deployment.json` — inspected SHA-256 `ccce15b4f0d25b5e6a93c43813f0d553cae4c02ea6cd702de54c3ea5aa4ecf54`.
- `handover/devnet-deployment.md` and `handover/devnet-demo.md` in that owner repository.

Manifest: genesis `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`; lev `HmkvQfgCMnihGzdZE1FTKVacZN76JS9bfEu2QBJBAdvY`; vault `qmeDsSeK7eFSU8aNoqLFJxZstoMA3EgMrcsuMFjsF2Z`; current ruleset version 1, `NFByy5LbVEvHCuEcuC1WVpZ5ModpNQb4nEXYdNhBTmj`. These are manifest assertions until corroborated under a reviewed deployment/observation policy. They are not production identities. The demo explicitly marks finalization/payout steps as not yet performed; narrative headings/role descriptions are not completion evidence.

**Activation gates:** SDK chat's reviewed additive profile/artifact/codec compatibility, approved RPC trust policy and account-owner/PDA/binary/profile checks, isolated purchase-observation database/service configuration and migration review. A single handoff RPC does not satisfy the backend's two-source trust policy. Missing prerequisites return explicit 503 capability/trust unavailable; never serve seed prices as chain-backed quotes. Existing source/prototype DBs and 8788/8790 configurations are not repurposed by this draft. Final listener/audience/cookie namespace needs separate reviewed activation; apply the accepted exact numeric-loopback Host/Origin and namespace isolation rules.

The combined runtime export is still absent. Catalogue/ownership observation may be built independently of evaluator integration after compatible SDK review; no repin/export/runtime hosting is approved here.

## Proposed route map

All routes require the existing wallet session. Every POST additionally requires exact configured Origin, application/json and session CSRF. Quote and purchase IDs are opaque server-generated 32-byte lowercase hex; client `request_id` is independently generated 32-byte lowercase hex. Prices, slots, small discriminants, counters and Unix ns/s are **unsigned canonical decimal strings**, `0|[1-9][0-9]*`; booleans/null remain typed. Account path IDs use existing lowercase 32-byte hex, with base58 addresses also returned for wallet/explorer use.

| Method/path | Request/scope | Response |
|---|---|---|
| GET `/v1/purchase-catalog?deployment_id=…` | Explicit deployment; no arbitrary wallet/RPC/program | `PurchaseCatalog`, at most 20 tier/mint offers |
| POST `/v1/purchase-quotes` | `QuoteRequest`: deployment_id, request_id, tier_index, mint | 201 immutable `PurchaseQuote`; identical retry 200 same record |
| GET `/v1/purchase-quotes/{quote_id}` | Quote's session wallet | Original quote, including its refresh deadline |
| POST `/v1/purchases` | `PurchaseReportRequest`: deployment_id, request_id, quote_id, transaction_signature, message_sha256, expected_account | 202 durable `PurchaseAcknowledgment`; identical retry 200 same purchase ID/current state, duplicate=true |
| GET `/v1/purchases/{purchase_id}` | Session wallet + resource deployment | Fresh `PurchaseStatus` |
| GET `/v1/purchases?deployment_id=…&limit=25&cursor=…` | Wallet's tracking records, including unknown/blocked | Fixed-cutoff `FixedPage<PurchaseStatus>` |
| GET `/v1/owned-accounts?deployment_id=…&limit=25&cursor=…` | Independently observed wallet ownership | Fixed-cutoff `FixedPage<OwnedAccount>` |
| GET `/v1/owned-accounts/{account}?deployment_id=…` | Proven owner | `OwnedAccountRead`, even if evaluator absent/blocked |

`wallet` is always derived from the authenticated session. Client wallet/role fields and unknown parameters are rejected. Read-admin status confers no purchase authority or alternate-wallet scope on these self-service routes. Foreign IDs/accounts and missing IDs return the same 404. Public transaction signatures are not authentication capabilities. Session checks run on every page/read; wallet switch invalidates the client request context and prepared bytes immediately. No existing routes/schema/error behavior is changed by this separate draft.

## Catalogue and exact quote

Read sector config/current ruleset, vault registry/state, approved mint and payment accounts in bounded coherent account batches. Obtain the wallet profile/counter (or corroborated absence) for a quote. Each RPC batch has its own finalized context slot; `minContextSlot` is a lower bound, **not** a request to read a particular historical bank. Preserve both slots/raw-response hashes, compare all relevant decoded identities/account-data hashes across the two approved sources, and fail closed on disagreement or changing dependencies. Never imply an atomic snapshot across providers or reserve the wallet counter. Evidence includes owner program, PDA/role, raw account-data SHA-256 and explicit absent account evidence rather than an invented zero-filled account.

An immutable quote binds wallet, deployment/genesis/program IDs, manifest hash, reviewed SDK identity, ruleset identity/version, tier/size, mint/decimals, exact charge, payment destinations, profile/counter/expected PDA, observation context and response hashes. Server receive timestamps describe read freshness; they do not become evaluator clocks or provider chain timestamps. Catalogue and quote use deployed current ruleset/registry values, not frontend price labels or unverified local launch JSON. Validate paused/active/configuration/mint context; descriptive availability is not a promise of future instruction success.

For this six-decimal token profile, price units must be verified against SDK/contract units and mint decimals before returning a charge. Unsupported decimals/units return capability unavailable; do not rescale silently. Arithmetic uses checked integers:

```text
fee_atoms = ceil(tier_price_atoms * purchase_fee_bps / 10000)
total_token_debit_atoms = tier_price_atoms + fee_atoms
```

The fee is the `open_account` ruleset surcharge, not the vault's fee-split percentage and not SOL transaction fees. With VERIFIED cost `30000000`, fee `40` bps, decimals `6`, the exact token debit is `30120000` (30.12 test tokens). The new owner manifest reports 40 bps, but a future implementation must verify current chain data. Test tokens are not real USD balances.

Return network fee/priority fee/rent as **null / not estimated without exact transaction message** in this milestone, never zero or part of token debit. The later wallet transaction-preparation layer must separately inspect/estimate them from its exact message and required account creations. No backend transaction builder/submission endpoint is proposed here. Canonical instruction account metas and encoding remain SDK-owned.

Proposed freshness budget: `refresh_required_at_unix_ns = created + 30 seconds`; the catalogue suggests refresh after 10 seconds. This is a read/UI refresh rule, not price protection or transaction expiry. Fresh quote required after account/tier/mint/wallet/deployment changes or before subsequent signing preparation. Wallet counter and config may change immediately after a read. The SDK must revalidate dependencies and derive the fresh account; a quote never reserves a challenge ID, price or PDA. A future stale prepare should stop for review, never silently substitute changed bytes/amounts.

Example request and charge fragment (JSON decimal strings):

```json
{"deployment_id":"p30-devnet-rehearsal-v1","request_id":"<64 lowercase hex>","tier_index":"0","mint":"2kBKxj3TYz2UbQfVcJ5xBbWscC5hrALq7MLzJi3c1fTx"}
```

```json
{"tier_price_atoms":"30000000","purchase_fee_bps":"40","purchase_fee_atoms":"120000","total_token_debit_atoms":"30120000","formula":"tier_price_atoms + ceil(tier_price_atoms * purchase_fee_bps / 10000)"}
```

These are schema examples, not a live quote, transaction or new test record.

## Signature reporting, idempotency and reconciliation

The client reports the public signature AFTER its own separately authorized wallet submission. `POST /v1/purchases` stores a durable report only; it never broadcasts, registers a runtime account or returns immediate confirmed success. The expected message hash/PDA/quote are untrusted expectations to compare against actual evidence. No private key, seed, signed transaction packet, arbitrary RPC URL or delegated authority is accepted.

Idempotency scope is `(session wallet, deployment_id, operation, request_id)`. Compare canonical parsed request fields, not JSON whitespace/key order. Identical quote retry returns its original snapshot/deadline (not a refreshed quote); new refresh needs a new request ID. Differing content with the same request ID returns 409 `idempotency_conflict`. Purchase tracking additionally has a unique `(deployment_id, transaction_signature)` identity: same wallet/same expected message/quote/account under a new request ID aliases the existing purchase; conflicting expectation is 409 for that owner, and another wallet cannot take over or learn the resource. The alias is durable, so it cannot later map to another payload. Lost HTTP acknowledgment is resolved by retrying the same request. Session renewal for the same wallet preserves resource identity; logout revokes session access, not transaction evidence or reconciliation.

Quote expiry does not invalidate a transaction which actually landed; accept tracking reports against retained expired quotes and verify actual amounts/configuration. A mismatch is a **blocked verification with actual transaction evidence**, never proof of failed payment. Do not discard an actual owned account because of quote mismatch, unknown acknowledgment, browser timeout or expired blockhash. Blockhash validity concerns the exact transaction; a timeout or unavailable/pruned RPC history is not failure proof. No automatic re-sign/resubmit or new purchase follows an unknown result.

A bounded observer/reconciler must verify deployment/genesis/programs, signatures/exact message hash, successful finalized instruction result, actual trader payer/signature, accepted transaction shape, mint/destinations/charge and canonical Opened PDA/tier/challenge identity. Initial quote matching supports one `OpenAccount` purchase per reported transaction plus reviewed SDK ancillary instructions. Unsupported multi-purchase shapes are explicitly blocked for this quote matcher rather than assigned arbitrarily; general authenticated ownership discovery still preserves their genuine Opened origins independently. A failed transaction's logs never establish ownership.

The response has **independent axes**, not a misleading single success flag:

| Axis | Values / meaning |
|---|---|
| `submission` | `submitted`, basis `client_report`; durable acknowledgment only |
| `chain` | `unknown` (no sufficient evidence), `observed` (confirmed/provisional), `finalized` (successful finalized evidence), `failed` (finalized unsuccessful evidence) |
| `verification` | `pending`, `verified`, `blocked`; compare actual wallet/account/amount/message to expectations; actual charge nullable until established |
| `indexing` | `not_started`, `pending`, `indexed`, `blocked`; finalized scan cursor, ownership reference and public reasons |

Confirmed observations can regress/orphan; preserve evidence and return unknown/updated observation as appropriate. A finalized contradiction blocks reconciliation rather than silently reversing history. Finalized chain success can coexist with indexing pending/blocked. `verified_account` remains null until the reported purchase is matched; the independently discovered owned account can still appear when a submitted quote expectation differs. `indexed` refers to **ownership projection**, never evaluator registration/trading readiness. Error/blocked codes must be stable public codes, e.g. `rpc_evidence_unavailable`, `deployment_profile_unavailable`, `history_gap`, `quote_mismatch`, `unsupported_transaction_shape`; raw RPC/SQL strings stay private.

Frontend sequence: choose tier/mint → quote and review exact charge → separately authorized SDK/wallet transaction → report signature → show pending/unknown card → show finalized purchase with indexing state → show verified owned account. Poll a visible pending purchase at suggested 2 seconds, backing off to 10 seconds after two minutes or Retry-After; the server may increase `poll_after_ms`. This never resubmits a transaction or changes commitment. Manual refresh starts a fresh read; no auto-switch deployment/wallet. An error on one request does not replace previously verified account data with an empty wallet.

## Ownership projection and chain/evaluator distinction

A separate durable append-only/versioned ownership observation model derives trader/account/tier/size/opened phase and provenance from authenticated finalized Opened origins, with chain discovery not dependent on a successful Runtime constructor, market feed mapping or historical configuration application. Preserve original raw evidence and completeness; do not fake a full prefix or bypass barriers. A verified origin can carry `history=verified_origin_only`, while complete historical reconstruction remains missing/blocked. Wallet submission reporting is an extra discovery hint, not the only discovery path: accounts acquired elsewhere must eventually be found under the approved bounded backfill strategy.

`OwnedAccount.origin` includes finalized signature/slot/reference and purchase/reset origin kind when supported by reviewed SDK evidence. `current_chain_state` is nullable; it requires a separately proven finalized account-data snapshot. `opened_phase` is not called current phase. No display projection calls lifecycle methods. `evaluator` independently reports registration absent/registered/blocked, its own persisted phase/status/cursor and a nullable phase comparison. An owner can see a purchased account even when evaluator registration or configuration reconstruction is blocked. Initial `terminal_admission.enabled=false` with reasons including runtime handoff/live-admission gates; wallet ownership, finalized purchase and chart availability do not grant execution admission.

The new routes do not repurpose `/v1/accounts` into a chain discovery endpoint or synthesize a legacy evaluator view. Once an evaluator account exists, its unchanged existing private read paths may be used explicitly. Payout/performance/profit target/reset eligibility are not inferred or included in this first draft.

## Bounds, pagination, errors and recovery

Proposed route-specific limits, subject to focused implementation validation: catalogue <=20 offers/2 supported mints; evidence <=32 account records/read; quote/report body <=4 KiB inside the existing 16 KiB gateway guard; new read URIs <=4096 bytes; cursor <=2048 characters; page limit 1..100/default25; response <=256 KiB; handler <=8 seconds; SQL <=2 seconds. Quote creation <=10/minute per wallet/deployment and report creation <=10/minute; exact retries still count toward request pressure but allocate no duplicate record. Existing gateway global/auth/session limits also apply. No arbitrary time-range scans, wallet/program discovery parameters, synchronous whole-chain scan or unbounded RPC fanout per request. Observation jobs resume persisted bounded cursors and expose coverage; a GET reads persisted progress and cannot start a keeper/runtime.

First implementation storage admission proposal: at most 100000 quote and 100000 purchase tracking records per isolated deployment (including idempotency aliases in the corresponding budget), with transactionally serialized checks. At capacity return 503 `tracking_storage_capacity`, without deleting acknowledged evidence or idempotency identities. Ownership history needs a separately measured configured byte high-watermark and admission stop before activation. No expiry-based evidence purge/reset policy is approved by this draft; quote refresh deadline does not imply record deletion. These are small-devnet operational budgets, not canonical/trading/retention rules.

Lists use opaque wallet/deployment/manifest/lineage-bound cursors with a fixed persisted observation revision R. Return only facts/versions <=R, with deterministic ascending `account` hex for owned accounts and ascending server purchase ID for purchase lists; limit may change. Mutable status versions are read as of R, so concurrent appends/reconciliation do not shuffle an in-progress page set. A fresh first page gets a new cutoff. Current detail GET is a fresh status read. The implementation must preserve old observation versions or immutable snapshot rows while cursors are valid; no cursor-backed view over overwritten mutable rows. This is a backend read model, not an evaluator checkpoint.

Cursor integrity/scope are validated server-side; a cursor is not an auth credential. 400 malformed/scope mismatch, 410 changed lineage/unavailable retained cutoff (resync), 409 ahead cutoff. Do not silently upgrade a cursor to the newest state. `coverage.discovery` is complete_through_checkpoint/partial/blocked, with finalized-scanned slot and missing-history/reason fields at the same cutoff. An empty partial page does not prove the wallet owns zero on-chain accounts. Finalized scan progress is not a current cluster tip guarantee. The existing per-evaluator account SSE cannot stand in for new purchase/ownership invalidation; bounded polling is the initial contract.

Preserve existing 401 session,403 origin/CSRF,404 isolation,413 body,422 shape,429 pressure and503 dependency behavior. Use409 for request-identity/content conflict. Dependency missing is not a zero-price/empty-wallet fallback. Reconstruct progress from immutable observation evidence and durable quote/report records after restart; jobs deduplicate exact `(deployment,signature,instruction/event position)` origins and resource aliases before advancing cursors. Do not promote observed events or apply parked lifecycle/configuration as recovery shortcuts.

## Concrete implementation sequence and review points

1. **Review this contract plus additive SDK profile.** Pin approved purchase codecs/units/account shapes separately only through the authorized release procedure; agree isolated audience/cookies/store and RPC trust. Existing pins remain unchanged until that separate authorization. Confirm fee destinations/mints, origin discovery completeness and storage high-watermark. No new complete runtime export is presumed.
2. **Catalogue/quotes.** Implement exact checked amounts/provenance and immutable quote/idempotency storage with isolated migrations; tests for fee ceiling/overflow, stale/mismatching account batches, absent profile, wallet counter race and auth isolation. A quote is never a signed transaction.
3. **Purchase tracking.** Durable report acknowledgment, bounded successful/failed/unknown/provisional/finalized observation and matching, retry/alias/conflict, quote mismatch and missing RPC history recovery. Submit nothing server-side. Validate with disposable fixtures and separately labeled permitted devnet read evidence; future wallet submission requires its own reviewed integration scope.
4. **Owned-account projection/reads.** Indexed origins independent of runtime, bounded discovered accounts and fixed-cutoff versions, partial coverage, source/evaluator separation. Test finalized purchase + blocked evaluator, delayed indexing, out-of-order receipt, multi-origin deduplication, ownership isolation, restart and concurrent pages. Keep old source history/services untouched and use isolated fixtures.
5. **Frontend integration after review.** Use the exact route/types, labels and poll semantics. A purchased account's terminal action can show blocking prerequisites; no invented performance/payout/reset/action or lifecycle integration fills remaining gaps.

This drafting step performed source/public-handoff reads and declaration/document validation only: no new route/runtime code, migration, database connection, chain query, service operation, real signing/submission, other-repository write, commit or push.
