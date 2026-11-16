# P30 action/history candidate dev.6

Version `0.1.0-dev.6`, profile `p30-devnet-actions-2026-11-02-v1`, is an isolated, unsigned candidate for Origin review. The accepted dev.4 workspace and dev.5 purchase/read candidate are preserved. Consumers must wait for review of this exact candidate archive before repinning. Origin's initial operational consumer allowlist is **post_journal only**; later lifecycle, fail and payout actions require their own gates. No signer or submission authority is granted by a builder.

## Public boundary

Rust exports `setl8_sdk::p30_actions`; TypeScript exports the `p30Actions` namespace. Construct `Context` from its exact `reviewed_descriptor()` / `reviewedDescriptor()`, the unchanged dev.5 base descriptor, trader public key, challenge ID and account size. This binds one account and canonical P30 identities; it is not an arbitrary program-ID factory. Public evaluator identity is fixed at `9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7`. Secret keys and signing callbacks are outside the SDK.

`prepare`, `validate_instruction` / `validateInstruction`, and `compile` take the action request, actor, checked raw snapshots and explicit compute budget. They produce an instruction or unsigned legacy message. There is no automatic lookup-table fallback. Existing dev.4 generic legacy/v0 support remains available under its original development configuration; it does not bypass this P30 context. Bind external signer approval to the exact serialized message, current blockhash and fee payer that were inspected.

Snapshots contain `observed_slot` / `observedSlot`, authenticated Solana clock time in seconds, and raw trading account, wallet, config, ruleset, registry, vault and trader-state records. Each record includes address, owner and bytes. The consumer must authenticate genesis, deployed programs, RPC commitment, coherence and freshness. The SDK performs necessary identity and snapshot checks; it cannot establish eligibility at execution time or prevent a concurrent chain transition. It never fetches RPC data, reads a wall clock, executes evaluator policy or signs.

| Action | Required authority | Additional input |
|---|---|---|
| post_journal | configured evaluator | canonical batch bytes and sorted market IDs |
| report_fail | configured evaluator | canonical failure batch and matching reason 0/1 |
| confirm_pass | configured evaluator | pending request snapshot |
| reject_pass | configured evaluator | pending request and reason 0..3 |
| touch_activity | configured evaluator | active account snapshot |
| request_advance | bound trader | current account snapshot |
| cancel_pass | bound trader | request timestamp and authenticated clock |
| release_account | bound trader | active account snapshot |
| finalize_pass | permissionless explicit payer | confirmed proposal, current config delay/cap |
| reconcile_product | permissionless explicit caller | fixed lev product/tally |
| begin_heartbeat | permissionless explicit caller | vault cycle snapshot |
| settle_claims | permissionless explicit caller | 1..6 distinct bound kind-0 claim records |
| finalize_heartbeat | permissionless explicit caller | all eligible claims processed |

Action names are snake case in TypeScript; Rust uses `ActionKind` variants. Rust uses `ActionRequest::simple` for actions without arguments. TypeScript takes `{kind: "post_journal", batchBytes, markets}` and optional `reason` or `claims` as appropriate. Raw journal bytes are transported unchanged inside the instruction's length prefix. They are decoded only for structural/head/time checks; no evaluation, price creation, economic replay or rebatching occurs here. The evaluator is the canonical producer.

`compute_unit_limit` / `cuLimit` must be explicit in 1..1,400,000. Preserve the evaluator's journal budget. Canonical journal limits remain 8 events and 3 proofs. Markets are sorted, distinct IDs in the existing 21-market scope, at most 8 per request. Compilation checks the full 1,232-byte packet including signatures and budget instructions. Every signature slot is zero. A plan that cannot fit legacy is rejected; it must not silently become another transaction.

Source preconditions checked here include flat/pass balance and quick tally fields (10800 bps balance target and 280 bps size tally bound), tight/status/held/pending fields for the relevant path, 3,600-second cancellation delay, CURRENT config pass delay of 86,400..518,400 seconds and daily cap, exact 800 bps payout, and 432,000-second heartbeat interval after the first cycle. These are source guards, not a second engine or a claim of admission. The base purchase profile still checks 40 bps fee. Arbitrary new rules, news or runtime exports are not imported.

`decode_claim` / `decodeClaim`, `decode_tally` / `decodeTally`, and `decode_btc_market` / `decodeBtcMarket` check exact layouts, owners and canonical addresses. BTC market 0 must have class 6, max age 15 and source-2 BTC feed hash `c9970690cb8f84ccf28015018833aa73ca3566177b52a85ab6f18593e45f65c8`. The reader returns status and sessions; the backend must check that trading is open and apply current sessions/ruleset/admission policy against a fresh deployed snapshot. A successful decode alone does not authorize a trade.

## History and evidence

`decode_queued_receipt` / `decodeQueuedReceipt` parses the exact lev PassFinalized event-CPI instruction and correlates account, phase transition, request ID and source-defined payout amount. It returns a derived `QueuedClaim`. Queuing does not prove payment.

`map_settlement_history` / `mapSettlementHistory` takes the canonical one-claim vault settle instruction, complete direct TransferChecked inner instructions associated with that outer index, an admitted queue event, and receipt provenance. It checks expected pool, classic SPL token program, mint, six decimals, trader ATA, vault authority, direct stack height 2 and exact amounts. Optional pre/post claim records additionally bind cycle eligibility and remaining debt. Outcomes are `ProcessedUnpaid`, `Partial`, or `ClosedPaid`. An absent claim is never sufficient evidence of payment: actual matching token transfers must cover the full remaining debt.

The mapper does not independently authenticate RPC finality, cryptographically verify receipts, establish the completeness of the inner list, or prove a supplied claim account was closed. The consumer must admit the full raw transaction and RPC metadata, verify success/finality and packet signatures, associate the event CPI with the correct finalize action and admitted slot, and check claim closure/post balances. It must not pass fabricated DTO flags as evidence. Instructions reconstructed from compiled messages may have unioned privileges; independently compare effective privileges with the expected builder before supplying the canonical instruction. Do not infer PDA CPI signing from transaction-level signer flags.

Persist the original queue transaction signature/slot/event index and raw event bytes, derived claim/account/trader/request identity, raw settlement packet and metadata hashes, provider/finality observations, outer/inner association, and available raw before/after claim snapshots **alongside** the mapped history. Keep this evidence durable before updating read models. Use `(signature, outerIndex, claim)` as an idempotency key; preserve partial-payment entries across later cycles. Database/cursor/recovery machinery belongs to the backend. No SDK database or service was added.

Rust `SettlementHistory::to_transport()` and TypeScript `historyToTransport()` emit the lossless schema in `compatibility/p30-settlement-history.schema.json`: all numeric fields are decimal strings, signature is 64-byte lowercase hex, packet hash is 32-byte lowercase hex, and an unknown cycle is JSON null. These mapped fields alone do not replace the durable evidence association above.

## Actual archived A1 history

`fixtures/p30-day2/` contains public immutable RPC replies archived by Origin, with independent offline signature/discriminator/transfer checks and matching receipts from Solana and OnFinality. Origin result SHA-256 is `a0a2dac9a04b1c430b5bbfd993b062de2f7107abbdafcb0e6b17cea905fa7566`. These are two named operators, not an infrastructure independence attestation.

A1 trader `7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF`, account `A3ncHBKQRrRNKVaeH9WuhMmwZ22BNoKyeCFsxK6ZwpvU`, request 1, claim `71ufTEdhUJ8j7HUuyKvLSFWgtxPiL55vX7GsjYuYjCpW` is already paid and closed. At slot 517852840, direct vault CPI transferred **200000000 micro test-USDC** to `2VTVHhX2HobDML2L49oqSkkVS8RiL21c87TitsmLH7j2`; balance increased 99933736000 → 100133736000. The raw claim fields/cycle number were not archived: `cycleId` is null, with no fabricated claim record. This represents a separate genuine rehearsal trader history read, not J95 owner history or proof of new app live execution. Do not request fresh funding, finalize or settle A1 again.

All action/snapshot fixtures in `fixtures/p30-actions-synthetic.json` are explicitly synthetic ABI/admission tests. Their source journal bytes are preserved verbatim; they are not a valid economic replay for A1 and must never be submitted. The receipt fixture is separate actual chain evidence. This SDK performed no live RPC queries, key reads, signing, submission or deployment.

## Source and release review

Current inspected repository heads: lev `b4bfab346bc4569aa9cec548d69f39f2b292091e`, vault `4ca958c7b958a3de2e07cc9060cf3a4a93060396`, shared `3b0580c47979387e03f11c280d93a5870c66cd3e`. The relevant lev ABI remains pinned historically at `2c70883ac805f02844530cab5989a98f769ef73e`; no canonical engine/evaluator/journal implementation was patched. The partial P29c runtime is not imported or repinned. `touch_activity` is source-checked against the unchanged activity account declaration despite its omission from the historical cached IDL.

Run `npm run check` with the pinned toolchains and locked dependencies. `tools/p30_actions_evidence.py` seals/checks new source hashes without rewriting either accepted manifest. `tools/release.py` produces deterministic local source archives; npm packaging contains only package metadata and built library files. Origin must review the exact archive and consumer/signing boundary. Commits, remote publication, consumer repins and execution require their separate authorizations.
