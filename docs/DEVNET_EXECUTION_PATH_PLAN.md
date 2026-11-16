# Genuine devnet execution and settlement — bounded integration plan

Status: **read-only plan, 2 November 2026; not activated, signed or submitted. No new RPC requests from this backend chat; the settlement section now reuses Origin’s accepted two-operator finalized-receipt verification.** The human explicitly rejected practice as acceptance. Its source is preserved and is now behind the disabled-by-default `practice-presentation` feature. Normal DEV3000 startup no longer migrates/guards/starts a practice lane. Existing borrowed services and accepted pins were not moved.

The genuine path needs three different facts: a trader signed an intent; the accepted runtime emitted and durably committed a journal; the configured evaluator published that exact journal and the chain finalized its resulting account head. Neither a durable receipt nor an off-chain fill alone proves devnet execution. A queued claim is also distinct from token settlement.

```mermaid
flowchart TD
  A[Wallet login at localhost3000] --> B[Reviewed wallet purchase and finalized genuine account origin]
  B --> C{Genesis or exact recoverable history?}
  C -->|No| X[Block: no snapshot-to-runtime shortcut]
  C -->|Yes| D[Actual trader signs canonical order message]
  D --> E[Durable intent plus approved bounded source evidence]
  E --> F[Existing thread-owned canonical runtime]
  F --> G[Immutable journal work and expected next chain head]
  G --> H[Reviewed P30 builder and external configured-evaluator signer]
  H --> I[Finalized post_journal receipt and exact account-head match]
  I --> J[Trader request_advance if canonical pass conditions hold]
  J --> K[Configured evaluator confirms or rejects]
  K --> L[Phase1: operator-only phase2 transition, no payout]
  L --> D
  K --> M[Phases2–5: actual configured delay]
  M --> N[Permissionless funded payer finalize_pass]
  N --> O[Authenticated claim queued evidence]
  O --> P[Existing vault keeper settlement cycle]
  P --> Q[Finalized settlement event, token deltas, claim residual/closure]
```

## What the accepted code actually permits

| Boundary | Supported now | Genuine blocker / required review |
|---|---|---|
| Wallet session | Actual Rust/Postgres login, exact localhost3000/8792 origin/audience, ownership and CSRF | Session authority does not sign orders or grant chain authority. |
| New real account initialization | `Runtime::new` accepts actual account/trader/challenge/size/tier/phase/open time with validated exact rules; it seeds genesis, initial balance and empty position state | Only a genuine genesis state or complete exact replay may be initialized. Existing A1 with a nonzero head cannot be re-created by assigning its displayed balance to a fresh runtime. |
| Market / Close journal generation | Accepted historical evaluator, engine and journal bytes; real Ed25519 trader verification; durable `run_once` owns the non-Send evaluator on its existing OS thread | Bind exact genuine origin/rules/source history; do not use development PDA identity, synthetic genesis or manufactured samples. Need an explicitly reviewed finite admission policy because production live admission remains off. |
| Other orders | Accepted source has Limit/Stop/netting/exact partial Close and whole remaining SL/TP | This narrow genuine rehearsal should start with one Market and one whole Close. Complete cancellation/refusal outcomes and generation-bound partial protective exits remain unavailable; do not pretend those APIs arrived. |
| Publisher | Existing immutable `JournalWork`, byte-exact official journal codec, unsigned publisher compiler and fenced `SignRequest` | Old dev.4 development factory does not authorize P30 program substitution. Wait for Origin-reviewed P30 action/read candidate, exact program/account metas and signer bridge. No patch to canonical source or repin by inference. |
| Phase control | Existing explicit operator lifecycle path can record checked finalized evidence through the accepted API | No automatic lifecycle projection. No pending typed API emulation, news/feed remap, MarketConfigurationChanged or refusal workaround. An operator must reconcile actual chain head/flat/balance/phase before a permitted lifecycle input. |
| Settlement history | New public day-2 report identifies actual transaction/claim candidates | Origin has independently verified finalized raw receipts and exact wallet/mint/token deltas at both operators. Backend projection still needs DTO/consumer review; full typed claim/event correlation remains incomplete. |

The current mutable `handover/runtime-api.md` describes partial P29c work and pending P29i finalization. It is not the combined accepted export/manifest. The source audit reported program/engine/journal-types unchanged versus the accepted kernel, with five evaluator files changed. That supports investigating a finite old-kernel Market/Close path; it does not authorize adopting those five files or removing any gate.

An exact finite, genesis-based Market/Close run does not inherently require a new Send implementation, complete Cancel API or checkpoint API: existing OS-thread ownership, Ed25519 verification and emitted journal evidence suffice for that narrow behavior. Those missing APIs do block claims of arbitrary current-account restore, complete outcomes, autonomous cross-phase operation and production live operation. Refusal-detail exhaustion remains a hard stop, not a count to ignore.

## Concrete action sequence and authorities

| Stage | Draft/action | Required signer | Admission and proof |
|---|---|---|---|
| 0 | Project the already independently verified A1 payment, read-only | None | Reuse Origin’s two-operator archived proof after DTO/consumer review. Do not repeat acquisition, finalize or settle it again. |
| 1 | `open_account` for one fresh approved owner account | Actual trader/payer wallet | New concrete human grant, exact mint/tier/current counter/PDA/debit review and finalized account-pair evidence. Previous purchase/funding grants remain closed. No purchase activation renewal is inferred. |
| 2 | One Market, then one whole Close | Actual account trader signs each canonical 93-byte order message | Existing 48-byte order encoding and wallet/account binding. Persist exact bytes/signature/nonce before evaluation; identical retries reuse the receipt and changed payload conflicts. |
| 3 | Up to two exact `post_journal` batches, with canonical fees/proofs and CU metadata | Freshly decoded configured evaluator; optional separately approved fee payer | Current manifest names evaluator `9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7`; revalidate from actual config. Trader wallet cannot impersonate it. Match finalized seq/hash/balance/flat/phase before marking published. |
| 4 | `request_advance` only if pass conditions actually hold | Actual trader | Program requires Active, not held, no pending pass, not tight, flat and balance at least1.08×size; this moves no money. It may instead mark Abandoned through vault activity handling. |
| 5 | `confirm_pass` or justified `reject_pass` | Configured evaluator | Reconcile the exact pass/head and actual outcome. Phase1 confirmation advances immediately to phase2 without payout. Phases2–5 confirmation starts the real delay. |
| 6 | `finalize_pass` for a currently eligible confirmed pass | Any explicitly approved funded rent payer | Read current delay/cap/state and next request ID; derive exact claim PDA through reviewed SDK. It creates a queue claim, not a token payment. No delay shortening. |
| 7 | Existing keeper reconcile/begin/settle/finalize cycle | Existing approved keeper / funded caller, according to canonical instruction | Reuse vault keeper; no duplicate backend keeper. Check claims, pool liquidity, destination token identities, cycle snapshots, residuals and finalized receipt. No added mint/funding is authorized. |

A Market/Close does not guarantee the8% pass condition. Actual market movement and canonical fees/risk determine the result. A new purchase normally starts phase1; after passing into phase2, a payout-bearing confirmation imposes the current on-chain delay, at least86400seconds. **A newly purchased account cannot be promised a settled payout tomorrow if fewer than24hours remain after phase2 confirmation.** Neither a local fake clock nor the rehearsal's short-delay selftest is a devnet workaround.

Canonical order time is another real constraint: Market/Close permit ±5seconds relative to evaluator time; Limit/Stop/Cancel/SetSlTp cannot be dated in its past and allow at most5seconds ahead. A20–30second real wallet approval may therefore be stale. Devnet cluster time cannot be paused as the discarded practice design could. Preserve exact signed bytes and return an explicit stale/review/re-sign requirement; do not sign blank timestamps, silently re-time an order or invent delegated trader authority. Any different canonical solution requires owner review.

## New A1 settlement proof: reuse verified receipts, never replay actions

The current public manifest generated `2026-11-02T12:25:35Z` is separately preserved under `.local/devnet-plan/public/`. SHA256 `d6272ac2e7f84fcdb904490bf1c9935de117313f0771a56ceee86365363651fd`; companion demo/rehearsal hashes are in `.local/devnet-plan/public-references.json`. Older proof/import records remain unchanged.

The following transfer facts are now backed by Origin’s accepted independent two-operator check; claim closure remains a reported status rather than a full typed claim decode:

- A1 account `A3ncHBKQRrRNKVaeH9WuhMmwZ22BNoKyeCFsxK6ZwpvU`, trader `7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF`.
- Finalize signature `PhXjSTyGCZfQ8aceuDXwbiWsGBCppcXTGDz6iXnFB4p2aQCVsA7tEkb915dNARwnFM8Zf3CbhKpSrC6RMvpPLye`.
- Claim `71ufTEdhUJ8j7HUuyKvLSFWgtxPiL55vX7GsjYuYjCpW`, reported closed, paid200000000micro-USDC.
- Settle signature `5pJzbJEzCQF553XDF8gZbeY2zyxoHCrtMKFAPra8rSNQRNA5tNFpYAyj5Qbdwnw2gxshjbYWNQTso8B16dJaoPet`.
- Reported trader token balance99933736000→100133736000, a200000000delta; reported additional payout funding0.

The A1 trader is **not** connected owner `J95…L7zC`. It can be a clearly identified public historical rehearsal account, not an invented payout in that owner's private dashboard. Do not re-finalize, re-settle, reopen the closed claim or propose another mint/funding operation.

Origin completed a bounded primary read and one permitted secondary backoff window: seven Solana public responses plus seven successful OnFinality responses, after the earlier secondary503 failure was preserved. The final result is `/Users/rovik/Documents/ChatGPT/Setl8/coordination/observations/p30-day2-receipts-20261102T125149Z/result.json`, SHA256 `a0a2dac9a04b1c430b5bbfd993b062de2f7107abbdafcb0e6b17cea905fa7566`; acceptance review `/Users/rovik/Documents/ChatGPT/Setl8/coordination/reviews/p30-day2-finalized-settlement.json`, SHA256 `a9e223d35246ba00db34a29056f0260dbd1a135085dffd4650570a98bf3613cf`.

Both operators matched genesis, finalized successful status, all five transaction slots/serialized packet hashes and verified signatures. The expected Anchor discriminators/program origins and direct vault→classic SPL TransferChecked at outer instruction1/stack2 were checked, including expected pool/mint/authority/A1 trader ATA and the exact200000000token increase. This establishes a genuine finalized historical transfer, not current wallet balance, infrastructure independence or app-live execution. Full typed claim/event decoding is still an SDK consumer gate.

This backend reused that review, checked all14 public response-file hashes and the cross-operator packet/slot equality offline, and prepared a separate candidate projection without new requests or store writes. Proposed authenticated read-only route is `GET /v1/devnet/rehearsal-settlements/A1`; exact DTO is `contracts/devnet-settlement-history-v1.d.ts`, SHA256 `f8cf7171041ceaf6fa375945d847a26f72ac7ce651e060a15496d839bd76c6b9`. Concrete candidate `.local/devnet-plan/settlement-history-candidate/dto.json`, SHA256 `fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f`, includes provenance, all five receipts and honest correlation/coverage limits. It is not yet registered, imported or activated; DTO/consumer review precedes that step. No second acquisition campaign is proposed.

## Proposed app and external-signing bridge

Keep localhost3000/8792 auth and ownership. New genuine-devnet DTOs must be separately versioned and carry `lane=devnet`, actual account/trader/program/genesis, SDK artifact and descriptor hashes, raw evidence references, source/execution/receive times, and explicit observed/finalized states. They must never reuse practice account history.

Candidate surfaces for review, not currently registered capabilities:

- Owner account read with `runtime_admission=blocked|genesis_ready|exact_replay_ready` and reason/evidence. This is not automatic enrollment from a browser-supplied balance.
- Bounded intent context and canonical signed-intent admission for that exact genuine account. Context freshness is advisory until signature validation; no browser-supplied trusted RPC/config/head.
- Durable execution ledger using the existing official journal read projection: Fill/Close/Fee, exact quantities/prices/PnL/credit, nonce, source-proof reference, journal head, and separate local-executed/publication-finalized state. Receipt never creates a fill.
- A durable external signing context for `post_journal`, pass or finalization with exact immutable unsigned message/transaction bytes, source/config/chain-head hashes, lease epoch, required signer roles, blockhash/last-valid height, CU/fee/rent bounds, expiry and explicit action grant. No secret material or generic RPC/broadcast endpoint.
- Signature reports followed by independent transaction/account reconciliation. Unknown submission blocks another economic attempt; changed blockhash requires a new reviewed signing context. A context is committed before wallet action, and hash/seq/head are revalidated immediately before signing/submission.
- Queue/history reads from actual decoded finalized claim/cycle/settlement evidence. Report current owed/paid/residual/mint/destination and observation coverage; no elapsed-time inference, synthetic eligibility or sent-funds flag from a button click.

The external signer owns keys and policy outside this backend. A browser trader may approve its own purchase/order/pass request; it cannot approve the configured evaluator's journal by changing a request field. The signer verifies actual public authority, the reviewed immutable SDK tuple, work/lease/head, program/account instruction metas, source provenance and the exact message hash. Every action grant must name network, account, role, action/count, amounts where relevant, fee/rent ceilings and expiry. No key file is read, imported or returned to this chat. All reviewable code and exact transaction proposals precede any request for a concrete human action.

Infrastructure bounds proposed for the first genuine rehearsal: one account, BTC only, at most one Market/whole-Close pair, one in-flight journal publication and one pending external signing context, existing8-event/3-proof/1232-byte batch bounds, canonical CU budget (not a guessed common limit), actual replay-prefix equality, and explicit fail-closed gaps/config changes/refusal exhaustion. Stop on wrong image/genesis/authority, stale or regressing source evidence, chain-head mismatch, expiry, ambiguous outcome or incomplete recovery. Source/provider read budgets need their own reviewed finite policy; the old preparation allowance is not silently reused. No production aggregation/reorder policy is introduced.

## Checkpoint and immediate next dependency

Practice checkpoint before detachment: `.local/practice/candidate.json`, SHA256 `015faa1c6626444b61b333a4e801b666dba05b8299fe510000bd72f7246aa66e`; immutable uninstalled image `d749997425f18c53a6b956913c0c49af5a19309df998f6a13d95253de6f8d7f3`. Detached default-off source inventory `.local/practice/detached-checkpoint.json`, SHA256 `01ee9941a0e2e25c7812fe6e457ce867368e597ccc1b464074827f4db18529fd`. Default and explicit inactive-feature locked/offline checks both passed. The journal read projection is retained for genuine use; practice tables/tape/window/queue implementation remain preserved but inactive. No practice database migration, actual practice HTTP campaign or service activation occurred.

Next dependency is Origin's reviewed immutable P30 action/read candidate and exact external signer/context role plan, plus review of the separately prepared DTO/import for the already independently verified paid-history receipts. Then implement the genuine consumer bridge without importing pending runtime changes, perform scoped offline byte/state checks, and coordinate a normal default-off-profile rebuild only through the frontend owner. Existing services are left running; the truthful build-freshness guard must not be bypassed to reuse stale source. No signing/submission/purchase activation is authorized by this plan.
