# Backend market-data recording, milestone 2

This is the backend's recorder and normalization boundary. The independent verifier retains its own recorder. The owner selected **record live data; defer live trading admission until measurements**. All executable provider streams have `purpose=live_record_only`, `live_admission=disabled` and `reorder_window_ns=null`. No capture command starts an account worker, appends live samples, advances a trading clock or chooses a production delay.

## Accepted source and normalization contract

The catalog is read directly from the unchanged accepted `vendor/lev/config/launch.json` (SHA-256 `a498c609e06a9980ef890f9e1cb1a0ad73c7974e8fe63f08bfe51e9cd15a3b1e`). Source numbers, symbols, market IDs, feed IDs and maximum ages come from it; SDK feed-ID derivation is checked. The launch catalog has 21 markets: nine GMX source-2 unsigned feeds and twelve Hyperliquid source-4 unsigned feeds. No FX inversion, signed source-3 fallback, provider blend or replacement trading price is introduced. Decisions 43/46/49/50/54/55 and the accepted `handover/gmx-spec.md` / `oracle-sources.md` determine the source behavior.

| Provider | Captured API | Price and exact conversion | Time |
| --- | --- | --- | --- |
| GMX | `/tokens` and `/prices/tickers` on the accepted Arbitrum hosts | Match exact launch symbol and token address to archived `/tokens` metadata. With token decimals `d`, USD is raw divided by `10^(30-d)`. Compute `floor((minPrice + maxPrice) * 10^18 / (2 * 10^(30-d)))` with checked integer arithmetic; the implementation rearranges powers without a floating conversion. | `updatedAt` must be positive integer milliseconds; multiply by 1,000,000 with overflow checks. Preserve original response, including its separate `timestamp`; do not substitute that field. |
| Hyperliquid | `activeAssetCtx` WebSocket for each `xyz:` launch coin; separately identified `metaAndAssetCtxs` REST capture for the `xyz` dex | Only exact decimal-string `oraclePx`, scaled to e18. No mark, mid or last-trade fallback. Exponents, JSON floating prices, negative/zero values, overflow and more than 18 fractional digits reject explicitly. | These responses have no provider timestamp. Store `provider_time_ns=null`, `timestamp_basis=receive_time_decision_54_provider_time_absent`, and use local receive nanoseconds as the effective source time under accepted decision 54. This cannot measure provider-to-backend latency. |

GMX markets: BTC, ETH, SOL, GOLD, SILVER, WTIOIL, BRENTOIL, SPY, QQQ. Hyperliquid markets: xyz:JP225, xyz:KR200, xyz:AAPL, xyz:AMD, xyz:AMZN, xyz:GOOGL, xyz:META, xyz:MSFT, xyz:NFLX, xyz:NVDA, xyz:PLTR, xyz:TSLA. Canonical runtime conversion/validation still applies to any later admitted sample. Normalized rows are candidates, not evidence of evaluator acceptance.

Current primary API references: [Hyperliquid subscriptions and activeAssetCtx](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/subscriptions), [GMX API overview](https://docs.gmx.io/docs/api/overview/). Price scaling follows the accepted local GMX specification and archived token/ticker responses, rather than interpreting unrelated market-status or oracle-decimal fields.

## Durable order and evidence

`setl8-observation::Archive` owns a PostgreSQL stream order `(stream, capture_seq)`. A locked stream row allocates the sequence and commits the immutable raw body, capture envelope and request key atomically. Retrying the same key/content returns its original sequence; conflicting content fails. The body SHA-256 deduplicates storage while each receipt remains identifiable. The envelope also has a content hash. Stream identity, kind and recording policy are immutable after registration. Raw rows/blobs and normalization evidence have mutation-rejection triggers; hashes are verified when read. These are application/database integrity checks, not attestation against a privileged database operator.

A capture preserves endpoint, request JSON, status, selected public response headers, transport kind, start/receive nanoseconds, exact response body bytes, body hash and transport error. Source/feed identity and any provider source time are carried in the normalization result together with the raw hash and GMX metadata capture/hash. HTTP redirects are disabled and normal TLS verification is enabled. Response bodies/messages are limited to 8 MiB. A failed/oversize/partial HTTP read is recorded with an explicit transport error; its partial body is never treated as a successful complete response. No authorization headers or URL secrets are supported.

The normalizer resumes the durable raw prefix under a transaction and records a result for every capture, including parse errors, per-market failures and transport-gap markers. It advances the normalization cursor in the same transaction as those results/candidates. A crash after raw acknowledgement but before normalization is recoverable. Candidate order within one multi-market response is accepted launch order; capture order is actual SQL receipt order. Neither is being designated the future trading admission order.

GMX candidates with the same feed, source timestamp and value deduplicate semantically; their original raw receipts remain. Same-timestamp different-price data remains visible as a conflict. HL frames have neither a provider sequence nor a provider timestamp: an identical price at a new receive time is retained as a distinct observation, because a duplicate cannot be proven. No change to the evaluator's stale-on-last-price-change rule is inferred from repeated receipts.

## Reconnects, gaps and late data

Every session/reconnect has a durable generation and a start marker recording unknown prior coverage. HL subscribes all twelve launch coins, sends pings, times out silence and reconnects with bounded exponential backoff. Disconnect/end markers preserve the last captured frame and explicitly unrecoverable interval coverage. Subscription-send failure also reconnects. Text payloads, including subscription/control replies, are preserved; unsupported binary payloads are archived exactly and produce an error. Generic connection/close markers record a coverage gap; this milestone is not a packet-level recording of the TLS handshake, close reason or ping/pong frames. HL REST snapshots do not fill WebSocket gaps or recreate historical ticks.

GMX tries only the three accepted primary/fallback hosts and records every attempt. A 403/429 produces explicit throttle evidence and does not immediately evade the limit through another host. Numeric Retry-After and bounded backoff are used; other Retry-After forms use the default backoff. The periodic command requires an explicit operator-selected capture interval. That interval is a recording parameter, not a trading or aggregation policy. HTTP failure bodies, malformed data, missing assets, bad clocks, disconnects and unknown coverage produce durable evidence; there is no fabricated/interpolated price or claim that an interval contains all updates.

All live data, including timestamps behind a previous capture, stays in this recording path. Diagnostics count provider timestamp regressions, same-time conflicts/repeats and cross-market source-second regressions. They do not silently restamp or reorder captures. Production reorder duration, watermark/flush policy, acceptable feed quality, cross-provider merge order and treatment of late data after a second closes remain unset pending representative measurements and owner review. The short checks in `milestone-2-evidence.json` do not settle those questions.

A separately guarded synthetic-test connector exercises the existing ordered account path. `register_test_delivery` refuses live-recording streams. For synthetic streams only, it validates immutable account/feed identity, appends supported `Input::Sample`/`Gap` with cursor/delivery evidence in one SQL transaction, and blocks further delivery on a regression, conflict, uncovered transport gap or late input. No synthetic data is relabeled as live evidence and no synthetic fail-closed policy is enabled for live trading.

## Local commands and export

Provision the SDK and start the dedicated database as described in README.md. Set `SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local`. The commands refuse another database URL.

```sh
cargo run -p setl8-ingestion --locked -- http-once my-http-recording
cargo run -p setl8-ingestion --locked -- http-record my-periodic-recording 60 5000
cargo run -p setl8-ingestion --locked -- ws-record my-ws-recording 60
cargo run -p setl8-ingestion --locked -- normalize my-ws-recording
cargo run -p setl8-ingestion --locked -- measure my-ws-recording
cargo run -p setl8-ingestion --locked -- export my-ws-recording .local/archives/my-ws-recording
```

`http-record` takes duration seconds (1..3600) and interval milliseconds (1000..300000); `ws-record` takes 1..3600 seconds. Transport operations can finish after the requested capture interval within their timeouts. Reusing a stream preserves earlier captures and adds a session; changing its registered policy fails. An external scheduler can invoke bounded recording sessions, each with explicit session evidence; hosted supervision, metrics and retention/release automation remain future work.

Export takes a repeatable-read prefix and writes exact content-addressed `.bin` files and `manifest.json` with stream policy, capture envelopes/sequences and a captures aggregate hash. Writes are fsynced and existing content must match; symlink destinations are refused. It is a local export, not a public archive, 24-hour release service or independent verifier recording. Raw SQL retention is currently unbounded; backup/replication and measured retention remain deployment work.

## Milestone-3 operations

The foreground supervisor, expiring stream ownership, bounded pending captures/backlog, bounded normalization batches, restart recovery, health/metrics and consistent measurement report are documented in OPERATIONS.md. The supervisor permits a bounded run up to 86,400 seconds without deliberately reconnecting at hour/tail boundaries. Legacy collection commands retain their 3,600-second limit; their writes/normalization are refused while an active supervisor owns the stream. This guard changes operating authority only, not price normalization or evaluator admission.

`setl8-ingestion report STREAM` reports a fixed durable prefix with transport/purpose separation and real timing availability. New timing sidecars record result insertion inside the committed normalization transaction. Older timing is absent, never reconstructed from receive time. Session restart uncertainty includes the previous durable transport receipt when available; it is not backfilled price coverage. Duration ceilings avoid adding an artificial one-second tail session. None of these parameters chooses a trading delay or late-admission rule.

New exports use streaming v2 with explicit envelope hashes and complete-directory publication; old v1 exports remain unchanged/verifiable within their documented size limit. A raw archive is separate from full SQL backup/restore. Run/operator states, normalization results/cursors and chain evidence are preserved by the logical backup/isolated restore procedure, with separate local fault journals retained on the host. No retention/compaction is enabled.

## Milestone-5 recorded chart reads

Authenticated `/v1/markets/{market}/history` and `/candles` now read distinct immutable recorded samples from an explicitly selected stream under fixed raw/normalization cutoffs. Chart placement follows the original source_ns contract (GMX provider time; HL receive time with absent provider timestamp). Exact integer OHLC is a display aggregate of recorded samples, with stable ties, empty intervals left empty, clipped boundary ranges and provenance. No capture, normalization, source merge, price selection for trading or existing deduplication rule changed.

The interval set is 1/60/300/900/3600 seconds. Range/input/page/SQL bounds are explicit; excessive price-input work rejects the request rather than returning partial OHLC. Receive-window diagnostics are separately capped and labeled when truncated, so raw traffic from other markets does not silently become chart ticks or coverage. New arrivals beyond a fixed cutoff may revise old candles in a fresh query; finalized and executable remain false. See FRONTEND_API.md and RECORDED_MARKET_HISTORY.md. Migration 0012 adds only expression indexes; no materialized model, historical rewrite, rebuild or source reset is introduced.
