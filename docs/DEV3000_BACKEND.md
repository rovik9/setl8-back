# Real localhost3000 backend profile — 2026-11-02

The frontend's `http://localhost:3000` contract now has a separately built, real Rust/PostgreSQL backend at `http://localhost:8792`. This is the existing gateway/auth/storage/API implementation with an explicitly guarded local-development entry, not a JavaScript replacement, static preview or manufactured API. One disposable-wallet actual HTTP validation passed. The backend validation owner then stopped only its new resources, preserving the database; the frontend launcher subsequently started and owns the new profile. No further backend process moves are planned.

Machine-readable integration contract: `docs/DEV3000_HANDOFF.json`. Separate evidence: `docs/dev3000-evidence.json`, SHA256 `c81af4dfc9dd72d96f2f8dfd9b265a2b3a966cac46cf8a249e64b841b5c45f86`. Historical snapshots/logs/source copies are retained under `.local/dev3000/acceptance-1793599349634473000/` so later development cannot overwrite this validation evidence.

## Connection and ownership contract

| Item | Exact value |
|---|---|
| Frontend browser origin | `http://localhost:3000` |
| API and signed-login audience | `http://localhost:8792` |
| Actual listening address | `127.0.0.1:8792` only |
| Required Host header | `localhost:8792` |
| PostgreSQL | `postgresql://127.0.0.1:55456/setl8_back_dev3000` |
| Data directory | `/Users/rovik/Documents/setl8-back/.local/dev3000/postgres` |
| Database profile marker | `setl8.profile=setl8-localhost3000-v1` |
| Dedicated cookies | `setl8_dev3000_login`, `setl8_dev3000_session` |
| Readiness | `GET http://localhost:8792/dev3000/ready` checks database identity and accepted schema as well as API |
| Applied schema | Normal migrations0001–0014, only in this new store; candidate0015 excluded |

There is no wildcard origin, arbitrary hostname, forwarded-host trust, origin rewriting, public bind or tunnel. Use the literal `localhost` URLs: a browser origin of `http://127.0.0.1:3000` is intentionally different and refused. Matching hostname across the frontend/API ports supports the existing host-only SameSite=Strict cookies; credentialed requests and exact CORS remain required. The ordinary8788, synthetic8790 and observed8791 profiles retain their earlier configuration and cookie names.

The frontend owns the single terminal startup command and launcher. Its backend interface is:

```sh
python3 /Users/rovik/Documents/setl8-back/tools/dev3000.py start --owner UNIQUE_FRONTEND_SESSION_ID
python3 /Users/rovik/Documents/setl8-back/tools/dev3000.py status
python3 /Users/rovik/Documents/setl8-back/tools/dev3000.py stop --owner SAME_FRONTEND_SESSION_ID
```

Each returns one JSON object. Start is idempotent for verified processes and reports `ownership.gateway/postgres` as owned or borrowed. A new owner does not acquire somebody else's running processes. Stop with an owner ID signals only matching tracked resources; it leaves borrowed resources and all older profiles alone. A PostgreSQL process used by another live gateway is retained. PID/start/command, listening PID, executable hash, database/address/port/marker/data-directory checks refuse unowned ports or reused identities. Shutdown uses SIGINT plus graceful gateway shutdown and a controlled PostgreSQL fast stop; no force kill or data deletion. Stop is not a reset. A matching owner's repeated start retains ownership.

The helper can initialize only its new marked store, build into `.local/dev3000/build`, copy an immutable hash-named executable and run guarded normal migrations there. Initial migrations create schema/read-lineage metadata; no trader/evaluator/paid account or market history is seeded. A partially initialized/unidentified store is not adopted or reset. Logs/state live solely under `.local/dev3000/`.

Start and status compare the full recorded Rust/Cargo/lock/migration/pin input hashes and verify the pinned SDK/runtime trees. A stale active or borrowed build refuses explicitly without restart. A stale stopped build returns `needs_build` with the safe command:

```sh
python3 /Users/rovik/Documents/setl8-back/tools/dev3000.py build
```

Build requires both new-profile services stopped, writes only the separate target/hash-named copy and refuses a changed migration set/hash or immutable artifact drift. It does not silently migrate another schema. Stop remains usable with stale source so an operator can stop only owned services before building. First startup can build/init automatically; subsequent verified startup reuses its fresh recorded binary. The frontend launcher should surface these explicit errors instead of pretending an old backend is current.

## Build and actual validation

Copied executable:

`/Users/rovik/Documents/setl8-back/.local/dev3000/bin/setl8-gateway-566e6946f1786e9e63c7af9109180b75454580f66801f88055aadff7c2916080`

SHA256: `566e6946f1786e9e63c7af9109180b75454580f66801f88055aadff7c2916080`.

The locked/offline build used a separate target and no active executable was overwritten. All84 recorded compiled input hashes matched the reviewed source afterward. SDK0.1.0-dev.4 and the accepted historical runtime remain pinned; originalSDK294-file/runtime57-file checks and the additive immutableP30SDK check passed. Root Cargo.lock remains `d2612e654e89849ba2c521dc2c3d83903b4900ebde7df1f943c4ee645fc15ecc`.

Actual validation is `.local/dev3000/validation-1793598861243/evidence.json` (also snapshotted in the acceptance directory), with26 HTTP responses and one generated-in-memory disposable Ed25519 login identity. No owner wallet or key file was used; no key, cookie, CSRF token or login signature was persisted in the evidence. It checked:

- Database/API readiness; wrong numeric Host, wrong browser origins and forwarded-host substitution refused; exact credentialed CORS/preflight accepted.
- Actual challenge → exact UTF-8 message signature → login → session. Challenge audience/origin match localhost8792/3000, TTL120s, atomic replay rejected401. Login/session cookie names, HttpOnly/Path=/, SameSite=Strict and120s/3600s lifetimes matched.
- Wrong cookie namespace and attempted use at the source profile returned401. Empty owner account/recording reads and the static configured market catalogue came from actual Rust routes. New database contained0 accounts,0 inputs and0 market samples. Purchase/candidate preparation remained503; non-admin readiness stayed403; missing/wrong CSRF logout stayed403.
- Borrower start/stop retained existing owned processes. One controlled stop/start of only the new profile preserved the same copied executable, authenticated session, core feed UUID/revision and purchase-lineage UUID. The disposable session was then logged out and verified401.
- Validation owner finally stopped its new gateway and PostgreSQL. Database/schema, copied image and marker were preserved for the frontend to start/own. The test did not stop any frontend or older backend.

The seven focused Python helper tests cover unrelated-port refusal, reused-PID refusal, scheduling-state identity regression, changed/added/removed source fixtures, stale active/stopped builds and changed migration refusal. The Rust configuration/cookie test passed; scoped formatting, syntax and AST-only graph update passed. Source-freshness/ownership helper refinements after the actual HTTP run were tested using fake source/process fixtures and read-only status, without repeating the database/auth campaign or rebuilding Rust.

The unqualified scoped Clippy `-D warnings` run failed on the saved, inactive preparation candidate's existing `commit_attempt` argument-count lint (8/7). That separate candidate was preserved. A targeted run passed with all warnings denied except precisely `clippy::too_many_arguments`. This report does not describe the unqualified lint check as passing; no full workspace/test/deny campaign ran.

Development corrections remain recorded: the initial helper compared volatile process scheduling state as part of identity; its owned PID/start/command/hash were independently checked and only its metadata was corrected. The final guard uses start time plus exact command. The first HTTP harness attempted a Host override that Node fetch did not honor; it failed before key generation/login. The corrected numeric-URL/forwarded-host negative requests were actually rejected403. Failed evidence is retained alongside the successful run.

## Handoff state and preservation

Backend validation handles were explicitly stopped before release. A later read-only snapshot independently observed frontend owner `frontend-3605508a-163a-4a47-bff0-5faa77637dee`, gatewayPID52446 and PostgreSQLPID52433, API/database ready with the same build and `source_freshness.fresh=true`. These handles are observations, not permission for this backend chat to stop borrowed frontend resources. Frontend/Origin separately own browser and one-command startup/CtrlC integration checks.

Read-only before/after snapshots retained all10899 prior source immutable rows,519 prior prototype immutable rows and48 P30 purchase-evidence rows. Every old feed UUID/revision, P30 purchase lineage/revision and old listener handle stayed unchanged. Of the23 previously protected files,22 stayed exact; the shared gateway library changed additively as authorized for the new profile. Dedicated new-profile auth/main files and the new module are separately hashed. Existing prototype/source/P30 copied executables were untouched. The saved preparation workspace, worker, transport, candidate schema, interface and design remain inactive and unchanged; the shared gateway library gained the explicit new profile module/readiness route.

Only the new55456 store was initialized/migrated. Its sole validation auth activity used a disposable login and ordinary auth bookkeeping. No existing database was migrated/reset/restored/seeded. No independent verifier recorder, vault keeper or real chain account was touched.

## Connected features and remaining gates

The new frontend can now use real wallet-authenticated sessions, owner authorization, CSRF, configured market metadata, bounded recorded-history/account/status routes and PostgreSQL-backed durable API behavior. The account/recording responses are honestly empty until supported evidence is recorded in this new store. A login is not a purchase or an indexed-account registration.

This profile does not start a recorder, chain indexer, evaluator worker or publisher automatically. It does not fabricate chart history or create a synthetic/paid account to populate the UI. Existing evaluator/order code is retained, but actual registered-account execution was not exercised in this new empty profile. The previously accepted synthetic journey remains separate evidence in its own8790/55450 store and must not be mixed into localhost3000 devnet ownership.

Live market admission remains disabled, production reorder policy unset, lifecycle operator-only, unsupported historical configuration blocked, pending runtime APIs unimplemented and purchase/signing/submission capability inactive. A successful readiness/auth check does not imply live trading, chain finality or completed purchase/dashboard integration. No prior purchase authorization was extended. No chain RPC, transaction, funding, canonical export/build, proof regeneration, other-repository edit, deployment, commit or push occurred.
