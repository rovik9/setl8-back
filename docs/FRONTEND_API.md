# Frontend API and wallet authentication, development v1

This handoff describes the implemented loopback backend after milestone 4. It serves recorded state under the accepted historical runtime/SDK pins. It does not enable live market admission, lifecycle application, a signer, independent verdicts or publication/chain reconciliation. TypeScript request/response contracts are in [frontend-v1.d.ts](../contracts/frontend-v1.d.ts). No frontend repository was changed.

## Local setup and identities

From the backend repository root:

```sh
python3 tools/provision_sdk.py
cargo build -p setl8-gateway --locked
tools/local-postgres.sh start
export SETL8_DATABASE_URL=postgresql://127.0.0.1:55438/setl8_back_local
target/debug/setl8-gateway migrate
target/debug/setl8-gateway serve config/gateway-local.json
```

The executable binds only `127.0.0.1:8788`; its fixed audience is `http://127.0.0.1:8788`. The default browser origin is exactly `http://127.0.0.1:5173`. To change the frontend port, supply a different explicit numeric-loopback HTTP origin in a separate local config. `localhost`, a different scheme/host, wildcard origins, URL paths and production audiences are refused. Neither forwarded headers nor client-provided roles/admin lists determine trust. Responses require `Host: 127.0.0.1:8788`; HTTP tests use ephemeral loopback listeners with that explicit Host. The runtime and SDK remain source-only development pins.

`config/gateway-local.json` intentionally has an empty `admin_wallets` array. It contains no production identities. Local tests inject disposable, runtime-generated **public** wallet identities into server configuration; their private keys remain in test memory. For an explicit local test configuration, add only a disposable public base58 identity to a separate config. Maximum 32 unique valid admin identities; no frontend API can change this list. Reload requires an explicit gateway restart. Admin access is read-only; it does not grant trading, lifecycle, hold/release, configuration, payout or signing authority.

## Browser login and sessions

Use credentialed fetch requests. Every POST, including challenge/login, requires the exact configured `Origin` and `Content-Type: application/json`. Browser requests must come from the configured origin; a present different/null origin or cross-site fetch metadata is refused even for reads. CLI GETs may omit Origin while supplying a valid cookie. CLI POSTs must set the configured Origin as well. CORS permits credentials and the exact configured origin, GET/POST/OPTIONS, Content-Type, X-Setl8-Csrf and Last-Event-ID. There is no wildcard CORS. Browser attribute semantics are documented by [MDN Set-Cookie](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Set-Cookie); this implementation uses the explicit local attributes described below.

1. Obtain the actual Solana wallet's base58 public key. POST `/v1/auth/challenge` with `{ "wallet": "BASE58_PUBLIC_KEY" }` and `credentials: "include"`. The server creates a 256-bit random challenge ID, a separate 256-bit nonce, and a browser-binding HttpOnly cookie. The response has `challenge_id`, wallet, audience, browser_origin, issued_unix_s, expires_unix_s, message, encoding and signature_encoding. A new challenge replaces the browser-binding cookie; complete one login challenge at a time in a browser.
2. Show/verify the returned wallet, audience, browser origin and validity period. Ask the wallet's ordinary **message signing** method to sign `new TextEncoder().encode(challenge.message)` exactly. Do not trim, reformat, append a newline, JSON-encode the message, sign a transaction, or use SDK order signing bytes for login. A wallet adapter's `signMessage(Uint8Array)` is the expected frontend abstraction; actual browser wallet compatibility has not been exercised.
3. POST `/v1/auth/login` with `challenge_id`, `wallet`, the unchanged `message`, and `signature_hex` (64 returned signature bytes encoded as 128 hex characters), again with credentials included. No client timestamp, expiry, role, session key or delegated signing key is accepted. Strict [ed25519-dalek verify_strict](https://docs.rs/ed25519-dalek/2.2.0/ed25519_dalek/struct.VerifyingKey.html#method.verify_strict) verification, browser-cookie hash, exact wallet/message/audience/current browser-origin and database-time expiry must all match. A row lock and conditional update atomically consume the challenge and create one session. Invalid attempts do not consume it; two simultaneous correct requests yield one success and one 401. Lost successful login responses require a fresh login; replay is rejected.
4. Login sets an opaque 256-bit session cookie and returns wallet, server expiry and csrf_token. GET `/v1/auth/session` recovers wallet/base58 and wallet_hex, server-derived admin_read, expiry, csrf_token and the explicit trading-authority/lifecycle flags. Store CSRF state only as needed in frontend memory. Cookies are host-only, `HttpOnly; SameSite=Strict; Path=/`; the local HTTP cookies are named `setl8_local_login` and `setl8_local_session`. Session tokens are never returned in JSON, URLs or SSE IDs and are stored in PostgreSQL only as SHA-256 hashes. Browser JavaScript must not copy them into localStorage.
5. Authenticated mutations additionally require `X-Setl8-Csrf: <csrf_token>`. This token is derived with its own domain from the high-entropy opaque session token. Exact Origin, JSON preflight and session-bound CSRF checking are complementary checks. POST `/v1/auth/logout` with `{}` revokes the current session and expires its cookie. POST `/v1/auth/logout-all` revokes every session for the authenticated wallet; other browsers' cookies subsequently fail. There is no arbitrary-wallet revocation HTTP endpoint.

Exact message template, UTF-8, LF line endings, **no final LF**:

```text
Setl8 Wallet Login v1
Purpose: authenticate browser reads; no order or transaction authorization
Wallet: <canonical base58 public key>
Audience: http://127.0.0.1:8788
Browser-Origin: http://127.0.0.1:5173
Challenge: <64 lowercase hex characters>
Nonce: <64 lowercase hex characters>
Issued-Unix-Seconds: <database Unix seconds as decimal>
Expires-Unix-Seconds: <issued + 120 as decimal>
```

Challenges last 120 seconds. Sessions have a fixed server-controlled one-hour lifetime with no sliding extension. PostgreSQL time decides expiry/consumption/revocation; cookie Max-Age is an additional browser bound. Authentication wall time never enters the evaluator. The trusted **local operator CLI**, separate from browser/admin-read authority, can revoke a wallet's sessions:

```sh
target/debug/setl8-gateway revoke-wallet DISPOSABLE_BASE58_PUBLIC_KEY
```

The HTTP-loopback cookie configuration is a deliberate local-only mode. TLS/Secure-cookie deployment, reverse-proxy trust, production origin/admin policies, browser wallet tests and independent security review are future integration work; this is not production authentication certification. SameSite behavior requires the frontend/API to use the same numeric loopback host. A frontend served as `localhost` will not work with this configuration.

## Authorization and visibility

Account ownership is the actual trader public key in `accounts.initial_config.params.trader`, whose origin is immutable. Every account/private-evidence query, including old overview, intent and journal routes and every SSE connect/reconnect, starts with that owner-or-server-admin predicate. Foreign guessed accounts and nonexistent accounts both return 404 after authentication; this avoids an account-existence oracle. Invalid account format returns 400. Global admin routes return 403 to authenticated non-admins. `admin_read` comes only from server configuration.

Only GET `/healthz` is public; `{ "status": "alive" }` says process liveness. `/readyz` is now an admin read proving local database reachability, and `/v1/status` requires login. Recorder runs/health, global lifecycle review and reconciliation are admin-only. Shared market catalog and recording metadata/observations require login, and never expose account-private data. No raw RPC/body, arbitrary SQL, whole-history, operator mutation or lifecycle-application HTTP endpoint is provided.

## Routes and contracts

All routes below are implemented. GET has no body. Request objects with declared fields reject unknown fields; login/challenge and SignedIntent are strict. Query objects reject unknown query fields. Empty logout bodies are conventional and ignored by the handler; body/media/origin/CSRF limits still apply.

| Method / route | Authorization | Request / response contract |
| --- | --- | --- |
| POST `/v1/auth/challenge` | Configured Origin, JSON, abuse limits | ChallengeRequest → Challenge; browser-binding cookie |
| POST `/v1/auth/login` | Configured Origin, bound challenge cookie, wallet signature | LoginRequest → Login; opaque session cookie |
| GET `/v1/auth/session` | Session | Session identity and CSRF token |
| POST `/v1/auth/logout` | Session + Origin + CSRF | `{}` → `{api_version, logged_out:true}` |
| POST `/v1/auth/logout-all` | Session + Origin + CSRF | `{}` → `{api_version, all_wallet_sessions_revoked:true}` |
| GET `/v1/accounts` | Owner list; admin can list all | Page<AccountSummary>, lexical account cursor |
| GET `/v1/accounts/{account}` | Owner/admin | AccountOverview, config, cursors, current persisted canonical view or null, feature/finality flags, read update cursor |
| GET `/v1/accounts/{account}/positions` | Owner/admin | StatePart<Position>; rows null while no committed evaluator view exists |
| GET `/v1/accounts/{account}/pending-orders` | Owner/admin | StatePart<PendingOrder>; canonical pending state, no invented completion |
| GET `/v1/accounts/{account}/intents/{nonce}` | Owner/admin | IntentStatus or 404; nonce is an unsigned u32 decimal path |
| GET `/v1/accounts/{account}/activity` | Owner/admin | Page<Activity> ordered by input_seq, input and stored outcome/refusals/hash, snapshot update cursor |
| GET `/v1/accounts/{account}/journals` | Owner/admin | Page<Journal>, exact persisted canonical payload and current publication_state |
| GET `/v1/accounts/{account}/publication-attempts` | Owner/admin | Page<PublicationAttempt>, exact prepared message/hash/context, no signer/submission claim |
| GET `/v1/accounts/{account}/chain-observations` | Owner/admin | Network query + LifecyclePage filtered to this account |
| GET `/v1/accounts/{account}/updates` | Owner/admin, live session | SSE described below; one account per connection |
| POST `/v1/accounts/{account}/intents` | Actual owner session + Origin + CSRF **and independent actual trader intent signature** | Existing SignedIntent `{nonce: <JSON u32>, order:<48-byte hex>, signature:<64-byte hex>}` → IntentReceipt; admin read alone cannot submit |
| GET `/v1/markets` | Session | MarketCatalog, 21 pinned launch identities/feed hashes, launch hash, admission disabled |
| GET `/v1/market-recordings` | Session | Page<Recording>, explicit stream/purpose/cursors, recording-only flags; choose the stream explicitly |
| GET `/v1/markets/{market}/observations?stream=STREAM` | Session | MarketRead; latest distinct stored normalized sample in that stream, or rows=[]/available=false; no automatic cross-stream merge |
| GET `/v1/admin/recorder-runs` | Admin | OperatorPage of persisted runs/config/trace state |
| GET `/v1/admin/recorders/{run}` | Admin | RecorderHealth; process pulse, ownership, transport freshness and coverage remain separate |
| GET `/v1/admin/lifecycle-observations` | Admin | Network query + LifecyclePage, full parked/prior-delivery provenance, no application |
| GET `/v1/admin/reconciliation/{network}` | Admin | ReconciliationPage with blocked_reason and ordered evidence |
| GET `/v1/status` | Session | Source fingerprints/profile, deployment_verified=false and admission/lifecycle flags |
| GET `/readyz` | Admin | `{api_version:"1", status:"ready", scope:"local_database_only"}` |
| GET `/healthz` | Public | `{status:"alive"}` |

AccountOverview.chain_origins is bounded at 100 configured-network origin rows. These are explicitly recorded evidence with deployment_verified=false, not deployment attestation. The canonical runtime itself bounds positions at eight and pending orders at ten. Account view remains null until actual processing commits; an empty array from an existing view means recorded canonical emptiness. Worker liveness/error, received/processed input cursors, evaluator clock/state, publication progress and chain finality are separate fields.

Pagination defaults to 25, accepts `limit=1..100` and uses an exclusive `after`. Account list uses lowercase 64-character account hex; activity uses input_seq; journals use work_id; attempts use attempt_id; recordings use stream; admin runs use run_id; reconciliation uses evidence_id. Cursors/limits travel as decimal/string query text. Account/private pages and recordings fetch one extra row; `next_after=null` means there is no further row in that request snapshot. No OFFSET or arbitrary sort/SQL is accepted. M3 admin runs/reconciliation retain their earlier next_after convention (last returned ID even at EOF); an empty rows page ends traversal. Later appends or updates can appear on later requests: keyset pages preserve identity/order, not a frozen multi-request status snapshot.

Example:

```text
GET /v1/accounts?limit=25
GET /v1/accounts?limit=25&after=<previous next_after>
GET /v1/accounts/<account>/activity?limit=25
GET /v1/accounts/<account>/activity?limit=25&after=25
GET /v1/accounts/<account>/journals?limit=10&after=0
GET /v1/accounts/<account>/chain-observations?network=<network>&limit=25
GET /v1/admin/lifecycle-observations?network=<network>&after_slot=<slot>&after_index=<index>&limit=25
```

Lifecycle pages use the pair `(slot,event_index)` within an explicit network. Default start is `(-1,-1)`; supply both after_slot and after_index for continuation. Response next_after has after_slot and after_index. Only the finalized review view appears here; confirmed/orphaned chain evidence remains preserved in SQL without being promoted into this view. `parked_operator_review` means no delivery receipt; `already_delivered` retains prior milestone evidence and its input/hash. Neither status causes runtime application. Global reconciliation details are admin-only.

## Exact units and honest status

Every number in read responses, even small market/source/phase/nonce values, is a decimal **string**; booleans and null remain typed. This includes embedded response copies of config, journal, decoded effect, context and input objects. Their SQL/canonical encodings are unchanged. Do not feed these display copies back into a canonical decoder. The compatibility trading POST keeps its existing JSON u32 nonce (exactly representable), and order/signature hex; SDK remains the sole owner of canonical order bytes and signing_message. The session signs no intent and generates no delegated key.

- Balances, size, P&L, margins and the monetary floor/tally fields are integer micro-USD (10^-6 USD). Quantity is signed/unsigned 10^-6 base units according to the canonical field. avg_entry_e12, sl, tp and order price fields are 10^-12 USD. A zero SL/TP means the canonical zero value, not evidence of a completed protective action.
- Normalized observation value_e18 is signed integer 10^-18 USD. source_ns/receive_ns/provider_time_ns and *_unix_ns are Unix nanoseconds. Auth *_unix_s and evaluator clock/opened_time/lock_until/position timer times are Unix seconds. fee_day is the canonical 22:00-UTC rollover index, not a Unix timestamp. CU, event/input/revision counters and byte counts are unscaled integers. See the retained runtime source for internal engine fields; no backend financial calculation is added.
- GMX source=2 uses provider updatedAt milliseconds converted exactly to ns, with source/receive times distinct. Hyperliquid source=4 selected oraclePx responses lack provider time: provider_time_ns=null and the preserved timestamp_basis says receive time under accepted decision 54. Never display zero provider latency for this absence.
- Observation endpoint returns the latest **distinct persisted market_samples candidate** ordered by capture sequence in the requested stream. Repeated identical provider samples can deduplicate, so receive_age_ns can predate later raw captures. Capture/normalization cursors expose that distinction. The endpoint does not claim the last raw response was valid. Signed source_age_ns and receive_age_ns are database-clock diagnostics, can be negative, and choose no quality/staleness/trading threshold. Raw/envelope hashes and endpoint/transport identity remain linked. No prices fill gaps.
- `purpose` retains live_record_only versus synthetic_test. `recording_only=true`, `executable_quote=false`, `coverage_complete=false`, live admission disabled and null production reorder window are unconditional. Catalog max_age_secs is recorded canonical configuration, not authorization to execute these observations.
- received = SQL-committed intent receipt; evaluator_accepted = recorded canonical acceptance; refused = a refusal detail actually persisted; executed = existing Fill/Close evidence mapped by the accepted backend; none implies chain finality. Full cancel/SL-TP/pending-trigger completion remains unavailable. completion=null and complete_outcomes_available=false are explicit. No new runtime refusals() call/dependency was added.
- Journal pending/prepared/submitted/finalized/quarantined is the persisted publication-state label; a prepared attempt means only exact message preparation. chain_reconciliation_available=false, publication_reconciled=false and chain_finality unavailable remain separate. Current code does not submit, reconcile or synthesize finalized intents. A synthetic test or earlier stored state is not deployed-chain proof or an independent verifier verdict.

## SSE snapshot and reconnect contract

SSE fits the one-way read dashboard and existing Axum HTTP stack; cookie credentials and browser reconnect IDs work without a bidirectional command protocol or broker. See [MDN SSE semantics](https://developer.mozilla.org/en-US/docs/Web/API/Server-sent_events/Using_server-sent_events) for the browser event/id mechanism. Only **account read invalidations** are streamed now. Market recordings/catalog, recorder health and chain-review/reconciliation use bounded authenticated polling. Complete outcome events, actual publication/finality/verdict events and automated lifecycle application await their canonical/service handoffs; they are not simulated here.

For the initial connection, GET `/v1/accounts/<account>/updates` with the session cookie. It returns `text/event-stream`. The first event is `snapshot`, whose data is AccountOverview and whose SSE `id` equals its update_cursor. A repeatable-read transaction sees account state, origin rows and the revision boundary consistently. Revisions begin when migration 0010 is installed; previous state is covered by the initial snapshot rather than fabricated historical update rows.

PostgreSQL triggers transactionally append durable invalidations for account changes (including receipts/processed view/worker state), intent-state changes, journal work/state publication-attempt creation and immutable origin attachment (migration 0011). The singleton revision row is locked until commit; a later committed revision cannot overtake a still-pending lower revision as a naked sequence could. Snapshot and catch-up use repeatable-read prefixes. There is no in-memory-only wakeup or broker. This conservative singleton introduces a write serialization point; launch-scale throughput is unmeasured.

An `invalidate` event has id `<feed UUID>:<account hex>:<decimal revision>` and data `{api_version, account, revision, changed_table, action}`. Treat the entire ID as opaque. It means refetch account reads; it is neither an outcome stream nor a state/finality assertion. Reading a newer snapshot while processing an older invalidation is safe; retain the newest snapshot cursor and ignore older invalidations. Each page is at most 50 revisions, polled every 500 ms. Heartbeat comments every ten seconds carry no cursor and prove no market/account readiness. Time-derived worker liveness and recorded-data ages can change as time passes without a database write; refresh those with bounded polling. The stream covers persisted changes, not every passage-of-time age value.

Reconnect by sending `Last-Event-ID: <last received id>` or `?cursor=<encoded last id>` when constructing a new browser EventSource. A native EventSource reconnect sends Last-Event-ID itself; that header takes precedence over its unchanged URL query cursor. A reconnect starts with `connected` (no new ID) and then catches up persisted invalidations strictly after the supplied ID. No-state-change reconnects remain open. Authorization and database session expiry/revocation are checked on each new connection and each polling cycle; account ownership is immutable and admin configuration is fixed for that server process. There is no session credential in the URL.

```js
const api = "http://127.0.0.1:8788";
const account = "<32-byte lowercase account hex>";
// Login must already have completed with credentialed fetch.
let lastId = null;
let events;
function connect() {
  const suffix = lastId ? `?cursor=${encodeURIComponent(lastId)}` : "";
  events = new EventSource(`${api}/v1/accounts/${account}/updates${suffix}`, {withCredentials: true});
  events.addEventListener("snapshot", e => { lastId = e.lastEventId; renderRecordedState(JSON.parse(e.data)); });
  events.addEventListener("invalidate", e => { lastId = e.lastEventId; refetchAccountReads(); });
  events.addEventListener("session_closed", () => { events.close(); clearPrivateState(); requireFreshLogin(); });
  events.addEventListener("resync_required", () => { events.close(); lastId = null; connect(); });
  events.addEventListener("reconnect", () => { events.close(); connect(); });
  events.onerror = async () => {
    // Native EventSource hides HTTP status. Stop retry storms and inspect session;
    // on 401, clear private state and login; on valid session but bad/stale cursor,
    // fetch a new overview/snapshot and construct a new connection.
    events.close(); await inspectSessionAndReconnectOrResync();
  };
}
```

This is integration pseudocode, not a browser-tested helper. Applications must cancel obsolete fetches when accounts/wallets change, avoid reconnect storms with bounded backoff, and discard private state on logout/session closure. Check HTTP errors via fetch if a new EventSource fails. Only a successfully applied event's ID should become the application's durable reconnect cursor; a refetch notice may require refetch before persisting that cursor.

Bounds and failures:

- At most 16 active SSE connections per gateway and two per session, one account subscription per connection. Disconnected bodies release permits when the producer notices closure (normally within one polling interval). Ordinary in-flight requests are capped at 32 per process.
- The producer mailbox holds eight bounded events; snapshot JSON is at most 256 KiB, notices are small. Overflow discards pending delivery and emits `resync_required` with code slow_consumer, then closes. Terminal session/resync events take priority over queued private data. Bytes already released to HTTP cannot be recalled. No unbounded application buffer is created; transport/OS buffering remains separate.
- More than 1,000 pending revisions for that account yields HTTP 410 resync_required before streaming, or a terminal resync_required event on an existing stream. A mismatched database feed identity or cursor below retained floor also requires resync. A cursor ahead of the database returns 409 cursor_ahead; a malformed/cross-account cursor returns 400. These conditions never silently restart at the present revision.
- No read-update deletion/compaction policy is installed; records remain durable. The bounded catch-up distance can expire a cursor even while history is retained. Each connection rotates after five minutes, returning a reconnect event without advancing its cursor. Session lifetime remains independent.
- On expiry/revocation, session_closed terminates an existing stream at the next DB validation (normally 500 ms, plus any in-flight dependency query). On DB failure, resync_required/dependency_unavailable closes it; reconnect after recovery and inspect session. There is no cached-auth fallback. Gateway Ctrl-C signals connections to close, with an eight-second outer shutdown grace.
- The gateway refuses isolated restore-verification database names. If an explicitly approved future recovery restores an older backup into the dedicated source database, keep the gateway stopped and run the trusted local `setl8-gateway reset-read-lineage` command **before serving that restored lineage**. This atomically generates a new read-feed UUID, revokes all stored sessions and consumes all outstanding login challenges, without modifying account/input/history data. Restored pre-logout sessions cannot revive authentication. All browsers must log in again; old cursors receive 410 after reauthentication. An offline clone/restore is not safe to advertise as the same continuously advancing read lineage. No older SQL backup was promoted to the serving database for milestone 4. The reset command itself was exercised locally after stopping the gateway, preserving account/input/history data.

## Errors, bounds and compatibility

JSON errors share `{ "api_version":"1", "error":{ "code":"...", "message":"..." } }`. Storage/query internals, signatures, cookies and raw provider bodies are not reflected. Typical cases:

```json
{"api_version":"1","error":{"code":"unauthenticated","message":"Valid wallet session required"}}
{"api_version":"1","error":{"code":"forbidden","message":"Access denied"}}
{"api_version":"1","error":{"code":"not_found","message":"Resource unavailable to this identity"}}
{"api_version":"1","error":{"code":"nonce_conflict","message":"Nonce already used with different signed content"}}
{"api_version":"1","error":{"code":"resync_required","message":"Fetch a new snapshot; cursor outside bounded catch-up"}}
```

400 invalid syntax/path/query/cursor; 401 missing/expired/revoked session or invalid login/canonical signature; 403 Origin/CSRF/host/admin or mutation-role denial; 404 missing or inaccessible account-private resources; 405 unsupported method; 409 nonce conflict/cursor ahead; 410 resync required; 413 request body limit; 415 wrong media type; 422 typed JSON/body shape; 429 bounded request/auth/connection pressure (Retry-After:60); 503 storage/entropy/timeout/response bound. A mutation timeout/503 may follow a committed write: retry the identical signed intent to resolve its receipt, or start a new login challenge after a lost login response. API code distinguishes these cases without exposing foreign account existence.

Request bodies are at most 16 KiB; body receipt timeout is three seconds, ordinary handler timeout eight seconds, read/challenge/login transaction statement timeout two seconds, non-stream response bound 256 KiB. Header content is capped at 16 KiB in application middleware; Hyper may reject malformed framing before application JSON handling. Shared local process rate is 2,400 requests/minute; persistent auth limits are 120 challenge attempts/minute globally, five per valid wallet/minute, and 240 login attempts/minute globally. Challenges cap at 256 live retained rows; sessions cap at 16 per wallet/4,096 total. Expired/consumed-challenge lifetime and expired/revoked session cleanup is lazy on auth activity, not a background job. Wallet-counter retention is at most ten minutes of globally bounded successful challenge scopes; unused global counters are fixed. Counters survive server restarts; process limits intentionally share loopback clients and are provisional local abuse controls, not production identity/rate policy or internet DoS certification. Failed malformed bodies are also subject to the process cap. PostgreSQL failure fails authenticated access closed.

`/v1` and api_version="1" identify this development frontend contract. Decimal strings/units, ownership, cursor scope, state meanings and signature bytes cannot change silently; incompatible changes need a new version/handoff. Additional response fields may be introduced; clients should ignore them and handle unknown persisted status/reason strings honestly. The opaque embedded recorded JSON preserves evidence, not a promised canonical input codec.

**Compatibility change from milestone 1:** old account/intent/journal/status reads now require authentication and owner/admin authorization; readiness is admin-only. Journals now return a bounded page rather than an unbounded array. Trading POST additionally requires actual-owner login/CSRF, while retaining independent trader-signature verification and durable idempotency. Old unauthenticated milestone-1 recovery_drill.py HTTP assumptions are historical and are superseded by milestone-4 HTTP tests; its earlier evidence remains unchanged. No automatic lifecycle/configuration route has been introduced. Full public archive release and a production auth configuration remain future work.

## Recorded market history and chart data, milestone 5

The additive authenticated GET routes below implement history gap 1 from the frontend's INTERFACE_GAPS.md. The existing latest-observation route and all earlier account/session/SSE contracts are unchanged. The frontend repository remains read-only. The detailed backend aggregation contract is [RECORDED_MARKET_HISTORY.md](RECORDED_MARKET_HISTORY.md); typed responses are RecordedObservationPage and RecordedCandlePage in [frontend-v1.d.ts](../contracts/frontend-v1.d.ts).

| Route | Required query | Optional query | Response |
| --- | --- | --- | --- |
| `/v1/markets/{market}/history` | stream, from_ns, to_ns | limit, cursor | RecordedObservationPage |
| `/v1/markets/{market}/candles` | stream, from_ns, to_ns, interval_s | limit, cursor | RecordedCandlePage |

The existing wallet session is required, with the same exact Origin/Host/CORS/error/request rules. These are shared recorded-market reads, like the existing market observations route; no admin role or account owner is required, and no account-private evidence is exposed. Select a stream explicitly using `/v1/market-recordings`; there is no automatic live/synthetic selection, provider blend or stream merge. Every response repeats immutable purpose (`live_record_only` or `synthetic_test`), accepted market/feed/source identity, recording-only/non-executable flags and the normalization contract's timestamp_basis. These APIs never record/fetch a provider response, start a recorder, apply lifecycle/configuration, or deliver a price to the evaluator.

All timestamps/prices/counters are exact decimal strings. Query from_ns and to_ns are unsigned u64 **Unix nanoseconds** defining `[from_ns,to_ns)`. Upper-bound samples are excluded; lower-bound samples are included. Prices, including OHLC, are integer e18 USD. The chart axis is `source_ns`, which means `provider_updatedAt_ms` for GMX and `receive_time_decision_54_provider_time_absent` for Hyperliquid. Preserve labels and null provider_time_ns; an HL receive-time candle is not an exchange/provider-timestamped candle. Do not use JavaScript Number for these values. Use BigInt/decimal-safe formatting and convert only explicit chart-library display coordinates at the UI boundary, with their units stated; never round the API values and feed them back as protocol amounts.

Observation history contains the existing distinct market_samples candidates, ordered by `(source_ns numeric,capture_seq,semantic_key bytewise)`, with their complete NormalizedObservation and references. This is not every raw frame or every provider tick. GMX same-feed/source-time/value duplicates are absent from the chart input while their raw/normalization receipts remain. HL equal prices at different receives remain distinct because provider timestamp/sequence is absent. Identical-source-time conflicting values are retained and their capture/semantic order is explicit. Surrogate sample allocation order is not a tie-breaker.

Candle intervals are the decimal strings `"1"`, `"60"`, `"300"`, `"900"`, `"3600"` seconds: one second, one minute, five minutes, fifteen minutes and one hour. Buckets align to Unix epoch UTC boundaries, with width interval_s * 1,000,000,000 ns. Open/close select first/last in the observation order; high/low use exact i128 comparison and equal extrema retain the first reference in that order. No averaging or floating arithmetic is used. Candles aggregate recorded **price samples**, with sample_count rather than a trade count. There are no volume, exchange trade, spread, bid/ask or executed-candle fields.

Only nonempty buckets are returned. Empty intervals, unrecorded history and recording gaps are not interpolated or carried forward. bucket_start_ns/bucket_end_ns describe the full aligned bucket. sample_from_ns/sample_to_ns describe its intersection with the requested range; range_clipped=true marks a partial boundary aggregate. A mathematically aligned bucket_end_ns can exceed u64::MAX when the requested range is at the u64 timestamp limit; it is still an exact decimal string. range_clipped=false does **not** mean complete provider coverage, closed/finalized market data or absence of gaps. Every response/candle says finalized=false.

### Cutoffs, continuation and provenance

The first page reads one repeatable-read prefix: cutoff.normalized_through=N and raw_capture_through=R, with policy SHA-256, current database read-lineage identity and raw envelope hashes at N/R. Only distinct samples with capture_seq<=N contribute. The normalizer atomically commits samples/results and its cursor, so later normalization and captures cannot enter that frozen prefix. The API uses immutable observations directly; there is no candle materialization, rebuild command, cached snapshot or new progress/recovery cursor. Querying the same prefix after an HTTP process restart recomputes the same page.

Continue with the same route, stream, market, range and interval, supplying the opaque next_cursor. Page size can change (1..100, default 100); other scope changes return 400. The cursor is versioned hex-JSON for server use, not a wallet token or signed source attestation. Do not decode/construct it in the frontend. Every page rechecks the wallet session, scope, cutoff bounds, immutable policy and prefix anchors. next_cursor=null/has_more=false ends the fixed range. range_point_count counts **all nonempty candles or distinct observations in this bounded range**, not only the current page. distinct_samples_in_range always counts candle inputs.

Every response also returns observation_cursor: an opaque start cursor for `/history` with **the same stream/market/from/to and the exact same cutoff**, omitting interval_s. This lets the frontend inspect a candle's contributing immutable observations even after newer data arrives. Open/high/low/close references retain capture sequence, semantic key, source/receive/provider times, timestamp basis, raw/envelope hashes and the original GMX metadata evidence reference. Stream/market identity scopes those references. Full raw bodies remain in the recorder/archive boundary and are not returned by this API.

Delayed or out-of-order observations with later capture sequences can revise earlier time buckets in a **fresh request without a cursor**. The old prefix remains fixed. This is expected recorded-data revision, not chart finality or a production reorder/trading rule. Changed database lineage or missing/changed prefix anchors return 410 resync_required. A syntactically invalid/mismatched cursor returns 400 invalid_request; a cutoff ahead of available recording progress returns 409 history_cutoff_ahead. There is no automatic jump to the present cutoff. These history cursors are independent of account SSE cursors and cannot be interchanged. No market SSE subscription was added; refresh by an explicit bounded polling policy in the frontend.

Concrete calls (the interval is one minute and the range is three minutes; timestamps remain strings):

```text
GET /v1/markets/0/candles?stream=SELECTED_STREAM&from_ns=1791813600000000000&to_ns=1791813780000000000&interval_s=60&limit=100
GET /v1/markets/0/candles?stream=SELECTED_STREAM&from_ns=1791813600000000000&to_ns=1791813780000000000&interval_s=60&limit=100&cursor=NEXT_CURSOR
GET /v1/markets/0/history?stream=SELECTED_STREAM&from_ns=1791813600000000000&to_ns=1791813780000000000&limit=100&cursor=OBSERVATION_CURSOR
```

Conceptual synthetic candle example (references abbreviated here; the actual response has typed full references):

```json
{
  "bucket_start_ns":"1791813600000000000",
  "bucket_end_ns":"1791813660000000000",
  "sample_from_ns":"1791813600000000000",
  "sample_to_ns":"1791813660000000000",
  "range_clipped":false,
  "open_e18":"100123456789012345681",
  "high_e18":"100123456789012345687",
  "low_e18":"100123456789012345677",
  "close_e18":"100123456789012345677",
  "sample_count":"3",
  "provider_time_absent_count":"0",
  "finalized":false
}
```

This example is synthetic arithmetic, not live-provider/deployed evidence. No candle is fabricated for a following empty interval.

### Coverage diagnostics and work limits

coverage.complete=false is unconditional. First/last sample references describe the requested distinct-sample range, not the beginning/end of recording. The cutoff backlog R-N distinguishes raw acknowledgement from normalization progress. Pending normalization may later add samples, including to old chart buckets.

receive_window_diagnostics independently inspects raw/normalization receipts whose **receive_ns** lies within the same numeric from/to range, under the same N/R prefix. For GMX this is a different axis from provider-time chart placement. It is not a count of every raw receipt contributing to the source-time range, and late arrivals can fall outside this receive window. For HL the numeric axes coincide by the existing normalization contract; continuous/provider coverage is still unknown.

The scan is capped at 5,000 receipts plus one lookahead, ordered by receive_ns/capture_seq. All counters describe the inspected receive-order prefix, as counts_scope states. scan_complete=false and coverage.receive_diagnostics_truncated=true mean additional receipts were not inspected; uninspected_receipt_count remains null rather than guessing a total. inspected_through identifies the last inspected receive/capture pair. When complete, uninspected_receipt_count="0" applies only to this receive window. Counters include raw/normalized/pending receipts, requested-market candidates including semantic duplicates, duplicate candidates and market/global issues/transport gaps. Up to 32 evidence references expose capture kind/hashes and gap/issue/pending/duplicate flags; omitted_inspected_evidence_count counts further evidence **within the inspected prefix**, not uninspected receipts. Duplicate counts are not extra chart samples or trades. A complete diagnostic scan is not complete market coverage.

Bounds:

- At most seven days per request; for candles, at most 2,000 intersected aligned buckets, including empty bucket positions. There is no bucket walking/interpolation beyond observed inputs.
- At most 10,000 distinct price samples across the **whole** requested range. Exceeding this fails 422 history_work_limit; page size or a coarser interval does not evade it. Reduce/split the time range. No partial price-input aggregation is returned. Diagnostic truncation is independent and does not truncate candle inputs.
- At most 100 returned points per page; each page recomputes the same bounded immutable range. Existing 256 KiB response/8 s handler limits, two-second SQL statement timeout, request concurrency and session limits remain. SQL may inspect extra index entries under concurrent appends; this is not a production physical-I/O/capacity claim.
- Cursor length is at most 2,048 characters. These two route URIs additionally cap at 4,096 bytes (414 request_uri_limit). Invalid numeric/range/interval/query/page/cursor inputs return 400, unsupported market/missing market-data stream 404, excessive range/buckets/price work 422, and storage/timeout/response-bound failure 503, with existing JSON error envelopes. Oversized POST bodies still hit the existing 413 guard; no POST history/candle method is added.

```json
{"api_version":"1","error":{"code":"history_work_limit","message":"Reduce the time range; total chart work exceeds the documented bound"}}
{"api_version":"1","error":{"code":"request_uri_limit","message":"History request URI limit is 4096 bytes"}}
```

Migration 0012 adds expression indexes over immutable source/receive time. It adds no records/read model and requires no price/candle rebuild. Existing normalization restart/cursors remain authoritative. No historical source migration was run automatically for validation: milestone-5 tests use a separate newly created disposable cluster, while source evidence preservation is checked through read-only connections. Apply ordinary additive migrations explicitly when preparing a reviewed local API build; no database reset/restore is part of this handoff.

## Milestone-6 opt-in synthetic prototype profile

The ordinary 8788 profile and its default cookie names/semantics remain unchanged. An explicitly isolated profile runs at `http://127.0.0.1:8790` using only its own PostgreSQL cluster/database on 55450, strict Host `127.0.0.1:8790`, configured numeric-loopback browser Origin, and distinct HttpOnly cookie names `setl8_prototype_login` / `setl8_prototype_session`. Login challenges and session checks bind the prototype audience. Cookies are host-wide across ports; each profile only sets/clears its own names. No wildcard, arbitrary host, proxy trust or unauthenticated operator route is added.

The existing auth/intake/read/update routes and TypeScript schemas also apply to that profile; no new order, outcome, nonce allocator or lifecycle API is implied. CLI initialization supplies only an explicit public trader key and creates a clearly synthetic fixture account. Samples/ticks/drains/work/recovery remain trusted explicit CLI commands. Synthetic archived charts stay recording-only; only the existing synthetic_test connector delivers to this fixture. There is no executable real-recording feed.

See [PROTOTYPE.md](PROTOTYPE.md) for setup/start/status/stop commands, exact URLs, fixture clock/configuration, SDK provenance, receipt/retry/status examples, process/cookie isolation and unsupported prerequisites. Actual frontend signing/submission integration is a separately reviewed next step; M6 demonstrates a disposable in-memory-key HTTP driver.

## Genuine devnet consumer candidate (3 November 2026; not activated)

Additive routes/contracts are defined in `contracts/devnet-execution-v1.d.ts` and `contracts/devnet-settlement-history-v1.d.ts`; exact behavior and blockers: [DEVNET_CONSUMER_CANDIDATE.md](DEVNET_CONSUMER_CANDIDATE.md). They are source candidates, absent from the older running DEV3000 binary. Execution requires the dedicated uninstalled extension and trusted genuine registry/source producer; authenticated503 is an explicit unavailable state.

Use `GET /v1/devnet/execution/context`, owner-only `GET .../accounts/{accountHex}/ledger`, exact canonical `POST .../{accountHex}/intents` with existing CSRF, and `GET .../{accountHex}/intents/{nonce}` to recover original signed bytes. Recovery keeps nonce numeric so it can be resubmitted unchanged; all money/time/sequence fields are decimal strings. The context signing clock is actual backend wall time, with a separate read-only actor clock and source/chain ages. Source timestamps remain provider timestamps. Intake records Sample→actual-arrival Tick→Intent atomically; worker closes actual arrival+1 after real time reaches it. No provider-time execution placement or clock pause. Local execution and finalized chain head are separate. Do not infer a fill from a receipt or successful POST, complete outcomes from partial canonical APIs, or signing authority from a browser session.

`GET /v1/devnet/rehearsal-settlements/A1` is an authenticated public historical example, not connected-owner history. Exact body SHA256 `fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f`. It preserves five reviewed finalized receipts, exact200000000 test-token atoms and explicit typed-claim/current-balance/app-live limits. Never merge A1 into the signed-in wallet's private account/payout list.

Subsequent3November checkpoint: Origin approved the exact additive dev.6 package. A separately locked, hash-checked pure SDK adapter is built; root SDK/runtime/vendor remain unchanged. Durable purchase/source job routes and exact subject/request recovery are implemented, alongside fixed first-run nonce/quantity policy and real-closed canonical advisory preflight with worker reproduction checks. Trusted origin/current-chain/verifier-runner orchestration and the prepared-work producer are still unfinished and unactivated. Current exact schemas: `contracts/devnet-chain-evidence-v1.d.ts` and the importing devnet contracts. Latest implementation/limitations and actual isolated checks are recorded in [DEVNET_CONSUMER_CANDIDATE.md](DEVNET_CONSUMER_CANDIDATE.md) and its separate evidence JSON; earlier SDK-pending statements describe the preceding checkpoint.

## Public vault status

`GET /v1/vault/status` is a public read with the existing exact Host, Origin, response and request-rate limits. It accepts no query parameters. See `contracts/vault-status-v1.d.ts` for the additive DTO. A first observation failure returns HTTP 503 with `vault_observation_unavailable`. Successful responses have `status: "observed"`. A failed later refresh may return the prior response with `status: "stale"`, original observation timestamps and `refresh_error: "provider_evidence_unavailable"`.

The endpoint reads only the fixed accepted devnet deployment. Each shared refresh uses at most six RPC calls across two named providers. Genesis, program images and finalized account state are authenticated through the accepted SDK and loader reader. Account/program values must agree and observed Clocks may differ by at most 15 seconds. The response uses the earlier Clock. An in-process singleflight cache limits attempts to one per 60 seconds, including failures and canceled refreshes. There is no retry or provider substitution. Responses use `Cache-Control: no-store`. RPC results are retained in the process cache with exact response hashes and receive timestamps. The endpoint performs no database or chain writes.

Balances are exact token atoms, with six decimals separately for each mint. Frozen pool state is explicit. The cycle's five-day value is the minimum interval between heartbeat starts. `next_cycle_eligible_at_unix_s = started_at_unix_s + 432000` is an eligibility boundary. It does not schedule a payment. `next_payout_at_unix_s` is null. With no previously started cycle, both start and eligibility boundary are null. Active-cycle processing progress uses `processed_count / eligible_count`. Time progress uses the actual cycle start and observed chain Clock. Once the eligibility boundary passes, display eligibility and the observation time. The trading configuration pause and product registry pause apply to that product, and must not be presented as a generic vault pause.

For an observed closed cycle with `id: "1"`, `started_at_unix_s: "1793621993"` and `next_cycle_eligible_at_unix_s: "1794053993"`, the next cycle can begin only after that boundary, subject to the actual protocol state. A pool `balance_atoms: "50099325000"` with `decimals: "6"` displays as 50,099.325000 test tokens. Those values were observed during validation and are not constants in the API.
