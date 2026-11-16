# Setl8 backend

Local execution/recovery, durable observation, supervised recording and wallet-authenticated read foundations, version 0.1.0-dev.1. This workspace hosts the accepted canonical lev evaluator with actual wallet signature verification, PostgreSQL input order/fencing/output transactions, an SDK message compiler boundary, and a loopback HTTP gateway. It also records and normalizes the accepted GMX/Hyperliquid feeds and indexes authenticated chain observations under an explicit RPC trust policy. Live market-data trading admission is disabled pending measurements, as selected by the owner. Options and vault heartbeat operation are excluded.

## Run locally

Requires Rust 1.94.0, Python 3 and PostgreSQL 15 binaries. The exact accepted SDK 0.1.0-dev.4 archive is included under `dependencies/`; no adjacent checkout is needed. Provisioning validates the archive SHA-256, all 294 files and the recorded aggregate without changing SDK source. `tools/evidence.py check` then validates the provisioned SDK and all 57 accepted runtime export files. Set SETL8_PG_BIN if PostgreSQL binaries are elsewhere; the default is the installed Homebrew postgresql@15 directory.

```sh
python3 tools/provision_sdk.py
tools/local-postgres.sh start
export SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local
export SETL8_TEST_DATABASE_URL="$SETL8_DATABASE_URL"
cargo run -p setl8-gateway --locked -- migrate
tools/check.sh database
cargo run -p setl8-execution --example local_scenario --locked
cargo run -p setl8-gateway --locked -- serve config/gateway-local.json
```

The scenario generates disposable signing authority in memory, records only public config and signed intent bytes, processes 10 ordered inputs into two canonical journals and proves reconstruction. Its public outputs are `.local/demo/account.json`, `.local/demo/intent.json` and `.local/demo/result.json`. The expected final balance is 100000466955 micro-USD with quick tally 466955; both journal transactions request the evaluator's 78000-CU limit. Actual journal hashes depend on that run's disposable public account/signatures and are preserved in result.json.

Milestone 4 requires wallet login for account reads and actual-owner login/CSRF plus the independent trader signature for HTTP intake. The default admin list is empty. Only `/healthz` is public; readiness and operational details require configured admin read access. [Frontend authentication/API handoff](docs/FRONTEND_API.md) documents credentialed browser integration and [typed contracts](contracts/frontend-v1.d.ts). The full test gate above exercises actual HTTP/SSE with disposable keys, including authorization, reconnect, slow-client and dependency failures. Stop the server with Ctrl-C and the dedicated database with `tools/local-postgres.sh stop`.

`tools/recovery_drill.py` is the preserved milestone-1 helper for the former unauthenticated HTTP surface. Its historical output remains evidence; do not run it against the current API or overwrite earlier evidence. SQL/worker crash recovery remains covered by current regression tests and the earlier recorded drill; milestone-4 validation is reported separately.

The CLI also supports `register CONFIG.json`, `append ACCOUNT_HEX REQUEST_KEY INPUT.json`, `work ACCOUNT_HEX` and `recover ACCOUNT_HEX`. Register/append are trusted local operator/test tools. The only trading input exposed over HTTP is independently signed-intent intake; wallet challenge/session/logout are authentication operations. Clocks and drains are explicit persisted inputs; no automatic timing/feed loop is implied. Gateway browser/admin configuration is loaded explicitly from config/gateway-local.json. config/local-test.json retains earlier local execution settings; it is not gateway authentication configuration.

## Record market data locally

With the dedicated database running and SETL8_DATABASE_URL set:

```sh
cargo run -p setl8-ingestion --locked -- http-once my-http-recording
cargo run -p setl8-ingestion --locked -- http-record my-periodic-recording 60 5000
cargo run -p setl8-ingestion --locked -- ws-record my-ws-recording 60
cargo run -p setl8-ingestion --locked -- measure my-ws-recording
cargo run -p setl8-ingestion --locked -- export my-ws-recording .local/archives/my-ws-recording
```

These capture raw bytes and normalization evidence only. Recording intervals do not choose an execution delay; no live sample enters an account. See [market data policy](docs/MARKET_DATA.md) for timestamps, duplicates, gaps, recovery and unresolved production admission decisions. [Chain observations](docs/CHAIN_OBSERVATIONS.md) documents the explicit localnet trust policy, confirmed/finalized distinction, parked lifecycle review and one-pass indexer command. Lifecycle application remains explicit local operator-only until the reviewed combined runtime candidate and lifecycle contract arrive. No deployed-chain observation was performed.

`python3 tools/clean_build.py` copies the nonignored source tree to a standalone temporary directory, provisions the accepted SDK archive there, checks that all path dependencies stay inside that tree, and runs locked workspace tests. It permits normal registry dependency provisioning. `python3 tools/observation_recovery_drill.py` demonstrates raw receipt survival and identical normalization across an abrupt restart of this dedicated database; its inputs are synthetic.

## Supervised recording and recovery

[docs/OPERATIONS.md](docs/OPERATIONS.md) contains the complete local runbook, configuration bounds and evidence semantics. Start a foreground run, inspect it from a second terminal, then request and verify stop:

```sh
cargo build -p setl8-ingestion --bins --examples --locked
target/debug/setl8-ingestion migrate
target/debug/setl8-ingestion supervise my-run my-stream config/recording-local.json
# In another terminal, with the same dedicated database variable:
target/debug/setl8-ingestion status my-run
target/debug/setl8-ingestion metrics my-run
target/debug/setl8-ingestion stop my-run
target/debug/setl8-ingestion status my-run
target/debug/setl8-ingestion report my-stream > .local/my-stream-report.json
```

A run owns its stream through an expiring SQL fence; another owner and legacy writes are refused while that lease is active. Restart the same immutable run/config after release or expiry to resume acknowledged raw backlog. No broker or automatic trading admission is introduced. Operator pages cover runs/streams, events/local fault journals, archives, reconciliation blocks and parked lifecycle provenance; there is no lifecycle application endpoint.

```sh
target/debug/setl8-ingestion export my-stream .local/archives/my-stream-prefix-1
target/debug/setl8-ingestion verify .local/archives/my-stream-prefix-1 EXPECTED_MANIFEST_SHA256
target/debug/setl8-ingestion disk > .local/disk-snapshot.json
# After stopping recorders:
python3 tools/recording_backup.py backup .local/backups/my-backup
python3 tools/recording_backup.py verify .local/backups/my-backup
python3 tools/recording_backup.py restore .local/backups/my-backup setl8_back_restore_20261025_1
```

Raw exports verify body/envelope/aggregate hashes. Full database backups additionally preserve SQL policies, cursors, normalization, ownership/history and chain review state. Restore uses a new isolated local database, compares all table/sequence/review fingerprints and verifies raw evidence and deterministic normalization. It starts no recording/evaluation job. See the runbook for paging, disk-growth comparisons, source quiescence, limitations and cleanup. Defaults are provisional recording operations, not trading or source-quality rules.

## Review and integration

- docs/DESIGN.md: authoritative local architecture, transactional boundaries, fencing, recovery and limits.
- docs/SERVICE_CONTRACTS.md: gateway, ingestion/indexer, publisher/signer and verifier data contracts.
- docs/IMPORT.md: export authorization, file lists, fingerprints and application-only Cargo adaptations.
- docs/UPSTREAM.md: precise canonical-runtime production-hosting requirements and reproducers.
- [docs/MILESTONE_1.md](docs/MILESTONE_1.md): accepted historical execution/recovery report.
- [docs/MILESTONE_2.md](docs/MILESTONE_2.md): accepted historical observation results and lifecycle correction.
- [docs/MILESTONE_3.md](docs/MILESTONE_3.md): supervised recording, operational inspection, measurement and restore results.
- [docs/milestone-3-evidence.json](docs/milestone-3-evidence.json): separate current machine-readable evidence.
- [docs/milestone-2-evidence.json](docs/milestone-2-evidence.json): measured live recording summaries and explicitly synthetic recovery evidence.

No contract was built/deployed and no chain transaction was signed/submitted. Local PostgreSQL is not replicated durability or a hosted failover drill. SDK source compatibility is not deployed compatibility. This runner does not claim production capacity for 1,000/5,000 accounts; full-history retention/replay is a known upstream hosting limit. Hosted CI is configured to provision the included immutable SDK and run dedicated PostgreSQL checks; it has not been run remotely. The dedicated local database can be stopped with `tools/local-postgres.sh stop`.

Wallet/read milestone: [MILESTONE_4.md](docs/MILESTONE_4.md), [machine-readable evidence](docs/milestone-4-evidence.json), [frontend API/authentication handoff](docs/FRONTEND_API.md), [typed contracts](contracts/frontend-v1.d.ts). No frontend repository, canonical source or accepted pin is changed.

## Recorded chart history (milestone 5)

The loopback gateway adds authenticated recorded observation history and candle reads, scoped to an explicit stream/market/time range. [Frontend contract](docs/FRONTEND_API.md#recorded-market-history-and-chart-data-milestone-5) and [aggregation/cutoff rules](docs/RECORDED_MARKET_HISTORY.md) define exact e18/string units, GMX-provider versus HL-receive time, deterministic OHLC, empty/partial ranges, fixed-cutoff pages and bounded coverage diagnostics. This is recording-only chart data; it enables no trading or lifecycle action.

```sh
# Read-only source-preservation checks plus newly created isolated DB fixtures;
# leaves an already running source cluster running and does not migrate it:
python3 tools/milestone5_validate.py
```

The validator creates its own PostgreSQL data directory on loopback port 55449, refuses an occupied fixture port, runs standard checks and targeted isolated HTTP/account/execution/market/chain regressions, then stops only that fixture cluster. It preserves logs and source immutable-row fingerprints under `.local/m5/`. Do not run the old source-DB failure/reset smoke tools as part of this milestone. Migration 0012 is supplied for explicit additive application when preparing a reviewed local gateway build; it adds indexes only. [Milestone report](docs/MILESTONE_5.md) and [validation evidence](docs/milestone-5-evidence.json) record the actual checks and service state.
