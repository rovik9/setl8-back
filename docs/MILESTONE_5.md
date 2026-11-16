# Backend milestone 5: authenticated recorded-market history and candles

Implemented locally in `/Users/rovik/Documents/setl8-back` on `codex/execution-recovery-foundation`, original scaffold HEAD `6b15c50fd1d99193c5546494f5de5e951d2c72a7`. All implementation remains uncommitted/unpushed. The frontend and every other repository remain read-only references. This supplies the backend contract for historical chart gap 1 in the accepted frontend INTERFACE_GAPS.md; no frontend route/component was edited.

The aggregation/cutoff/work rules were stated before coding and are documented in [RECORDED_MARKET_HISTORY.md](RECORDED_MARKET_HISTORY.md). The final integration handoff is additive in [FRONTEND_API.md](FRONTEND_API.md#recorded-market-history-and-chart-data-milestone-5) and [frontend-v1.d.ts](../contracts/frontend-v1.d.ts). Separate validation evidence is [milestone-5-evidence.json](milestone-5-evidence.json).

## Implemented interface

Two wallet-authenticated, loopback GET routes reuse the existing gateway session, exact origin/Host, authorization, request/response limits and JSON error envelope:

```text
/v1/markets/{market}/history?stream=STREAM&from_ns=FROM&to_ns=TO&limit=100
/v1/markets/{market}/candles?stream=STREAM&from_ns=FROM&to_ns=TO&interval_s=60&limit=100
```

Responses are `api_version="1"`, `history_version="1"`, `format="setl8-recorded-market-history-v1"`. Every request explicitly selects one accepted market and one immutable recording stream. Source/feed identity and live_record_only versus synthetic_test purpose remain visible. All prices, timestamps, counters and intervals are exact decimal strings. Session checks happen on each page; market history has the same shared authenticated visibility as the earlier recorded-market API. No private account data or new operator/mutation route is exposed.

History uses existing semantically distinct immutable market_samples. Chart placement is source_ns: GMX provider updatedAt milliseconds converted to ns; HL receive ns with provider_time_ns=null under decision 54. Original source/receive/provider times and basis remain in the observations/references. Ordering is `(source_ns numeric,capture_seq,semantic_key bytewise)`, preserving deterministic ties without relying on surrogate database allocation order.

Candle intervals are **1, 60, 300, 900, 3600 seconds**, aligned to Unix epoch UTC boundaries. The requested range is half-open `[from_ns,to_ns)`. Open/close select first/last in that order; high/low use exact i128 comparisons with first-in-order tie selection. Candles contain distinct sample counts and provenance, without traded volume, trade counts, spread, bid/ask or exchange-executed-candle claims. Empty buckets stay absent. Partial boundary buckets expose their clipped sample window. No price interpolation or carry-forward occurs.

All candles/reads say recording_only=true, executable_quote=false and finalized=false. A mathematically complete bucket is not proven provider coverage. Live trading admission stays disabled and the production reorder policy remains unset.

## Cutoff, provenance and bounds

A repeatable-read transaction captures normalized-through N and raw-capture-through R, policy hash, database read-lineage UUID and envelope anchors at both boundaries. Only capture_seq<=N samples contribute. The normalizer already commits results/samples and cursor advancement together. No materialized candle model, new normalization writer/cursor, cache or rebuild/recovery service is introduced; the read is reproducible from immutable observations. The read transaction releases its connection before the final session-liveness check.

Opaque next_cursor binds route kind, stream, market, range, interval and prefix; every continuation revalidates the scope/anchors/session. limit may change within 1..100. observation_cursor permits `/history` inspection from the beginning of exactly the candle's cutoff, even after a delayed sample has arrived. Open/high/low/close references retain capture/semantic identity, exact times/basis, raw/envelope hashes and GMX metadata evidence. Missing/changed lineage/prefix requires 410 resync; an ahead cutoff returns 409; malformed or mismatched scope returns 400. Tokens are not credentials or signed provider attestations.

Fresh requests can include later captures/normalization with earlier source times, changing old candles. A fixed-cutoff page does not absorb them. No immutable market-candle finality, provider-time watermark or trading late-admission policy is inferred.

Limits are seven days, 2,000 intersected candle bucket positions, 10,000 distinct price inputs across the whole range, 100 returned points/page, two-second SQL statements and the existing eight-second/256-KiB handler/response bounds. Excess price-input work returns 422 history_work_limit without partial-input OHLC. A coarser interval/page size does not evade the input limit. These route URIs additionally cap at 4,096 bytes and cursor strings at 2,048 characters.

Receive-window diagnostics are explicitly independent of provider-time chart coverage. At most 5,000 raw receipts plus lookahead are inspected under the same cutoffs and numeric receive-time window, with candidate/semantic-duplicate/pending/issue/gap counters and up to 32 evidence references. Counts identify the inspected prefix. A truncated scan reports scan_complete=false, unknown uninspected count and its inspected-through receive/capture pair; it does not block an otherwise valid chart or imply full-window counts. Omitted evidence within the inspected prefix is counted separately. Coverage stays incomplete/unknown regardless of diagnostic scan completion.

Additive migration **0012_market_history_indexes.sql** adds expression indexes for source-time and receive-time range access. It rewrites no evidence and adds no read-model data. Index usability was checked against the isolated fixture; production physical scan/throughput/capacity is not certified. The source database was **not migrated** as part of validation. Its normal reviewed local build/start procedure can apply the additive migration explicitly; no source reset/restore or service restart was performed.

## Checks actually performed

`python3 tools/milestone5_validate.py` passed after the final implementation changes. It initializes a **new separate PostgreSQL data directory**, binds only 127.0.0.1:55449, creates disposable fixtures and stops only its own cluster. All new history tests refuse the source URL and require an explicit fixture setting. Relevant existing test-only helpers now support this guarded isolated URL; existing production executable URL rules are unchanged. M4 test artifacts are redirected into the new run directory, preserving earlier evidence.

- **68 distinct passing Rust tests: 54 standard and 14 isolated database tests.** Standard workspace checks include the new three arithmetic/range tests, previous canonical execution/signature/refusal tests and the accepted runtime inline tests. Database checks comprise three new history HTTP groups plus four auth/account HTTP, two execution/recovery, two market recording/admission and three chain/lifecycle/configuration groups.
- **Six Python tests and eleven Git-guard self-tests** passed. Package-scoped formatting and locked workspace/all-target Clippy with warnings denied passed.
- New actual-loopback HTTP tests verify exact large e18 OHLC, timestamp boundaries/ties/out-of-order input, semantic deduplication, gap/pending evidence, empty and clipped ranges, missing HL provider time, explicit stream/market/purpose isolation, fresh-cutoff changes, stable history/candle pages through appends and later normalization, old-cutoff observation inspection and empty-cutoff replay.
- HTTP request tests cover anonymous/revoked sessions, wrong origin, unknown/invalid parameters/markets/streams, page/range/bucket/cursor limits, 414 oversized URIs, the unchanged 413 oversized POST body guard, changed-lineage 410 and ahead-cutoff 409. Two separately constructed gateway applications/pools recompute the same fixed page without a materialized store. This is application/connection recomputation, not a claim of hosted failover.
- Dense isolated fixtures are generated by the accepted normalizer and bulk-persisted only in the disposable cluster: **10,001 distinct inputs** reject a partial candle request; a narrower window returns **1,000 exact samples**. **5,001 receive receipts** produce a bounded, explicitly truncated diagnostic scan. The normalizer/provider-shaped/chain fixtures remain labeled synthetic; no provider or deployed-chain endpoint was called for this milestone.
- Relevant existing regressions prove actual trader-signature verification, owner/admin isolation, canonical reconstruction, live-recording admission refusal, parked lifecycle behavior and unsupported configuration barriers. No signing/submission/verdict/Live lifecycle behavior is introduced.
- Accepted source checks passed for all **57 runtime files and 294 SDK files**, content aggregates, immutable archive and accepted pins. Earlier M1/M2/lifecycle-correction/M3/M4 report/evidence hashes remain unchanged. No re-export, canonical patch or pending API workaround occurred.
- **TypeScript declaration compilation passed** with `--noEmit --strict --incremental false`, using the already installed compiler in the read-only frontend node_modules. No frontend build/source/generated file was written. All 28 gateway route paths are covered by the additive declarations. Python helper compilation, Markdown link validation, `git diff --check` and backend `graphify update .` AST maintenance passed; no semantic API cost.

This is not the old `tools/check.sh database` run against the source. The validator runs `tools/check.sh` for standard checks and explicitly selects isolated relevant DB groups. M3 standalone supervision/continuous-WS DB groups, historical source crash/backup/restore drills and the M4 reset smoke helper were **not run** in this milestone. No source seeding, reset/restore, migration, lineage reset, auth revocation or source stop was performed. cargo-deny/gitleaks remain unavailable locally, and hosted CI, real-wallet browser integration, frontend rendering and deployed-chain integration were not exercised.

## Source preservation and local services

Before/after source queries used `default_transaction_read_only=on` and a repeatable-read read-only transaction. Row fingerprints verify that **10,899 pre-existing rows across 15 account/recording/evidence tables** retained their original immutable content, including account origins, ordered inputs/results, journal payloads, publication attempts, raw blobs/receipts, normalization/sample rows and chain/observation evidence. The running application may append new rows independently; the check preserves the complete old subset rather than treating legitimate concurrent progress as a reset. No source authentication/session table was changed by validation.

The original `.local/postgres/data` cluster on 55438 was already running (PID 94665 at inspection) and was deliberately left running. No pre-existing gateway or frontend service was restarted or stopped. Started for validation: the isolated PostgreSQL cluster on 55449 and temporary loopback HTTP/SSE/RPC fixture servers inside test processes. The fixture PostgreSQL cluster and test processes are stopped at completion; its unique data directory and logs remain preserved under `.local/m5/`. All intermediate runs use distinct directories; the separate evidence summary identifies the final run and exact hashes. No recurring automation was created.

## Reproduce and integrate

From the backend root, with PostgreSQL 15 binaries available (override SETL8_PG_BIN if needed):

```sh
python3 tools/provision_sdk.py --check
python3 tools/milestone5_validate.py
node /Users/rovik/Documents/setl8-front/node_modules/typescript/bin/tsc \
  --noEmit --strict --incremental false contracts/frontend-v1.d.ts
```

The validator refuses an occupied fixture port; it never takes over an existing cluster. It requires the existing source to be reachable for **read-only** preservation checks. The source and isolated fixture use different ports/data directories. The new fixture setting is validated before any test migration/fixture write.

Preparing a reviewed local source-backed gateway build later uses the ordinary explicit additive migration/build/serve commands; these are handoff commands, not source actions performed here:

```sh
cargo build -p setl8-gateway --locked
SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local \
  target/debug/setl8-gateway migrate
SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local \
  target/debug/setl8-gateway serve config/gateway-local.json
```

Coordinate any occupied gateway listener with its existing operator; this milestone does not terminate it. Authenticated frontend calls keep credentialed fetch and the configured Origin. There is no need for new keys, SDK encoding, a broker or a candle rebuild. No frontend consumer was edited or claimed integrated.

## Remaining limitations and origin handoff

Dense long ranges must be narrowed/split; there is no materialized downsampling or retention service. Diagnostic truncation and unknown coverage must remain visible in the frontend. Fresh cutoffs may revise earlier buckets; no quote execution or candle finality is approved. Actual frontend chart rendering, real browser/wallet compatibility, hosted/load testing and production API operating limits remain future integration checks.

The single reviewed combined runtime candidate and compatible SDK handoff remain required for pending historical config/full outcomes/checkpoint/retention/lifecycle APIs. Existing live admission, configuration barriers, operator-only lifecycle, independent verifier and vault keeper boundaries are preserved. No purchases, resets, scaling, payouts, Live behavior, transaction submission, deployment, remote repository, commit or push was added.

**Compact origin handoff:** Backend milestone 5 supplies authenticated GET `/v1/markets/{market}/history` and `/candles` with required stream/from_ns/to_ns, candle interval_s in 1/60/300/900/3600 and optional limit/cursor. Exact e18 prices/ns timestamps remain strings; source_ns means GMX provider time versus explicitly absent-provider-time HL receive time. Integer OHLC is over immutable distinct recorded samples, deterministic ties, empty buckets absent and boundary clipping explicit. next_cursor retains the raw/normalization cutoff; observation_cursor replays its exact observation input range. All data is recording-only/non-executable/non-finalized, with separate bounded receive-axis gap/dedup/pending diagnostics and unknown coverage. Limits: seven days, 2,000 bucket positions, 10,000 price inputs, 100 points/page, 5,000 inspected diagnostic receipts with explicit truncation. Additive typed/frontend handoff is FRONTEND_API.md, RECORDED_MARKET_HISTORY.md and contracts/frontend-v1.d.ts; index-only migration 0012 is supplied but not applied to source here. Validation passed 68 Rust tests, six Python tests, eleven guards and strict no-emit declarations, entirely in disposable fixtures plus read-only source preservation checks. All 10,899 pre-existing immutable source rows and accepted runtime/SDK/evidence pins were preserved. Source services were left as found; temporary fixture services stopped. No frontend/other-repo edit, reset/restore, trading/lifecycle workaround, real key, transaction, deployment, commit or push.
