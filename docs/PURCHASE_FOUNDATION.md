# Purchase foundation: disabled real-profile capability

Implemented locally in `/Users/rovik/Documents/setl8-back`, without activating or restarting a serving gateway. The accepted design's original bytes remain in [PURCHASE_API_DRAFT_V1_BASELINE_2026-10-31.md](PURCHASE_API_DRAFT_V1_BASELINE_2026-10-31.md) and [purchase-draft-v1-baseline.d.ts](../contracts/purchase-draft-v1-baseline.d.ts). Revised recovery contract: [PURCHASE_API_DRAFT_V1.md](PURCHASE_API_DRAFT_V1.md), [purchase-draft-v1.d.ts](../contracts/purchase-draft-v1.d.ts). Separate machine validation/preservation: [purchase-foundation-evidence.json](purchase-foundation-evidence.json).

## What works and what stays disabled

`crates/gateway/src/purchase/` implements SDK-independent quote/attempt/report bookkeeping and authenticated bounded reads. Every ordinary router factory, including the existing local/prototype CLI, selects **Capability::Disabled**. There is no approved-real-profile constructor, config flag, arbitrary RPC endpoint, acquisition/transaction matcher or chain-backed quote producer. A newly compiled default router returns401 without a session,403 for invalid CSRF/Origin, then503 `purchase_profile_unavailable` for valid purchase requests before any purchase-table access. Existing running source/prototype executables were not restarted to register these routes; this is not a route activation report.

The optional `purchase-fixture` Cargo feature exposes an explicit synthetic test factory only. Before migration/construction it checks database `setl8_purchase_fixture`, numeric loopback port55451, setting `setl8.validation_fixture=purchase-foundation-v1`, and canonical data directory under this repository's `.local/purchase-foundation/*/postgres`. It refuses source/prototype databases. Synthetic catalogue/observation injection is Rust test tooling, not a network or ordinary CLI API. All synthetic responses declare `evidence_purpose=synthetic_test`, `corroboration=synthetic_fixture`, awaiting-review SDK identity and test token labels. They are manufactured examples, not devnet/provider evidence.

New handler paths in the candidate code:

- GET `/v1/purchase-catalog`, POST `/v1/purchase-quotes`, GET `/v1/purchase-quotes/{id}`.
- POST `/v1/purchase-attempts`, POST `/v1/purchase-attempts/{id}/uncertain`.
- POST `/v1/purchases`, GET `/v1/purchases`, GET `/v1/purchases/{id}`.
- GET `/v1/owned-accounts`, GET `/v1/owned-accounts/{id}`.

They reuse the existing wallet session, numeric Host/exact Origin, CSRF, JSON error envelope, global request/response limits and per-resource owner filtering. Read-admin status is not an alternate wallet selector or purchase authority. No live route-map declaration was merged with the draft maps, and no frontend source was edited.

## Before-wallet recovery correction

A browser must first prepare/inspect the exact SDK message and persist **public context before asking the wallet to sign/send**: wallet/session-derived owner, deployment, immutable quote, message SHA-256, expected account, and blockhash/last-valid-block-height when known (both or neither). POST `/v1/purchase-attempts` commits this context and a prepared status before returning its opaque stable purchase/attempt ID. The client should retain only public wallet/deployment-scoped attempt identifiers/context for recovery; no private key, cookie, CSRF or signed packet is part of this API.

Exact prepare retry returns the existing ID/current status; changed same-key content conflicts. A lost HTTP acknowledgment requires retry/list reconciliation before another prepare. Prepared means **server knows only prepared context**, not proof of no wallet send. The explicit uncertain endpoint records a lost/ambiguous wallet result. POST `/v1/purchases` requires that attempt ID plus a reported public transaction signature and matching quote/account/message; it does not send a transaction or infer finalized success.

Every status retains `recovery.action=reconcile_before_repayment` and `unreported_signature_known=false`. The backend cannot know a signature never reported. A browser crash, missing/pruned RPC evidence, expired quote or elapsed validity window is not proof of no payment and must not encourage blind repayment/re-signing. Actual reconciliation/discovery waits for the reviewed SDK/trust integration. Recording a signature changes client submission state only; chain stays unknown, verification pending, actual_charge and verified_account remain null.

Quote refresh is30 seconds. A genuinely new prepare after expiry returns409 `quote_refresh_required`; an exact retry of an earlier acknowledged prepare remains resolvable. A report against that earlier attempt remains allowed after expiry, because the transaction may have landed. Immutable context is never rewritten to attach a newly compiled message or another signature after one was recorded.

## Durable model and idempotency

Additive migration **0013_purchase_foundation.sql** creates only new bookkeeping tables. It was applied only inside fresh disposable fixtures; source and existing prototype remain installed through0012 with zero purchase tables.

- `purchase_records`: immutable quote and pre-wallet attempt context/payload hashes.
- `purchase_requests`: immutable owner/deployment/operation/request-ID content bindings and aliases.
- `purchase_signatures`: one owner/context/canonical purchase per deployment+signature.
- `purchase_attempt_links`: immutable alias-attempt to canonical purchase identity.
- `purchase_versions`: append-only purchase status/ownership/coverage versions with global revision, server-recorded timestamp and content hash.
- `purchase_observation_keys`: stable observation-key/entity/content binding. Identical retry adds no version; conflicting content at the same observation key refuses.
- `purchase_clock`: independent revision/lineage; `purchase_rate`: bounded mutation pressure metadata. These do not touch the existing account SSE clock.

Updates/deletes on immutable evidence tables are prohibited by SQL triggers. JSONB payloads are capped at32KiB and checked against their recorded SHA-256 on read. Evidence allocation holds the clock row lock until commit, so record/request/signature/link/version/capacity decisions are atomic. SQL and lock timeouts produce dependency errors, never partial acknowledgments.

Same request identity/content returns the original quote or the same stable purchase with fresh status; changed content returns409. The same reported signature under another request/identical prepared context aliases to the canonical resource. Another owner cannot read/take over it; a different quote/account/message context conflicts. Alias creation adds a status version rather than rewriting the old attempt: fresh lists collapse aliases, old cutoffs retain their original prepared rows. Original messages, expectations and their uncertainty remain auditable.

Wrong quote/context is rejected against the saved attempt. Browser bodies cannot contain actual-charge/verified-ownership assertions. Unsupported/multi-purchase/unknown ancillary transactions cannot spoof a charge or owner because **no transaction matcher or browser-controlled observation writer exists**. The fixture blocker demonstrates only a pending/blocked read state. It does not inspect real message shapes. The eventual trusted matcher must retain actual failed/successful/unmatched evidence and classify quote mismatch separately from chain failure; its SDK allowlist is a remaining gate.

## Ownership and stable reads

Ownership observations have no foreign key to evaluator accounts and never call `Runtime::new`, `Store::register`, append account inputs or apply lifecycle/configuration. An owned observation can be visible with blocked evaluator registration, explicit current chain phase (synthetic in tests), nullable independent evaluator phase and `terminal_admission.enabled=false`. Opening phase and current observed phase remain separate. Real finalized origin discovery/backfill does not exist in this foundation; default coverage remains partial/missing-history with `chain_observer_unavailable`.

List reads bind wallet/deployment/kind/profile/lineage and a retained revision R. SQL chooses the latest immutable version per identity <=R, ordered by account/purchase hex. Later inserts, status changes and aliases cannot alter subsequent pages at R. Fresh first page/detail gets current data. Cutoff time is looked up from an immutable database revision timestamp, not echoed from cursor text. Future revision409, missing/changed lineage or unavailable prefix410, malformed/wrong-scope cursor400. Cursors are unsigned read selectors, not credentials or attestations; authorization always derives from session wallet. Partial empty coverage is never a zero-wallet-accounts claim.

Bounds: 4KiB new POST bodies;4096-byte new-route URI;2048-character cursor; page1..100/default25;2-second SQL/1-second lock; shared8-second handler/256KiB response;10 committed mutations/retries/minute per wallet+operation plus existing gateway pressure limits. Oversized pages can require a smaller limit to fit the response cap. Fixture combined evidence-row capacity is100000 in normal checks, with an explicitly smaller test capacity; constructor accepts8..500000. Capacity includes requests/aliases/versions/observation keys and refuses503 before deleting any acknowledged evidence. Known exact retries allocate no evidence but remain rate limited. Storage high-watermarks/retention for a real profile need review; no purge/reset policy was introduced.

## Checks actually performed

`python3 tools/purchase_foundation_validate.py` creates a unique durable PostgreSQL data directory on55451, refuses an occupied port, validates only isolated fixtures, then stops its own cluster in `finally`. It reads source/prototype preservation snapshots through explicit read-only repeatable-read transactions. It never migrates/seeds/resets/restores/revokes/restarts those databases/services.

Final run: `.local/purchase-foundation/validation-1793471884811870000`, **nine successful commands**, including:

- **Five actual loopback HTTP test groups**: disabled real boundary/auth/CSRF/Host/Origin/owner isolation and limits; before-wallet context/concurrent exact retry/conflicts/signature aliases; application+pool reopen with same durable state; fixed-cutoff ownership without any evaluator account; immutable observation deduplication/conflict; client charge/ownership spoof rejection; fixed purchase pages across status updates/aliases/concurrent appends; capacity/rate refusal without losing prior receipts; real31-second quote expiry followed by rejected new prepare but accepted report for an existing attempt.
- **Six gateway library tests**, including the new exact fee test beyond JavaScript's safe integer range, ceiling and overflow checks, plus existing pure history/update bounds checks.
- Locked all-target Clippy with warnings denied in both default and all-feature builds, gateway formatting, strict no-emit declaration compilation, SDK archive/tree check and runtime57/SDK294 hash check, and whitespace checks.

Only these change-focused checks ran. No full workspace campaign, source reset drill, live/deployed transaction, RPC, signing/submission, browser flow, publisher, keeper or runtime integration was exercised. Full logs and failed intermediate validation runs remain locally. Initial fixture-test failures were a shared fabricated signature reused across different wallets (correctly404) and comparing receive timestamps from two independently fresh page reads. They were corrected; no source history was reset and no failure was relabeled as a passing run. A subsequent provenance improvement moved cutoff timestamps into immutable DB revisions, with focused checks repeated for that change.

## Preservation and observed exception

Read-only validation preserved **10899 source immutable rows and429 existing prototype immutable rows**, each across the existing15 history tables. Source lineage `0e2f496f-9d0e-42c9-b024-e38a96257b29` revision8805; prototype `ca1c84b4-d43f-40fd-b5d5-cabf01ec23bc` revision416. Both remain at migration12; no purchase tables exist there. Existing service PIDs remain PostgreSQL94665/55438, gateway50081/8788, prototype PostgreSQL58162/55450 and gateway59588/8790. New test clusters and ephemeral HTTP servers are stopped at completion. No frontend service was changed.

**Unexpected on-disk source executable drift was detected and reported to Origin.** Baseline `target/debug/setl8-gateway` SHA `f2397bd9a419c2c5f4b34b6a35eb8a4bcf7d79701bc51cc178940e9ea9ee00cd` became `2f0bb5913979bcc0b277e680a9355ead2f3b6f8ad1714a8fda76fc1848f64147`, mtime2026-10-31T15:32:28.856029Z. This task's compile/validator used `.local/purchase-foundation/target`, whose tested executable hash is different. Cause is not assumed. Running source PID50081 still maps inode106118371, while current path is inode108447882: the process was not restarted onto the changed path. No restoration/replacement or signal was sent. The prototype executable remains `53a3c64e017e41e593a19a487b4f91f6ee080e688730b47586fffface7836f8b`. This report explicitly records a source-path preservation exception, not a claim that every executable byte stayed unchanged.

All other protected report/evidence/pin/config/order-assessment hashes in this task's baseline match, except the authorized purchase draft/type revision whose original bytes are retained in named baseline copies. Runtime/vendor/original SDK pins remain unchanged. No commit, push, deployment or other-repository edit occurred.

## Remaining gates / next handoff

Origin has since approved a narrow P30 SDK candidate for additive purchase/account-read consumption. This foundation has not repinned or consumed it. Consumer adapter work is a separate follow-on checkpoint; the reported executable-path drift is being resolved with Origin. No real acquisition, message-shape matcher, deployment attestation, owned-account discovery or authoritative quote is represented as available here.

Next integration needs an additive hash-addressed dependency and reviewed p30_devnet readers/identity checks, fresh validated snapshot/mint/token/payment context, approved two-source RPC trust labels/capabilities, an isolated serving profile/store and explicit migration/activation review. Do not substitute two URLs on one provider for reviewed independence. Pending combined runtime export/full outcomes/configuration/lifecycle remain gates; live admission disabled, lifecycle operator-only and MarketConfigurationChanged/configuration barriers unchanged. The accepted order/partial-TP capability gap stays parked; no opposite-order or browser/bot workaround was added.
