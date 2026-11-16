# Milestone 5 — reviewed local gateway activation

Completed on 2026-10-25 (client timezone Asia/Calcutta), entirely in `/Users/rovik/Documents/setl8-back`. This is local activation of the already reviewed milestone-5 source, not a deployment or new feature/source change. Earlier milestone reports/evidence remain unchanged. Separate machine evidence: [milestone-5-local-activation-evidence.json](milestone-5-local-activation-evidence.json).

## Identification and configuration

The prompt described an older running gateway returning 404. At activation inspection, **no listener existed on 127.0.0.1:8788 and no Setl8 gateway process was running**; both lsof/process inspection and a TCP/HTTP probe confirmed absence. No stop signal was sent to any process. The earlier frontend [milestone report](/Users/rovik/Documents/setl8-front/docs/MILESTONE_1.md) identifies the prior gateway PID 95113 and its exact configuration/database. That record supplied the confirmed prior startup configuration; a nonexistent process was not represented as gracefully stopped.

Preserved configuration:

- Address: **127.0.0.1:8788**, numeric loopback only.
- Working directory: `/Users/rovik/Documents/setl8-back`.
- Config: `/Users/rovik/Documents/setl8-back/config/gateway-local.json`.
- Config SHA-256: `fa442afbb8f50cc9f62f5d42bac23d2c62e5a77e48edc197c56b4c6a44a9470d`.
- Audience: `http://127.0.0.1:8788`; browser origin: `http://127.0.0.1:5173`; admin wallet list remains empty.
- Database: `postgresql://127.0.0.1:55438/setl8_back_local`.

All **51 files** in the combined reviewed M3/M4/M5 implementation inventories match their accepted hashes. No unexpected application source changes were present. Accepted SDK/runtime checks again passed for **57 runtime files and 294 SDK files** and their content fingerprints. No SDK provisioning/source re-export, library change, canonical workaround or configuration edit occurred.

## Build and migration

Built with `cargo build -p setl8-gateway --locked`, Rust `rustc 1.94.0 (4a4ef493e 2026-03-02)`. Branch `codex/execution-recovery-foundation`; HEAD remains `6b15c50fd1d99193c5546494f5de5e951d2c72a7` with reviewed implementation uncommitted/unpushed. No source edit was required.

- Executable: `/Users/rovik/Documents/setl8-back/target/debug/setl8-gateway`.
- SHA-256: **`f2397bd9a419c2c5f4b34b6a35eb8a4bcf7d79701bc51cc178940e9ea9ee00cd`**.
- Prior executable copy retained at `/Users/rovik/Documents/setl8-back/.local/m5-activation/1792928745519227000/previous-gateway`.
- Inspected all local migration files and installed rows/checksums. Installed 0001..0011 were successful and byte-compatible; **0012_market_history_indexes.sql was the only pending migration**.
- Applied it through the normal command `SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local target/debug/setl8-gateway migrate`.
- Confirmed migration **12** installed successfully with the expected SQLx SHA-384 checksum and both new indexes: `market_samples_chart_history` and `raw_observations_receive_history`.

This migration adds indexes only; no account/market/history rows were seeded or rewritten. No reset, restore, read-lineage reset, source PostgreSQL restart, worker, recorder, signer, indexer or transaction submission was invoked.

Started the reviewed gateway with its same recorded configuration and database:

```sh
SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local \
  /Users/rovik/Documents/setl8-back/target/debug/setl8-gateway serve config/gateway-local.json
```

It remains running as **PID 50081**, with stdout/stderr at `/Users/rovik/Documents/setl8-back/.local/m5-activation/1792928745519227000/gateway.log`. Subsequent lsof/ps checks verify its loopback listener, executable and working directory; the executable hash matches the build above. This is a detached local process, without a service manager or recurring automation.

## Before/after preservation

Before and after activation, read-only repeatable-read fingerprint queries verified **10,899 existing records across 15 account/recording/evidence tables**. Immutable account origins, ordered inputs/results, journal payloads, publication attempts, raw blobs/receipts, normalizations/samples and chain/observation evidence all match. There are no new immutable-history rows from this activation.

Read lineage is unchanged:

- UUID before/after: **`0e2f496f-9d0e-42c9-b024-e38a96257b29`**.
- Revision before/after: **`8805`**.
- Existing active sessions at the before snapshot: **0**. No existing-session revocation command/route was invoked.
- Configuration hash before/after: unchanged.
- Dedicated source PostgreSQL: same PID **94665**, same data directory and loopback port 55438; never stopped or restarted.

The only ordinary non-migration application writes were one disposable mock wallet's challenge/session flow and the existing handlers' rate/expiration bookkeeping. Its private key, cookie and CSRF token stayed in process memory and were not saved. Only that current disposable session was logged out through `/v1/auth/logout`; no logout-all or revoke-wallet/reset command was used. Logout returned 200 and subsequent session access returned 401. Authentication tables are mutable operational data and are not being represented as immutable recording history.

## Actual source-backed route checks

The new routes are registered and authenticated. Anonymous history and candles return **401 unauthenticated**, with exact allowed Origin `http://127.0.0.1:5173`, credentialed CORS and no-store response behavior. `/healthz` returns 200/alive. They no longer depend on the former 404-serving process.

Authenticated checks used one isolated in-memory Node Ed25519 mock-wallet client. This is actual HTTP against the source-backed gateway; it is not browser/extension-wallet certification. No trading account or market data was created. Existing explicitly selected stream: **`m3-live-final-1792878850054617000`**, immutable purpose **`live_record_only`**.

| Existing recording | Requested exact range `[from_ns,to_ns)` | History | One-second candles | Timestamp contract |
| --- | --- | --- | --- | --- |
| Market 0, BTC | `1792878852982000000` to `1792878905079000001` | 9 points, 3 pages at limit 3 | 9 candles, 3 pages | GMX `provider_updatedAt_ms`; provider time preserved |
| Market 9, xyz:JP225 | `1792878851172904000` to `1792878910508551001` | 69 points, 23 pages at limit 3 | 57 candles, 19 pages | HL receive-time basis; provider_time_ns=null |

Every returned observation matches the existing source SQL value/time/capture/semantic identity. Independently calculated **BigInt OHLC** matches all returned candles, with no floating price arithmetic. Pagination retains its cutoff; the candle observation_cursor reproduces the same observation rows. Raw/envelope provenance hashes, recording purpose, timestamp basis, coverage limitations and recording-only/non-executable/non-finalized flags are preserved. Empty one-second buckets are not filled. No volume or traded-candle interpretation was added.

These are **archived records from 2026-10-24 21:54–21:55 UTC** (2026-10-25 about 03:24–03:25 in the client timezone), not a current market feed. Both selected ranges are useful for short recorded charts; they do not supply hours/days of history or complete market coverage. No provider or chain endpoint was contacted and no recorder was started.

Frontend integration can now use, with its authenticated session:

```text
GET http://127.0.0.1:8788/v1/markets/0/candles?stream=m3-live-final-1792878850054617000&from_ns=1792878852982000000&to_ns=1792878905079000001&interval_s=1&limit=25
GET http://127.0.0.1:8788/v1/markets/9/history?stream=m3-live-final-1792878850054617000&from_ns=1792878851172904000&to_ns=1792878910508551001&limit=25
```

The [existing API handoff](FRONTEND_API.md#recorded-market-history-and-chart-data-milestone-5) and typed contracts remain unchanged. Source-backed examples are stored under `/Users/rovik/Documents/setl8-back/.local/m5-activation/1792928745519227000` with original cutoff/coverage/provenance data; no authentication secrets are included.

## Services and remaining limits

Left running: reviewed Setl8 gateway **PID 50081 on 127.0.0.1:8788**, and the pre-existing dedicated PostgreSQL **PID 94665 on 127.0.0.1:55438**. No frontend or unrelated process was signaled, restarted or modified. Port 5173 was not listening during this inspection; this operation did not start or stop it. The separate frontend chat retains ownership of its browser/build/service checks.

Live trading admission stays disabled, production reorder policy stays unset, lifecycle remains operator-only and configuration barriers are unchanged. Real browser/extension-wallet rendering, hosted/load certification and current/full-session provider coverage remain unverified. Pending reviewed runtime/SDK, signer/submission/finality/verdict and other product interfaces remain out of scope. No other repository edit, deployment, transaction, commit or push occurred.

**Origin handoff:** Reviewed milestone 5 is locally active at 127.0.0.1:8788 using unchanged gateway-local.json and the dedicated source DB. Only migration 0012 was pending/applied. New history/candle routes enforce 401 anonymously and return source-backed BTC/JP225 archived data with correct fixed-cutoff pages, exact OHLC and recording-only flags. All 10,899 existing immutable records, config and lineage UUID/revision were preserved. Only the disposable validation session was logged out. Gateway PID 50081 and existing PostgreSQL PID 94665 remain running; the frontend was untouched. Existing one-minute archived ranges and exact integration URLs are above.
