# Backend milestone 1: local execution and recovery

Completed in /Users/rovik/Documents/setl8-back on codex/execution-recovery-foundation. The existing GitHub repository was cloned because no local checkout existed. HEAD remains the original scaffold commit 6b15c50fd1d99193c5546494f5de5e951d2c72a7; implementation is uncommitted. No push, PR, remote resource, deployment or source-contract write/build/generator was performed. SDK source is unchanged.

## What works

- Strict trader-wallet Ed25519 signatures on the SDK's exact account/nonce/order signing message; verification before HTTP receipt and inside the canonical runtime/replay. No login/session-key substitution.
- PostgreSQL account origin snapshots; one per-account durable input order; identical intent retries return the original receipt; conflicting nonce reuse cannot create another effect.
- Ordered samples, ticks, drains with full policy, lifecycle evidence and explicit gaps; canonical integer execution, batch encoding, kind/reason, ascending market lists, cu_limit and tx_format.
- One-thread ownership of the actual Rc-based evaluator; immutable inputs/results; atomic output/journal/outbox/cursor commits; expired/stale worker epochs rejected; prepared exact message attempts use the same fencing authority.
- Full-history reconstruction compares every committed result, including journal bytes/boundaries/hashes, archive/intents suffixes and hashes and canonical state. Failed/ambiguous processing discards the runtime; restart resumes only the database's unprocessed suffix.
- A usable local CLI and loopback Axum health/status/account/intent/journal surface. Empty service binaries and the generic competing batcher were removed. Ingestion remains an explicitly unimplemented adapter boundary; the vault keeper package is excluded.

## Checks actually run

`SETL8_TEST_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local tools/check.sh database` passed after the final code changes:

- Content/source compatibility: all 57 imported runtime files, all 294 SDK archive files, shared journal-types equality, pinned fingerprints and the unmodified compute-measurement fixture.
- Package-scoped Rust formatting; locked all-target workspace clippy with -D warnings; locked workspace tests.
- **43 standard passing tests**: 5 backend foundation groups, 6 imported engine inline tests and 32 imported evaluator inline tests. The upstream print_tables generator stays ignored; no table was regenerated. Two database groups are ignored in the service-free gate and were then explicitly run: **2/2 passed**, giving **45 distinct passing Rust tests** overall.
- Database groups cover durable duplicate/conflicting intake, concurrent input ordering, immutable origin/history, failed transaction rollback without cursor/result advance, cursor conflict, lease expiry/renewal/takeover/stale commit rejection, restart comparison, no duplicate journals, intent status, exact-message preparation retry and stale publisher fencing. A durable unsupported config input blocks at its cursor and records an error; repeated restarts preserve that committed prefix.
- Canonical tests cover actual wallet signatures/tampering/wrong trader/wrong account; same-second final sample selection; exact expected integer Fill/Close values; no execution merely from drain; earlier clock no-op; drain-boundary-sensitive commitments; pass freeze/resolve/hold/phase/end inputs; rejected samples; the 257th execution refusal halting before evidence would be lost; SDK message compilation/metadata/required signer/size and message-hash tamper detection.
- **11/11 Git guard self-tests** passed. Python helper syntax, shell helper syntax and git diff --check passed.
- `tools/recovery_drill.py` passed against the latest compiled gateway. Live HTTP checks: health/readiness 200, signed retry retains input sequence, forged signature 401, executed intent status and exact journal read. After receipt of input 11, dedicated PostgreSQL was stopped immediately, restarted, and separate recovery/worker processes proved committed-prefix equality, acknowledged pending input survival and no second-run effect.
- A release replay/retention probe ran with 100 synthetic sequential accounts x 600 source seconds, one market, no positions/orders/database. 66,000 inputs processed in 2,524,066 us; replay in 2,499,439 us; floor throughput 26,148 inputs/s; apply p50/p95 38/69 us; maximum RSS 20,496,384 bytes (about 19.55 MiB); retained archive bytes 4,081,600. All replay comparisons matched. Live lag was not measured. This small no-position probe is not evidence for 1,000/5,000 active accounts.
- `graphify update .` maintained only the backend AST graph, with no semantic API work.

`cargo deny check` and gitleaks were not run: those executables are not installed locally. The existing hosted dependency/license/secret jobs remain future gates. Hosted CI was not run; Rust CI explicitly refuses to proceed without provisioning the accepted immutable SDK artifact. No silent mutable-source fallback was introduced.

These are local native/library/SQL/HTTP tests, not validator execution, replicated durability, real signer integration, independent verifier approval, live feed integration or hosted failover certification. No chain-finalized status was fabricated.

## Demonstrated canonical outcome

The executable scenario records 10 ordered inputs, including two trader-signed intents and two empty/nonempty drain stages. It produces a Fill+Meta journal and Close+Meta journal, each legacy and 78,000 CU supplied by the evaluator. Expected fill is 1,101,033,030,000 e12; closing PnL 933,910 micro-USD, quick credit/tally 466,955; final balance **100,000,466,955 micro-USD**, flat, one trade closed, ending event sequence 4. Exact account/signatures/batch bytes and chain hashes for the recorded run are in milestone-1-evidence.json. The crash drill's extra Tick is input 11 and changes no journal commitment.

The lifecycle test corrected an initial test assumption: a held market intent may be accepted at arrival, with AccountHeld recorded at second-close execution. The backend follows that actual canonical behavior and does not install a competing intake rule.

## Source identity

| Source | Revision/version |
| --- | --- |
| Lev runtime | 2c70883ac805f02844530cab5989a98f769ef73e; engine/evaluator/journal-types 0.1.0 |
| Vault | 4ca958c7b958a3de2e07cc9060cf3a4a93060396 |
| Shared | 3b0580c47979387e03f11c280d93a5870c66cd3e |
| SDK | 0.1.0-dev.4 / setl8-sdk-dev-v1, development-source-only |
| SDK accepted archive SHA-256 | 5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd |
| Imported runtime aggregate SHA-256 (57 files) | 08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5 |
| SDK content aggregate SHA-256 (294 files) | 4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1 |

Per-file hashes, algorithm and exact import/adaptation procedure are in interfaces/runtime-pin.json, interfaces/sdk-pin.json and IMPORT.md. The owner-authorized initial protected-path export was performed directly and reproducibly; no manual-copy approval was requested. Subsequent snapshots remain read-only.

## Public contracts and decisions affecting other owners

SERVICE_CONTRACTS.md and crates/common/src/lib.rs define development v1 AccountConfig/Input/ProcessingResult/JournalWork/Receipt/Lease. The frontend can integrate the signed-intent POST and status/read routes now in local development, preserving decimal strings and received/accepted/executed/finalized distinctions. Missing-record HTTP classification/pagination/login/read policy remains unfinished.

PostgreSQL is the only input order/acknowledgment authority. JetStream will be outbox wakeups, not an alternative log. This affects ingestion, verifier archive alignment and reconnectable frontend events. The signer must inspect and sign the exact compiled message, independently enforce the active database fence and policy, and coordinate submission/expired signature reconciliation. A prepared database attempt is not signer authorization. The independent verifier keeps its own recorder/watchdog responsibilities and receives the immutable origins/ordered evidence/archives/journals; backend replay is not independent verification.

SDK distribution remains the explicit version-pinned adjacent development dependency with a full content fingerprint. Hosted provisioning needs an immutable artifact/commit. No SDK defect was found in exercised boundaries. The existing vault keeper remains separately operated; no backend heartbeat is introduced. The outage policy is recorded-input replay with retroactive canonical rules and off-chain compensation for wrongful fails. No downtime exemption or invented dead-man-switch threshold was added.

## Upstream requirements and remaining work

Claude-owned runtime requirements with concrete source evidence/reproducers are in UPSTREAM.md: historical market/feed configuration update API; complete checkpoint/restore and bounded retention; full deterministic outcome/refusal stream beyond 256 and non-fill completion; stale lib.rs price/CU documentation; lifecycle hosting preconditions. Fixed-config local execution/recovery works without these changes; production hosting does not.

Next implementation stages are live feed adapters/archive storage and globally admitted feed order; authenticated chain indexing/config/lifecycle history; long-running bounded shard workers/backpressure/standby; real signer and independent verifier integration; chain submit/reconciliation/finality; reconnectable paginated reads/wallet auth/owner/admin and 24-hour release; operational metrics/alerts/budgets; backups/replication/restore/failover drills; hosted immutable SDK provisioning and contract deployment attestations. No capacity claim is made before representative trading/history/SQL/concurrency/live-lag measurements.

## Changed files and Git state

Tracked scaffold changes cover workspace/lock/toolchain/CI checks, common envelopes, actual runtime hosting, gateway executable, canonical publisher boundary, removal of obsolete generic chain/batching/empty executables and corrected architecture. New groups are reproducible imports/pin manifests and application Cargo bindings, SQL migrations/storage, execution/recovery/tests/examples, local service/check/evidence tools, dedicated local config and integration/upstream/evidence reports. The keeper scaffold remains physically preserved but is excluded from the workspace. Existing protected-path/identity guards are unchanged. Dedicated data/process logs live only in ignored .local/; graph output is ignored.

Final Git inventory: 17 modified tracked files, 4 deleted obsolete tracked files, and 84 new files (57 byte-identical canonical imports plus 27 application/config/migration/tool/report files). All implementation remains on codex/execution-recovery-foundation, uncommitted and unpushed. A future authorized commit sequence must separate the protected `export:` snapshot from application commits and use Rovik <therovikdev@gmail.com> without attribution trailers.

## Paste into the origin chat

Backend milestone 1 is implemented locally in /Users/rovik/Documents/setl8-back on codex/execution-recovery-foundation, uncommitted/unpushed. Canonical lev 2c70883 and SDK 0.1.0-dev.4 are integrated with byte-preserving export/content pins. Working: actual trader signatures; SQL-owned per-account input order/durable receipts/idempotency; thread-confined canonical execution; fenced atomic result/journal/outbox/cursor commits; explicit tick/drain/lifecycle evidence; exact replay; local HTTP reads and SDK exact-message compiler boundary. 45 distinct Rust tests, 11 guard tests, live HTTP checks and a dedicated PostgreSQL abrupt-crash/separate-process recovery drill passed. The signed 10-input example emits two 78k-CU journals and the expected final 100000466955-micro balance; replay preserves bytes/boundaries/hashes. A limited 100-account no-position in-process probe is recorded, not a launch-capacity claim. Claude requirements: historical market/feed update API, checkpoint/retention, complete outcomes beyond the 256-refusal cap, lifecycle preconditions/doc corrections. Signer/verifier contracts are documented; their private services, live feeds, indexing/finality, hosted standby/replication and operational release controls remain next stages. No contract or SDK source was changed, no deployment or chain transaction ran, no vault heartbeat was duplicated. Full handoff: docs/MILESTONE_1.md, SERVICE_CONTRACTS.md, UPSTREAM.md and milestone-1-evidence.json.
