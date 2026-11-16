# Running isolated P30 read/auth handoff

The approved isolated profile is running **read/report-only**. No frontend files were changed. Origin may coordinate the frontend's authorized disposable login-only validation; backend restart ownership stays here. Quote creation, wallet preparation and chain submission remain disabled.

| Identity | Actual value |
| --- | --- |
| API / exact Host / audience | `http://127.0.0.1:8791` / `127.0.0.1:8791` |
| Exact browser Origin | `http://127.0.0.1:5174` |
| Gateway PID | `90268` |
| Executable SHA256 | `9e30e9b010d9e156bc63e1a0298ef6948914b934481a0e05c97402693cb7ad96` |
| PostgreSQL | `127.0.0.1:55452/setl8_p30_isolated`, PID `89891` |
| Store marker / installed schema | `p30-isolated-v1` / 14 |
| Login / session cookies | `setl8_p30_login` / `setl8_p30_session` |
| Purchase read lineage / revision | `b527c8cf-d7b3-452c-991f-1905b988bd1b` / `3` |

Build/config/handles: `.local/p30-isolated/services.json`; startup logs: `.local/p30-isolated/gateway.log`, `postgres.log`; tested build preflight: `.local/purchase-foundation/p30-activation-preflight.json`. The immutable copied executable is `.local/p30-isolated/bin/setl8-gateway-9e30e9b010d9e156bc63e1a0298ef6948914b934481a0e05c97402693cb7ad96`.

## Exact HTTP/auth contract

Use `fetch` with `credentials:"include"`. Cookies are HttpOnly, Path `/`, SameSite Strict; they are host-scoped, so the distinct names prevent collision with 8788/8790. Do not manually read or rename them. Only numeric-loopback Host and Origin above are accepted; `localhost`, other ports, wildcard/null Origin and cross-site fetches are refused. POST requires exact Origin and `Content-Type:application/json`. GET can omit Origin for native clients; a supplied Origin must match.

- `POST /v1/auth/challenge` with `{"wallet":"<base58 public key>"}` sets the login-binding cookie and returns the exact UTF-8 `message`, `challenge_id`, audience, browser Origin and expiry. Sign that exact message for login only; signature encoding is 64-byte Ed25519 as hex.
- `POST /v1/auth/login` with `wallet`, `challenge_id`, `message`, `signature_hex`, retaining the binding cookie. Response sets the P30 session cookie and returns `csrf_token` and session expiry. Session duration is one hour. Authentication signatures are separate from transaction/order signatures.
- `GET /v1/auth/session` returns the authenticated wallet/expiry/CSRF token. Mutations after login, including logout and disabled purchase requests, require `X-Setl8-Csrf`.
- `POST /v1/auth/logout` with JSON `{}` and CSRF revokes only that session; use this to clean up disposable validation. Do not use logout-all for this task.

Allowed preflight returns 204 with exact `Access-Control-Allow-Origin`, credentials `true`, methods `GET, POST, OPTIONS`, headers `Content-Type, X-Setl8-Csrf, Last-Event-ID`, max-age300, and `Vary:Origin`. A rejected Origin gets no allow-origin header. Responses use no-store and nosniff. Ordinary errors are JSON `{"api_version":"1","error":{"code":"...","message":"..."}}`.

## Routes and disabled capabilities

All frozen purchase routes are registered. The public DTO bytes in `contracts/purchase-draft-v1.d.ts` remain SHA `e2a5cd5b8a69699646036e2f4492ebc27b6566ddbb44de96fbbecdcf4a8a529b`.

| Route | Authenticated behavior now |
| --- | --- |
| `GET /healthz` | 200 alive under Host/Origin guard; no login needed |
| `GET /v1/status` | P30 observer profile; quote/preparation/submission disabled; historical runtime fingerprints retained |
| `GET /v1/owned-accounts?deployment_id=p30-devnet-rehearsal-v1&limit=25` | Owner-scoped fixed-cutoff page; max limit100 |
| `GET /v1/owned-accounts/{account_hex}?deployment_id=p30-devnet-rehearsal-v1` | Owned-account read or404; deployment query is required |
| `GET /v1/purchases?deployment_id=p30-devnet-rehearsal-v1` | Owner-scoped tracking page; currently empty in this store |
| `GET /v1/purchases/{purchase_id}` | Own durable attempt/status or404 |
| `GET /v1/purchase-quotes/{quote_id}` | Own immutable quote or404; none created here |
| `GET /v1/purchase-catalog?deployment_id=p30-devnet-rehearsal-v1` | 503 `purchase_preparation_disabled` |
| `POST /v1/purchase-quotes`, `POST /v1/purchase-attempts` | 503 `purchase_preparation_disabled` after valid session/CSRF/body |
| `POST /v1/purchases`, `POST /v1/purchase-attempts/{id}/uncertain` | Tracking only for an existing owned durable context; no broadcast or automatic repayment |

Missing session is401, wrong Host/Origin/CSRF403, another owner's record404, malformed contract400, conflict409, oversized purchase body413, oversized purchase URI414, rate limit429. Purchase body and URI bounds are4096bytes; response bound256KiB. Global request admission remains32 in flight /2400 per minute; tracking mutation limits10 committed requests per wallet/operation/minute remain. `/readyz` is admin-only; this profile intentionally has no admin wallets. It is not a frontend readiness endpoint.

The active store contains **one recorded public A1 origin/current-pair view**, not a wallet-wide scan. A disposable login sees an empty own page and receives404 for A1. A1 owner-authenticated HTTP was not tested and must not be impersonated. Actual A1 keys were not read. Imported evidence is real recorded devnet RPC data; manufactured quote/attempt/auth fixtures were confined to disposable validation stores. New active `accounts`, `ordered_inputs`, `market_samples` and `purchase_records` counts are all zero.

Public ownership is explicitly projected after internal hash checking: no `origin_evidence`, current-pair diagnostics/expiry fields or `received_unix_ns_per_source` leak into the frozen DTO. They remain in immutable internal records. `indexing.state:"indexed"` means ownership projection and requires its origin reference; partial history with `finalized_scanned_through_slot:null` is valid. Indexing is independent of quote match and evaluator readiness. Mismatches yield blocked verification, observed actual charge and null verified-account link. Unknown/ambiguous fee comparison yields blocked plus `quote_match:"not_checked"`, not an invented mismatch.

## SDK mapping, time and transaction boundaries

`DeploymentRef.sdk_artifact_sha256` is the backend **source archive** `b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f`. Browser npm archive is separately `3e33090cf9193fd909f57ed75e10f9e59b9409e3c8a8f6c186272d8ee185f86d`. Both map exactly to version `0.1.0-dev.5`, profile `p30-devnet-2026-10-31-v1`, descriptor `077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6`. No hash substitution, dynamic repin or broad runtime/SDK upgrade is permitted.

Recorded chain state is the checked pair **at its explicit finalized slots/receive times**, not a continuing current-state guarantee. Captured A1 pair slots are517371424/517371433, phase2/status0, and these observations are now historical. They cannot activate quotes. Prototype policy is evidence max age60s, quote lifetime30s capped by oldest evidence expiry, fail on missing/future/backward-clock evidence and explicit re-review on value/counter change. This policy is implemented/tested; HTTP quote admission stays off.

`POST /v1/purchase-attempts` is a durable **pre-wallet** public-context acknowledgment: commit original wallet/deployment/request/quote/account/exact-message/blockhash/height before responding. Acknowledgment proves no wallet action or submission. P30 future preparation requires fresh nonnull blockhash/expiry and revalidation; immutable context cannot silently change. `POST /v1/purchases` is only a later signature report. Unknown/lost responses require reconciliation before another payment.

The SDK's legacy single-open,400000-CU-limit+open, and limit+optional exact-u64-price+open receipt shapes are supported offline. Actual single-open replay remains separate from disposable synthetic budgeted executions. On-chain open_account signs the tier/accounts, **not a maximum token debit or quote expiry**; it reads price/fee at execution. Off-chain TTL does not enforce a debit cap. Further quote/wallet activation needs explicit review of that limitation and fresh acquisition/blockhash/producer integration. No submission path is enabled.

## Checks and operation

Actual8791 smoke passed: login, correct cookies/audience, credentialed CORS/preflight, wrong Host/Origin rejection, unauthenticated401, owner-scoped empty page, A1 cross-owner404, missing-CSRF403, valid-CSRF disabled quote503, disabled status, logout and revoked-session401. Only its disposable session was revoked. Disposable fixture checks additionally cover restart-safe unknown attempts, idempotency, mutation limits, fixed pagination/concurrent appends, exact public DTO keys, raw provenance integrity and mismatch/ambiguous reconciliation independent of ownership. SDK budget/freshness tests pass. No full campaigns were rerun.

Source/prototype databases and processes are unchanged. The earlier unattributed source on-disk executable difference stays documented; it was neither overwritten nor restarted here. Schema13 was the earlier bookkeeping stage; schema14 adds provenance/public projection support only in the new marked store. Source/prototype remain schema12. No frontend, verifier, keeper or canonical repository was changed.

Backend status command: `python3 tools/p30_isolated_profile.py status`. To stop **only this tracked new profile**, `python3 tools/p30_isolated_profile.py stop` gracefully signals its identified gateway then stops its dedicated PostgreSQL directory. This stop command was not exercised against the running service; private fixture shutdown was exercised. Both new services are deliberately left running for Origin's read/auth integration review.
