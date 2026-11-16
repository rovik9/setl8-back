# Local recording operations, milestone 3

This runbook operates the accepted GMX/Hyperliquid recording adapters. Live trading admission remains disabled and the production reorder window remains unset. Scheduling, ownership, backlog and retry settings are operational parameters. They do not advance evaluator time or select trading prices. Lifecycle observations remain parked for explicit operator review; configuration barriers and the accepted runtime/SDK sources are unchanged. No broker is used.

## Build and database

Run commands from the backend repository root. Requires the accepted Rust toolchain, Python 3 and PostgreSQL 15 client/server tools. The local installation used here is PostgreSQL 15.17. Override SETL8_PG_BIN with its binary directory when needed.

```sh
python3 tools/provision_sdk.py
cargo build -p setl8-ingestion --bins --examples --locked
tools/local-postgres.sh start
export SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local
export SETL8_TEST_DATABASE_URL="$SETL8_DATABASE_URL"
target/debug/setl8-ingestion migrate
```

Recording and control commands refuse a different database. Only read-only `verify-db` additionally permits isolated `setl8_back_restore_<digits>` databases on the same loopback port. No new HTTP surface is added: these are local CLI controls and bounded reads. The existing gateway remains loopback-only; production authentication, remote administration and public archive release remain unfinished.

## Start, inspect and stop

Run the supervisor in a terminal. It stays in the foreground and stops at its configured duration, on Ctrl-C, or after an explicit stop request. Shell backgrounding is optional operator process management; no daemon, launch agent or recurring automation is installed.

```sh
mkdir -p .local/logs
target/debug/setl8-ingestion supervise my-run my-stream config/recording-local.json \
  > .local/logs/my-run-result.json 2> .local/logs/my-run-events.jsonl
```

In another terminal with the same database variable:

```sh
target/debug/setl8-ingestion status my-run
target/debug/setl8-ingestion metrics my-run
target/debug/setl8-ingestion events my-run 0 50
target/debug/setl8-ingestion local-events my-run 0 50
target/debug/setl8-ingestion stop my-run
target/debug/setl8-ingestion status my-run
```

`stop` durably requests shutdown; its receipt does not claim the recorder has stopped. Inspect state/ownership, wait for the foreground process result and check its exit status. A dead or expired process cannot acknowledge graceful shutdown. A run is a persistent identity bound to one immutable stream/configuration. Restart the same command after release or expiry to resume the same run under a new ownership epoch and new source sessions. An intentional configuration change needs a new run ID. A stopped run can be explicitly restarted with its original configuration; that clears its previous stop request.

Two producers run concurrently: sequential GMX/HL REST polling, and HL WebSocket recording. A third task normalizes bounded SQL batches. The main task renews ownership and handles shutdown. Each producer waits for its capture's SQL commit before proceeding, so there is **no in-memory event queue** and at most two pending application captures (one per producer), each limited to 8 MiB. Normalization results are acknowledged independently after their transaction. PostgreSQL's raw prefix is the durable backlog.

## Ownership, pressure, restart and faults

A stream row lock serializes ownership acquisition and capture/normalization decisions. A holder/epoch/DB-time lease is checked before raw writes and before result commits. Another supervisor cannot acquire an active lease. Acquisition after release/expiry increments the epoch; the old holder cannot renew, normalize, commit a capture or release the new holder's lease. Legacy collector/normalizer commands also refuse writes while an active supervisor owns their stream. Reads and consistent exports do not require ownership.

Ownership changes and episodes are persisted. An expired episode's end timestamp records when takeover detected expiry, not the actual process-death or disconnect time. Source session generations, SQL capture sequence, run ID/epoch, request key and raw/envelope hashes identify different aspects of the trace. Capture sequence is the SQL recording order; source session generations do not define a trading order.

At the backlog threshold, a pending capture releases the stream lock and waits, allowing the normalizer to progress. Collection then pauses through synchronous backpressure; a WebSocket's remote/network buffer can disconnect or lose coverage while reads are paused. Backpressure events and any subsequent disconnect/restart preserve that uncertainty. No missing prices are synthesized. During requested shutdown, the at-most-two already pending captures may commit beyond the normal backlog threshold; control/gap markers are also allowed. The final bounded drain processes up to 256 entries with a time budget of min(heartbeat_ms, 2000) milliseconds. Excess acknowledged backlog remains for the next process.

Capture storage has at most three attempts for SQL errors, reusing the same key/body/envelope. Retry delays are 250 and 500 ms; the database pool acquisition timeout is three seconds and capture/normalization statements have a two-second timeout. Lost commit responses are retried idempotently. HTTP requests retain their 15-second timeout and approved-host behavior. GMX 403/429 responses are recorded; numeric Retry-After is bounded to 1..300 seconds, with exponential fallback. HL disconnects, subscription-send failures and connect failures reconnect with bounded backoff; pings/silence handling retain the existing adapter's settings.

The supervisor stops on loss of ownership or unrecoverable storage/normalization task failure. It does not repeatedly steal/reacquire authority in the same process. Restart explicitly after database recovery and lease expiry/release. That adds session/coverage evidence and resumes every acknowledged unnormalized raw entry. Provider timestamps are never restamped to fill downtime. Reported restart uncertainty spans from the preceding durable transport receipt through the first subsequent valid observation where that history is available.

Graceful shutdown checks the stop flag before every WebSocket read (including during continuous traffic), signals producers, keeps renewing the current valid lease while they finish, and bounds that wait by shutdown_grace_ms. A stuck transport is cancelled after the grace interval; the persisted stop gap/result explicitly says unacknowledged in-flight coverage is unknown. Acknowledged SQL data remains durable regardless of a cancelled client future. If PostgreSQL cannot persist the stop marker/release, the process exits with an error and reports `durable_shutdown_recorded=false`; it never reports an uncommitted prefix as acknowledged. The lease then expires. There is no replicated-durability/failover claim.

Structured stderr logs contain trace IDs, epochs, capture sequences/hashes, byte counts, progress and generic fault codes; raw bodies and secrets are omitted. Material faults/backpressure/shutdown events also go to fsynced `.local/recorder-events/<run-id-sha256>.jsonl`, independently of database availability. Local pulses under `.local/recorder-heartbeats/` support process inspection. These local operational files are not provider capture acknowledgements and are not included in the PostgreSQL-only backup; retain them separately when preserving outage diagnostics.

## Health and bounded inspection

```sh
target/debug/setl8-ingestion runs '' 50
target/debug/setl8-ingestion streams '' 50
target/debug/setl8-ingestion events my-run 0 50
target/debug/setl8-ingestion local-events my-run 0 50
target/debug/setl8-ingestion archives 0 50
target/debug/setl8-ingestion reconciliation MY_NETWORK 0 50
target/debug/setl8-ingestion review MY_NETWORK -1 -1 50
```

All pages enforce limit 1..100. Runs/streams use a lexical after-ID; SQL events, reconciliation and archive operations use an after-row-ID. Review uses the last returned `(slot,event_index)` within the selected network. Local journal pages use the returned byte offset and reject non-boundary cursors. Reuse `next_after`/`next_byte_offset`; ordering is stable under later appends. Review returns complete decoded provenance and prior delivery state without applying anything. There is no lifecycle application endpoint or automatic review consumer.

`status`/`metrics` distinguish inspector process alive, database reachable, a recent local recorder pulse, current stream ownership, persisted/effective run state, observed provider transport state and age, raw counts/bytes, capture/normalization cursors, backlog/threshold/trend, latest progress samples, last capture and last issue-free price-bearing normalization. A stale state from a previous epoch is not active connectivity. A recent successful HTTP response or WebSocket text is transport evidence; malformed/no-price data can still fail normalization. `trading_ready=false` and `coverage_complete=false` are always explicit. If the database is down, status returns database_reachable=false, ownership=unknown and the local pulse instead of calling that readiness.

Counters in durable reports cover sessions/restarts, connection failures/disconnects, gap evidence, throttles, parse/missing-market issues and timestamp diagnostics. Ownership/progress history is in SQL events/episodes and progress samples; storage faults remain available in the local journal while SQL is unavailable. Metric dimensions are fixed provider/transport names and accepted market IDs; run IDs, capture IDs and hashes are trace fields, not unbounded metric-label dimensions. New operator metadata uses decimal strings for wide values; embedded canonical payloads and operational config retain their original schemas.

## Reproducible measurement reports

```sh
target/debug/setl8-ingestion report my-stream > .local/my-stream-report.json
```

The report reads a repeatable-read SQL prefix, records both capture and normalization boundaries, and processes pages of 128 captures. It separates purpose (`live_record_only` or `synthetic_test`), GMX HTTP snapshots, HL HTTP snapshots, HL WebSocket observations and internal/synthetic transport. It includes counts and first/last receive time per market/transport, markets never seen, provider timestamp availability/basis, genuine provider-to-receive lag, normalization timing/unknown counts, regressions/repeats/conflicts, receive-clock regressions, within-transport cross-market-second regressions, missing/ambiguous data, session/disconnect/throttle evidence and unknown-coverage intervals. It never chooses a cross-transport execution merge or late admission policy.

Lag measurements are integer nanoseconds with count/min/max/mean-floor and fixed signed histogram bounds. Negative values remain visible for clock diagnostics. HL provider-to-receive lag is null when provider time is absent; receive time is not an independent provider timestamp. Capture-to-normalization timing uses the database result-row insertion timestamp inside its committed transaction, excluding the commit-ack roundtrip. Old normalization timing is absent, not backfilled. A normalization issue is durable processing of an invalid capture, not a fabricated price.

Reports include at most 100 run/episode details and 256 interval details, with omitted interval/episode counts. Every capture still contributes to aggregate counters; first/last times are actual durable receives, not guaranteed complete coverage. Open intervals are right-censored at the observed report boundary. Initial coverage before the first durable observation is unknown. HTTP snapshots do not reveal intervening ticks. Session restart counts include process restarts as well as transport reconnects. Neither short recordings nor extrapolated byte rates certify full-session quality, reorder windows or launch capacity.

## Export and verification

```sh
target/debug/setl8-ingestion export my-stream .local/archives/my-stream-prefix-1 \
  > .local/my-stream-export.json
target/debug/setl8-ingestion verify .local/archives/my-stream-prefix-1 EXPECTED_MANIFEST_SHA256
# Without the expected hash, this checks internal consistency only:
target/debug/setl8-ingestion verify .local/archives/my-stream-prefix-1
target/debug/setl8-ingestion archives 0 50
```

New exports are `setl8-raw-observations-v2`: a fixed repeatable-read complete raw prefix, content-addressed `.bin` files, streaming `captures.jsonl` with original request keys, explicit typed-envelope hashes and raw hashes, plus a manifest/sidecar and aggregate SHA-256 over exact JSONL bytes (including newlines). Each file is fsynced. The complete staging directory is verified and atomically renamed to the destination, with directory fsync. SQL records export status and the completed manifest hash. Verification records status when the dedicated database is available; offline verification still works and explicitly reports when that operation was not recorded in SQL.

Use a new destination for a later prefix. An existing valid identical prefix verifies/idempotently returns; another boundary/policy is refused. A failed export retains its incomplete staging directory and never publishes a complete destination. Missing/truncated manifests, capture sequence gaps, missing/corrupt bodies, envelope/aggregate mismatch and unsafe file paths/symlinks fail verification. Supplying the expected hash anchors verification to a separately retained value; a self-consistent manifest alone is not independent authentication. Legacy v1 exports remain verifiable within their 16 MiB/25,000-entry manifest limit; new v2 export/verification streams entries instead of accumulating an unbounded manifest array.

A raw archive does not include SQL cursors, normalization results, policies outside its stream, ownership, account history or chain review state. It is evidence export, not full-state restore. There is no raw-archive import that silently reconstructs operational state.

## Disk usage and full PostgreSQL backup/restore

```sh
target/debug/setl8-ingestion disk > .local/disk-before.json
# Record for a bounded period, then take another snapshot:
target/debug/setl8-ingestion disk > .local/disk-after.json
target/debug/setl8-ingestion growth .local/disk-before.json .local/disk-after.json
```

Disk inspection returns PostgreSQL database size/per-relation sizes and default archive/backup/local-journal artifact sizes. Database size excludes cluster-wide WAL; `du -sk .local/postgres .local/archives .local/backups` separately measures the dedicated cluster (including WAL/isolated restores) and artifact trees. Those sizes overlap and must not be summed with the database gauge. Custom artifact directories require separate measurement. The growth command compares actual database sizes; report byte rates measure referenced capture bytes, including repeated bodies, and differ from deduplicated/physical storage growth. No automatic deletion, retention, compaction or capacity limit is inferred.

Stop recording runs and wait for release/expiry before this local backup drill. The tool also refuses any active recording lease and compares source state before/after the consistent pg_dump snapshot to detect concurrent legacy/indexer writes.

```sh
python3 tools/recording_backup.py backup .local/backups/my-backup
python3 tools/recording_backup.py verify .local/backups/my-backup
python3 tools/recording_backup.py restore .local/backups/my-backup setl8_back_restore_20261025_1
SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_restore_20261025_1 \
  target/debug/setl8-ingestion verify-db
```

`backup` first verifies every raw/envelope hash, contiguous raw/normalization prefixes and deterministic normalization. It records full application-table and sequence fingerprints plus derived lifecycle-review fingerprints, then writes a custom-format dump and hashed manifest. Incomplete/changed-source backups lack a complete manifest. `verify` checks manifest/dump hashes; `restore` refuses the original or any existing target, permits only a new `setl8_back_restore_<digits/underscores>` database, restores in one transaction, compares all table/sequence/review fingerprints, reruns read-only raw/normalization verification, and proves the original source remained unchanged. It saves a separate restore verification result. Copied lease/run state is historical; no recorder or evaluator process starts on restore.

The isolated restore database, source recordings, backup and verification evidence remain on disk. Stop the dedicated cluster after inspection with `tools/local-postgres.sh stop`; this stops temporary database processes without deleting either database. These commands demonstrate local logical backup/restore, not replication, point-in-time recovery, off-host backup, production credential management or hosted failover. Keep source-only SDK/runtime artifacts separately, and separately retain local fault journals/stdio logs if their host diagnostics are needed.

## Defaults and provisional choices

`config/recording-local.json` and `setl8-ingestion defaults` agree. Configuration is strict and immutable per run ID.

| Setting | Default | Rationale / bound |
| --- | --- | --- |
| duration_secs | 3600 | Foreground bounded run; permitted 1..86400 seconds |
| http_interval_ms | 5000 | Explicit snapshot recording cadence; permitted 1000..300000 ms |
| lease_ms / heartbeat_ms | 30000 / 2000 | Local fault-detection margin; lease 10000..120000 ms, heartbeat >=100 ms and < lease/3 |
| max_backlog | 1024 | Bound raw capture admission to the durable unnormalized queue; permitted 8..100000 plus bounded shutdown/control evidence |
| normalization_batch | 32 | Limit work per normalization pass; permitted 1..256 |
| normalization_interval_ms | 200 | Local catch-up/polling cadence; permitted 20..5000 ms |
| shutdown_grace_ms | 20000 | Allows bounded HTTP completion; permitted 1000..30000 ms, then explicit cancellation/uncertainty |

All are provisional local operating choices. SQL authority/fencing and immutable evidence are correctness boundaries; these numbers are not product policies, SLAs, trading delays, source-quality acceptance thresholds or launch-capacity claims. No pending canonical checkpoint/retention/outcome/lifecycle/config API is implemented.

Controlled validation commands:

```sh
tools/check.sh database
python3 tools/supervisor_recovery_drill.py
```

The second command uses only labeled synthetic fixtures and the dedicated local database, intentionally kills a recorder and abruptly restarts that cluster, then verifies acknowledgements/recovery. It does not contact providers or deployed-chain endpoints. Do not run that failure drill alongside recordings you intend to keep continuous.

## Milestone-4 authenticated frontend inspection

The recording CLI and its trusted local operator boundary remain as above. The loopback gateway now adds wallet login, owner/admin account reads, bounded market recording reads and admin-only recorder/reconciliation/lifecycle review endpoints; see FRONTEND_API.md. It adds no HTTP recorder control, configuration, hold/release or lifecycle application route. Only minimal process health is public; readiness is an authenticated admin read. Default admins are empty and local tests inject disposable public identities. Existing M1/M2/M3 reports, raw archives, backups and restore evidence remain historical and unchanged. New auth/revision tables are ordinary backend SQL state; older backups predate them. Before serving a deliberately restored older read lineage, stop the gateway and reset its read lineage and revoke restored authentication as documented in FRONTEND_API.md. The M4 auth/session tables contain sensitive session-token hashes/browser bindings and need appropriate database/backup access controls; no browser cookie or private key is written into tracked evidence.
