# Chain observations and operator-only lifecycle, milestone 2

`setl8-chain-indexer` is a read-only, restartable observation/indexing foundation. It uses the accepted SDK's instruction/event decoders and development profile; it cannot enable devnet/mainnet or attest a deployment. No real chain endpoint/checkpoint was supplied for this milestone. Tests use two loopback RPC fixture servers and disposable signed synthetic transactions. They are not validator execution or deployed-chain evidence.

## Trust boundary

An explicit immutable policy identifies `network`, `cluster`, `genesis_hash`, two `rpc_endpoints`, a finalized `checkpoint_slot` and `checkpoint_blockhash`, and `purpose`. Slot is a decimal string in JSON. The accepted SDK validates `setl8-sdk-dev-v1`, localnet and its fixed development program identities; program IDs are never inferred from a response or changed to bypass the profile. A genesis/checkpoint hash must decode to 32 bytes. The checkpoint is an operator-supplied trust anchor and must precede all required configuration and account origins; there is no invented latest-state bootstrap.

Both RPC endpoint origins must differ. Normal TLS verification is required except explicit `http://127.0.0.1` localnet fixtures. URL username/password/query/fragment credentials are refused. Selecting independent operators, obtaining their authenticated endpoints and approving a real checkpoint is an owner integration responsibility. Different URLs alone do not establish operator independence.

On each session both endpoints' genesis hashes must match policy. Raw JSON-RPC requests/responses, request IDs, capture sequences, timestamps and hashes are archived in separate provider streams. The only methods are `getGenesisHash`, `getSlot`, `getBlocks`, `getBlock`. There is no signing or send-transaction method. JSON-RPC IDs/envelopes are checked and the requested commitment remains part of the evidence. Block enumeration and complete block results must agree across the two endpoints; disagreement is persisted and halts the network without advancing the relevant cursor.

Every transaction message signature is checked with strict Ed25519 verification, required signer/header/shortvec/packet checks, canonical message decoding and round-trip equality. Only successful transactions can contribute effects. Version-0 loaded-key shape is checked, but the loaded addresses and execution metadata remain assertions of the corroborating RPCs. This is a TLS/genesis/RPC trust model plus transaction authentication, not a consensus light client, proof of ALT contents, or deployed binary attestation. Inner instruction execution/success and skipped-slot enumeration are also RPC assertions.

## Canonical evidence and historical origins

The decoder recognizes canonical SDK outer lev instructions. Events must appear as an actual lev event-CPI instruction with the canonical tag, emitting program and event-authority PDA. Log text alone cannot manufacture a lifecycle event. Unsupported lev nesting fails closed rather than presenting incomplete history as complete.

Origin processing checks the Opened PDA and journal genesis, signed trader and tier against the opening instruction. Historical create/update configuration instruction bytes are stored in ordered configuration history. An account origin is reconstructed from its exact preceding ruleset/market prefix, size/tier and known accepted launch feed/source mapping; the canonical runtime constructor must accept it before registration. No latest account snapshot or provider-selected configuration substitutes for missing history. Missing creation/configuration/origin evidence, an unknown feed mapping or incompatible profile halts projection with raw evidence retained. Starting after required history requires a separately authenticated, specified checkpoint format; this milestone has no such bootstrap/import API.

Finalized origin/configuration projection, unsupported-configuration barriers, decoded effect rows and the finalized block cursor still commit together. Replaying an accepted identical block deduplicates; altered payload for the same historical position/hash fails. **Lifecycle application stays operator-only until the reviewed combined runtime candidate and its lifecycle contract arrive.** Ordinary indexing never appends Held, PassRequested, PassResolved, PhaseStarted or Ended to the evaluator input log, even at finalized commitment. Finality establishes observation status; it does not grant lifecycle application authority.

## Parked lifecycle observations

Decoded lifecycle effects are parked in the existing immutable `chain_events`, linked to immutable `chain_blocks` and their raw RPC receipts. Their finalized status and event recording commit with the block cursor. Migration 0007 adds the read-only `chain_lifecycle_review` view over that history; it introduces no lifecycle delivery, data rewrite or evaluator call. An observation whose account origin is not yet indexed can still be parked for review without inventing an origin or checking speculative lifecycle preconditions. Missing configuration needed to reconstruct an actual Opened origin still halts that origin projection as before.

| Canonical event | Parked decoded candidate; no automatic application |
| --- | --- |
| AccountHeld / HoldReleased | Held(true / false) |
| PassRequested | PassRequested with event chain view and `ReplayVerdict::Skipped` |
| PassCancelled / PassRejected / PassVetoed | PassResolved |
| PhaseAdvanced | PhaseStarted |
| PassFinalized with to_phase=0, AccountAbandoned, AccountFailed, ViolationFail | Ended |
| Other decoded events | Retained audit evidence |

Opened remains authenticated origin/configuration registration under the existing historical-resolution rules; it is not part of the lifecycle-input branch corrected here. The candidate mapping is decoded evidence for review, not a new lifecycle precondition or an authorization to invoke canonical methods. `PassRequested.flat=true` remains the existing interpretation of the accepted program's request-pass precondition, and `ReplayVerdict::Skipped` does not claim independent verification. No canonical behavior, pending API or lifecycle decision was changed.

The review view exposes network, finalized slot/blockhash, effect index, account, lifecycle type, full decoded effect, block payload hash, both RPC evidence references and stable `observation_ref=chain:NETWORK:SLOT:INDEX`. `review_state=parked_operator_review` means there is no matching `chain_deliveries` receipt. `already_delivered` exposes `prior_input_seq`, exact prior input and its hash when a receipt already exists, including the earlier milestone's automatic deliveries. This view derives from the original immutable records, so migration/restart does not duplicate observations or label an earlier delivery as pending again. Confirmed/orphaned observations remain in history but do not appear as finalized review items.

Read-only operator inspection, for example:

```sql
SELECT observation_ref, account, lifecycle_type, review_state,
       decoded_effect, block_payload_sha256, block_evidence, prior_input_seq
FROM chain_lifecycle_review
WHERE network = 'YOUR_APPROVED_NETWORK'
ORDER BY slot, event_index;
```

The explicit local gateway CLI `append ACCOUNT REQUEST_KEY INPUT.json`, followed separately by `work ACCOUNT`, remains available for trusted operator lifecycle inputs. Its existing same-key/same-content retry and conflicting-content rejection are unchanged. There is no automatic review consumer, approval-as-finality shortcut or new `apply-parked` command. An arbitrary manual append key is not a structured acknowledgement of a parked observation.

Any future structured operator application of a parked observation must preserve the complete network/slot/block/effect and raw/decoded provenance in its evidence, reuse its stable observation reference as the account request key, check `prior_input_seq` and the existing input hash, and atomically record the `chain_deliveries` receipt with `Store::append_in`. A prior receipt is returned/reconciled, never delivered again with another key; conflicting content fails. That future integration must use the reviewed lifecycle contract. This correction implements observation/review only and leaves lifecycle application authority with the existing explicit operator path.

This foundation does not reconcile submitted backend journal attempts or promote intent rows to `chain_finalized`; that requires publication/journal reconciliation. Earlier automatic lifecycle delivery was a boundary mismatch in milestone 2, now corrected. Its report/evidence remains at MILESTONE_2_PRE_LIFECYCLE_CORRECTION.md and milestone-2-evidence.json; old input/delivery/event rows are retained, with no rollback or reclassification of processed account history.

## Observed, finalized and reconciliation policy

Confirmed blocks are stored as **observed** evidence with a distinct cursor. They never create account origins or lifecycle inputs. Finalized blocks use the RPC finalized commitment from both trusted sources and canonical parent-slot/previous-hash linkage from the explicit checkpoint; only then are origin/configuration effects projected and lifecycle observations parked for review. No invented N-confirmation approximation is used. See [Solana commitment definitions](https://solana.com/docs/rpc), [getBlock](https://solana.com/docs/rpc/http/getblock), [getBlocks](https://solana.com/docs/rpc/http/getblocks) and [transaction structures](https://solana.com/docs/rpc/json-structures).

Each pass scans at most 500 slots per commitment. A persisted scan cursor is separate from the last actual block head, so long skipped ranges can advance without inventing blocks. Both corroborating page receipts, the enumerated slots and the scanned interval are preserved in `chain_scan_pages`, including empty pages. The cursor advances after all blocks in the page commit; a crash midway retries the page and deduplicates its committed prefix. Raw acknowledgement, block projection and page advancement are intentionally distinct recovery points.

A pass handles finalized first, then re-enumerates provisional history from that finalized anchor. Replaced confirmed block versions remain stored as orphaned evidence. Finalized scanned ranges orphan obsolete observed candidates. A finalized contradiction, parent gap, decode failure, missing historical configuration or trust mismatch persists reconciliation evidence and a blocked reason. No automatic rewriting/rollback of existing account inputs occurs, including the earlier milestone lifecycle deliveries. Resolution needs operator review and a specified correction/backfill/rebuild procedure; no generic unblock switch is provided.

## Unsupported historical application

Configuration observations are retained even where the accepted evaluator cannot apply them historically. UpdateMarket and global pause changes insert `Input::ObservationBarrier` for existing indexed accounts. The canonical adapter returns an explicit unsupported error at that input; its processing cursor remains before the barrier. The indexer can continue preserving chain configuration and later observations. An account opened after a supported configuration prefix can use that origin snapshot, subject to accepted feed/source mapping and runtime validation. Existing accounts do not silently acquire replacement rules.

`Input::MarketConfigurationChanged` from milestone 1 remains blocked as well. This backend has added no evaluator config update, news pricing, feed-remap algorithm or replacement lifecycle engine. Claude's approved runtime-hosting design is upstream context only. A reviewed source export and compatible SDK re-pin are required before its future API can be consumed; see UPSTREAM.md.

## Local operation

Create a policy JSON from explicitly approved localnet endpoints/genesis/checkpoint, set the dedicated local database URL, then run:

```sh
cargo run -p setl8-chain-indexer --locked -- /absolute/path/to/POLICY.json
```

This makes one read-only pass. Repeat the same policy/network to resume; policy changes conflict with its persisted identity. It is not an auto-deployed daemon or a public API. Deployment attestation, real RPC credentials/transport integration, full initial history, operator trust approval, production supervision and finalized journal/publication reconciliation are remaining integration work. The vault keeper is not invoked or duplicated.

## Milestone-3 bounded local inspection and restore

The local CLI now offers `review NETWORK AFTER_SLOT AFTER_INDEX LIMIT` and `reconciliation NETWORK AFTER_EVIDENCE_ID LIMIT` with limits 1..100, stable keyset ordering and next cursors; see OPERATIONS.md. These are reads of existing observations/provenance/delivery state. They neither contact chain endpoints nor invoke lifecycle application. Operator metadata is lossless in JSON; embedded decoded effects/prior inputs retain their canonical schemas. No lifecycle application endpoint or automatic parked-event consumer was added.

The full PostgreSQL backup includes chain policies, raw RPC archives, observed/finalized heads, skipped scan pages, configuration/origin history, reconciliation evidence, immutable events/delivery receipts and the schema defining chain_lifecycle_review. Isolated restore compares all table/sequence and derived review fingerprints and leaves the source recordings intact. Copied run/lease state is historical; no job starts automatically. Restored synthetic chain evidence remains synthetic; backup verification does not establish deployed-chain identity/finality or supply the pending runtime lifecycle contract.

## Milestone-4 owner/admin read API

The authenticated loopback frontend API exposes account-filtered chain_lifecycle_review provenance to that account's actual stored trader owner or server-configured read admin, and global parked review/reconciliation only to read admins. It does not contact RPCs, alter commitment/status, grant lifecycle authority, consume parked observations or append inputs. Account origins remain explicitly recorded evidence with deployed compatibility unverified; publication finality and independent verdicts remain unavailable. See FRONTEND_API.md for pagination, identity and status contracts. The earlier correction and previously delivered evidence are preserved.
