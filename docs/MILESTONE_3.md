# Backend milestone 3: supervised recording, visibility, measurement and restore

Implemented locally in `/Users/rovik/Documents/setl8-back` on `codex/execution-recovery-foundation`. HEAD remains original scaffold `6b15c50fd1d99193c5546494f5de5e951d2c72a7`; all work is uncommitted/unpushed. Earlier milestone reports and evidence remain intact. No other repository, canonical vendor source, accepted runtime/SDK manifest or SDK source changed. No re-export, real key, transaction, deployment, paid resource, PR or recurring automation was introduced.

This milestone operates independently of the pending combined runtime candidate. Lev remains the launch product. Live market-data admission is disabled and the production reorder window remains null. Finalized lifecycle observations remain parked for explicit operator review; ordinary indexing appends no Held, PassRequested, PassResolved, PhaseStarted or Ended. Unsupported ObservationBarrier and MarketConfigurationChanged behavior remains covered by regressions. The independent verifier recorder and vault keeper remain separate. Historical 2c70883 is a local source baseline, not a final runtime/deployment release.

## Working implementation

- **Foreground recording supervisor.** Persistent run/configuration identity, source sessions and ownership episodes use the existing SQL stream/archive model. A database-time holder/epoch lease fences raw and normalization commits, rejects duplicate supervisors and active-owner bypass by legacy commands, and permits explicit restart/takeover only after release/expiry. Acknowledged raw backlog resumes from its SQL cursor. No broker is used.
- **Bounded processing and honest shutdown.** Two synchronous producer slots (HTTP and WebSocket), no application event queue, an 8 MiB capture/message limit, a configurable raw backlog threshold, one bounded-batch normalizer and an independent lease/control loop. Backpressure releases the stream lock so normalization can progress. At most the two already pending captures may exceed the ordinary threshold during requested shutdown; control/gap evidence is retained. WebSocket stop checks run before every read, including continuous traffic. Transport grace, storage retries and final normalization-drain time/count are bounded. Unacknowledged or ambiguous transport coverage is explicitly unknown; a failed SQL shutdown never claims a durable stopped receipt.
- **Operational inspection and metrics.** A consistent local CLI separates process pulse, database reachability, ownership, persisted/effective run state, observed provider transport state/age, captures, normalization, backlog/trend and blocked/throttled/disconnected/stopped conditions. SQL progress/events, structured stderr trace logs, fsynced local fault journals and atomic local pulses retain useful IDs without logging raw bodies/secrets. Provider/market metric dimensions stay bounded; run/capture IDs/hashes are trace fields.
- **Durable measurement reports.** Repeatable-read capture/normalization boundaries; pages of 128 entries; separate transport/purpose and market observation counts; timestamp availability/basis; genuine provider-to-receive lag; result-record timing; regressions/repeats/conflicts, missing markets, parse issues, sessions/disconnects/throttles, and censored unknown-coverage intervals. Fixed signed integer-nanosecond histograms have sample counts; no HL provider timestamp is invented. Reports expose data for a later policy decision without choosing one.
- **Raw archive v2.** Streaming JSONL entries retain request keys and explicit envelope/body hashes, with an aggregate hash and a separately retainable manifest hash. Files/directories are fsynced, a complete staging directory is verified before publication, incomplete exports fail verification, and existing prefixes are never silently replaced. Verification detects missing/corrupt bodies, envelopes, aggregates, incomplete boundaries and unsafe paths. Existing v1 exports remain unchanged and verifiable.
- **Full local database backup and isolated restore.** A quiescent-source, consistent custom-format pg_dump is verified through complete application-table/sequence and derived lifecycle-review fingerprints. Restore uses a new dedicated disposable database, verifies every raw/envelope hash and deterministic normalization, and proves the original source stayed unchanged. It starts no worker. Raw export and full SQL recovery have distinct formats/guarantees; source artifacts and local host journals are separate.

Implementation groups: `crates/observation/{lease,export}.rs` plus archive fencing; `crates/ingestion/{supervisor,operations,report}.rs`, CLI/adapter stop handling, operational tests and a labeled synthetic fixture example; additive migrations 0008/0009; `tools/recording_backup.py`, `tools/supervisor_recovery_drill.py` and backup-negative tests; provisional `config/recording-local.json`; updated check gate and operational/interface documentation. No canonical evaluator API or downstream refusals() dependency was added.

## Definitions and defaults

Recorded raw data becomes **acknowledged** only after its SQL commit. Normalization has its own result/cursor transaction; an invalid response can be durably normalized to issues without creating a price. An **exported** prefix is verified raw evidence, not full operational state. **Restored** means the isolated SQL tables/sequences/review and raw/normalization checks match the selected backup boundary. Process liveness or a transport success never means healthy market coverage or trading readiness.

Default settings are one hour duration, 5,000 ms HTTP interval, 30,000 ms lease / 2,000 ms heartbeat, 1,024 unnormalized backlog, 32-entry normalization batches every 200 ms, and 20,000 ms transport shutdown grace. The final drain has a 256-entry ceiling and a min(heartbeat_ms, 2000) ms budget. Supervised runs are bounded to at most 86,400 seconds without planned hour/tail reconnects; legacy commands retain their 3,600-second bound. Duration rounding uses a ceiling so a 60-second run does not create an artificial final one-second session. All numbers are provisional local operating choices, not trading delays, market-quality acceptance, SLAs or capacity claims. Full bounds/rationale are in [OPERATIONS.md](OPERATIONS.md).

## Actual provider recording evidence

Two read-only live runs were configured for 60 seconds each. Both remain in the source database and exported archives; neither delivered a live sample to an account. The initial development run (764 captures, about 60.48 s) included planned tail sessions from a duration-rounding issue. That scheduling issue was corrected and unit tested; the final run validates a single source session and the final shutdown path.

| Final run | Observed result |
| --- | --- |
| Identity | m3-live-final-1792878850054617000 |
| Durable receive span | 60,131,176,000 ns, including transport/control markers; continuous market coverage is not implied |
| Raw captures / normalized boundary | 752 / 752; backlog zero at stop |
| Raw referenced bytes | 984,823 |
| Accepted markets seen | All 21; 33 market/transport rows distinguish HTTP snapshots and WebSocket observations |
| Normalized price observations | 903: 81 with genuine GMX provider timestamps; 822 HL observations with provider time absent |
| Transport capture grouping | GMX HTTP 11, HL HTTP 9, HL WebSocket 731, internal 1; counts include their control/session evidence |
| Source sessions / shutdown | Two source starts (one HTTP, one WebSocket), zero WebSocket session restarts, one planned disconnect at completion; no forced transport cancellation |
| Parse/missing-data result | Zero captures with parse/normalization errors; four explicit session/end gap issue records; zero throttle responses |
| Capture-to-normalization record lag | 752 captures; min 4,697,000 ns, mean-floor 115,435,730 ns, max 215,826,000 ns |
| Source database size change | +3,088,384 bytes between the before/after physical database snapshots |

The lag timestamp is SQL result-row insertion inside the committed normalization transaction, excluding commit-ack roundtrip; historical timing is not backfilled. HL provider-to-receive latency remains null. A snapshot interval, an unchanged price, or a control reply is not proof of full coverage. The byte-growth observation includes SQL overhead/projections; raw referenced bytes differ from unique blobs, physical disk, WAL and backup growth. Nothing here chooses a reorder/flush/late policy or establishes full-session quality/launch capacity.

Final raw archive: `.local/archives/m3-live-final-1792878850054617000`. Manifest SHA-256 `cf0a0c782e96c250cc90d766eeda3b19caba0365e1c9bd9a9511c1eb3f7d4352`; capture aggregate `eb5e112a836415673e1ea5435bc1662e8d7db099286eda2e5ec24873c640653b`. All 752 entries/body/envelope/aggregate checks passed against the expected manifest hash. Actual reports, health samples, config, structured logs and size snapshots are under `.local/m3-live-final/`; the initial run remains under `.local/m3-live/` and its own archive. The separate tracked [milestone-3-evidence.json](milestone-3-evidence.json) records summary values, paths and hashes.

## Controlled failure and recovery evidence

`tools/supervisor_recovery_drill.py` uses labeled synthetic responses and separate recorder processes, never live providers. It observed at least six explicit post-commit capture acknowledgements, verified pending normalization, rejected a duplicate process, killed the owner, waited for expiry and resumed the same run under epoch 2. Acknowledged hashes survived; normalization caught up and operator stop completed.

A second synthetic run acknowledged six captures before an immediate stop of only the dedicated local PostgreSQL cluster. Status distinguished a live inspector from an unavailable database/unknown ownership. The faulted process exited nonzero and fsynced local fault events remained inspectable independently of SQL. After database restart and ownership expiry, the acknowledged hashes survived, the run resumed normalization and stopped explicitly. A complete read-only source verification reproduced all stored normalization results at that drill boundary. Updated reporting also verified a greater-than-eight-second restart uncertainty interval from the preceding durable HL transport receipt; downtime was not silently omitted or backfilled.

Focused SQL tests exercise lease expiry/stale writers, duplicate owners, raw retry identity, bounded backpressure/unblocking, deterministic recovery, metadata precision, stable pages, graceful stop, all source-purpose guards and archive corruption. A continuous local WebSocket fixture confirms that incoming traffic cannot starve requested shutdown. Synthetic fixtures are separate from both actual live streams in immutable purpose/requests and evidence reporting.

## Full backup/restore actually demonstrated

The final backup `.local/backups/milestone3-final` includes both live runs and the applicable current backend/chain fixture state. It was taken with no active recorder ownership and before/after source fingerprints equal. PostgreSQL client version: 15.17. Compressed custom dump size: **1,206,913 bytes**.

- Backup manifest SHA-256: `632c7586cc48832fdbc3ea3660fd891ee7701a51bc396e0fa0e6f760e95ba04a`.
- Dump SHA-256: `ec2f64a124c6763a477567bb349043da6945a2e9d99780edd58ad80004ee40dd`.
- Isolated restore target: `setl8_back_restore_20261025_4`, on the dedicated loopback cluster.
- All application-table, sequence and derived lifecycle-review fingerprints matched the backup.
- **156 streams, 2,925 raw/envelope hashes and 2,274 stored normalization results** verified; every stored normalization was recomputed and matched its immutable result. Raw counts also include chain/control and retired fixture streams; they do not assert that every raw RPC response is a market normalization.
- Restored lifecycle view retained **seven parked observations and five earlier delivered receipts**, with no lifecycle input application or worker started.
- The original source snapshot remained unchanged during restore/verification. Original, backup and restored data remain on disk. An earlier development backup/restore under `.local/backups/milestone3` / `setl8_back_restore_20261025_3` is also preserved.

This is local logical backup/isolated restore, not replication, off-host backup, PITR, consensus authentication or hosted failover. Local fault journals/pulses/stdio logs and immutable SDK/runtime artifacts are separately retained on the host and are not included in the PostgreSQL dump. All chain observation/review state exercised here is synthetic local fixture evidence; no deployed-chain endpoint was contacted.

## Checks actually run

The final `SETL8_TEST_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local tools/check.sh database` passed:

- **59 distinct Rust tests:** 48 standard plus 11 explicitly invoked database tests. This includes all applicable M1/M2/lifecycle-correction regressions, new supervision/lease/pressure/report/archive/CLI tests, wide metadata precision, duration ceiling and continuous-message shutdown.
- **Six Python tests** (three accepted SDK provisioning tests plus three backup corruption/incomplete/original-target refusal tests).
- **Eleven Git-guard self-tests**, package-scoped formatting and locked all-target workspace Clippy with warnings denied.
- All **57 runtime export files and 294 SDK files**, content fingerprints, journal-type equality and the accepted archive/pin manifests verified. Earlier milestone evidence JSON hashes remain unchanged; the original 169 legacy raw-export captures reverified with the v1 reader.
- Actual bounded operator CLI checks covered status/metrics, run/archive keyset pages, parked lifecycle provenance and next-cursor exclusion, chain reconciliation pages and database-independent local outage journals. No lifecycle application command was added.
- Python helper compilation, shell syntax, report-link/evidence structure validation and `git diff --check`; backend `graphify update .` code AST update without semantic/API work.
- The synthetic multi-process/database outage drill, two bounded actual-provider recordings, v2 expected-manifest verification, full custom backup, hash verification and isolated restore described above.

`cargo-deny` and gitleaks were unavailable locally and not run. Hosted CI was not run remotely. The existing local configured gate is exercised; backup/restore demonstration is local. No representative full-session, deployed-chain, independent verifier, real signer, replicated-storage or launch-capacity certification is implied.

## Exact commands and interface changes

The full copyable runbook, limits and failure semantics are in [OPERATIONS.md](OPERATIONS.md). Core commands:

```sh
python3 tools/provision_sdk.py
cargo build -p setl8-ingestion --bins --examples --locked
tools/local-postgres.sh start
export SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local
target/debug/setl8-ingestion migrate
target/debug/setl8-ingestion supervise my-run my-stream config/recording-local.json
# From another terminal with the same database variable:
target/debug/setl8-ingestion status my-run
target/debug/setl8-ingestion stop my-run
target/debug/setl8-ingestion status my-run
target/debug/setl8-ingestion report my-stream > .local/my-report.json
target/debug/setl8-ingestion export my-stream .local/archives/my-stream-prefix-1
target/debug/setl8-ingestion verify .local/archives/my-stream-prefix-1 EXPECTED_MANIFEST_SHA256
python3 tools/recording_backup.py backup .local/backups/my-backup
python3 tools/recording_backup.py verify .local/backups/my-backup
python3 tools/recording_backup.py restore .local/backups/my-backup setl8_back_restore_20261025_1
tools/local-postgres.sh stop
```

New interfaces are local CLI/config, operational SQL sidecars/migrations, streaming raw archive v2, recording-report v1 and PostgreSQL backup v1. Legacy raw v1 remains supported. CLI normalization returns a JSON object with a decimal-string through cursor; export returns verification/boundary metadata and stores entries in the artifact. New operator IDs/counters are lossless decimal strings, with embedded canonical payload/config schemas preserved. None changes canonical exports, accepted SDK/runtime APIs, signer/verifier authority, frontend HTTP routes or lifecycle application boundaries.

## Remaining limitations and blockers

- Full-session/outage/provider-quality measurements and owner-approved live reorder/flush/late admission remain future work. This milestone supplies evidence, not the policy; live admission stays disabled.
- One reviewed combined runtime candidate and compatible SDK handoff are still required for canonical configuration, outcome, checkpoint/retention and lifecycle API integration. No substitute or new refusals() dependency is present.
- Real deployed profile/program/genesis/lookup attestations, authenticated independent RPC operators/checkpoint/backfill, journal/publication reconciliation, isolated signer and independent verifier integration remain separate blockers.
- Foreground operating defaults are provisional. No OS service manager, automatic authority reacquisition after fence loss, public operator authentication, production metrics backend, alerting, disk retention/compaction, off-host backup, replication/PITR or hosted failover automation is installed.
- Reports bound interval/episode detail arrays and state omitted counts; legacy manifests have a documented size limit. Historical normalization timing is unavailable. Process pulses and observed transport health are not market coverage. Full SQL verification/backups scan history and are not a launch-scale performance claim.

No unattended recorder or recurring automation is left running. The dedicated source/restore cluster is stopped after validation; data and evidence are preserved for explicit inspection/restart.

## Origin-chat handoff

Backend milestone 3 is implemented locally in /Users/rovik/Documents/setl8-back, uncommitted/unpushed. SQL-fenced foreground recording now has persistent run/session/epoch identity, duplicate-owner protection, bounded synchronous capture/backpressure/normalization, restart recovery, honest bounded shutdown and local/SQL fault visibility. Bounded local CLI inspection covers health/metrics, cursors/backlog, measurements, archives, reconciliation and parked lifecycle provenance. Raw export v2 verifies body/envelope/aggregate/expected-manifest hashes; full PostgreSQL backup/isolated restore separately preserves SQL state. Final live check: 752 acknowledged/normalized captures over a 60.13 s durable span, all 21 markets, zero stopped backlog, admission disabled; HL provider latency remains null. A synthetic process-kill/database-outage drill passed. Final isolated restore matched all table/sequence/review fingerprints and verified 2,925 raw hashes/2,274 deterministic normalizations across 156 streams, preserving the source. 59 Rust tests, six Python tests and eleven guard tests passed. All accepted runtime/SDK source/pins and earlier evidence remain unchanged. No runtime import/substitute, lifecycle auto-application, trading-policy choice, deployed-chain call, transaction, deployment, key, commit, push, PR or background job. Full handoff: MILESTONE_3.md, OPERATIONS.md, milestone-3-evidence.json and updated interface/market/chain/upstream docs. Pending combined candidate, live admission decisions, deployment/signer/verifier and production hosting remain explicit blockers.
