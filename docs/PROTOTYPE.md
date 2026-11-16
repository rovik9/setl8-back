# Isolated synthetic execution prototype, version 1

This opt-in local profile demonstrates the accepted historical SDK/runtime through durable backend execution. Every account and market sample in this profile is a **synthetic_test fixture**, without funds, deployed account origin, live-market admission or transaction submission. The normal source profile on 55438/8788 remains separate. Never point prototype commands at that database.

## Setup and process ownership

From `/Users/rovik/Documents/setl8-back`, with Rust 1.94.0 and PostgreSQL 15 binaries installed:

```sh
python3 tools/prototype.py setup
python3 tools/prototype.py start
python3 tools/prototype.py status
# Explicitly stops only the identified prototype gateway and its PostgreSQL cluster:
python3 tools/prototype.py stop
# Preserved data can subsequently be reopened:
python3 tools/prototype.py start
```

`SETL8_PG_BIN` may select the PostgreSQL binary directory; its default is `/opt/homebrew/opt/postgresql@15/bin`. `setup --browser-origin http://127.0.0.1:PORT` explicitly chooses the frontend origin on first setup. The default remains `http://127.0.0.1:5173`. Existing configuration is preserved; a different setup origin is refused. No frontend is started or modified.

The profile uses only:

| Resource | Identity |
|---|---|
| Gateway URL/audience/Host | `http://127.0.0.1:8790` / `127.0.0.1:8790` |
| Database | `postgresql://127.0.0.1:55450/setl8_back_prototype` |
| PostgreSQL directory | `.local/prototype/postgres` |
| Build cache | `.local/prototype/build` |
| Executable | `.local/prototype/bin/setl8-gateway` |
| Identity setting | `setl8.prototype = 'setl8-prototype-v1'` |
| Configuration | `.local/prototype/gateway.json`, empty admin list |
| Process/build records and full logs | `.local/prototype/` |

`setup` verifies/provisions the immutable SDK archive, checks runtime hashes, builds with `--locked` into its separate target directory, initializes its own durable loopback PostgreSQL cluster and applies the normal existing migrations through 0012. It additionally creates **prototype-only** `prototype_fixtures` metadata after the database identity guard. There is no global migration 0013 and no source migration. Setup seeds no accounts or market samples and starts no gateway. It leaves its PostgreSQL cluster running. Rebuilding an active prototype gateway is refused: stop it first. Data and history are never reset or deleted by these commands.

`start`, `status`, `stop` and `restart-gateway` inspect the recorded process identity. An occupied unowned port, reused/changed PID command/start identity, executable hash mismatch, database name/address/port/identity or data-directory mismatch causes refusal. No unrelated listener is stopped. Gateway shutdown uses SIGINT and its existing eight-second graceful shutdown; failure to stop is reported without a force kill. PostgreSQL stop affects only the verified prototype data directory. The CLI driver owns a separate process group with a 100-second outer deadline; a timeout terminates only its newly spawned driver/workers. Managed gateways use their own sessions and remain separately inspectable.

Both gateway audiences are explicitly enumerated; there is no arbitrary listen-address setting. Ordinary `serve` still requires 8788. Prototype `serve` requires 8790, the guarded prototype database and no admin wallets. Numeric-loopback Host and exact configured Origin checks, no forwarded-header inference, request/body/rate bounds and authentication stay enforced.

## Browser session isolation

Cookies are host-scoped across ports. The default profile retains `setl8_local_login` / `setl8_local_session`. The prototype uses **`setl8_prototype_login` / `setl8_prototype_session`**, including expiry/clearing responses. Signing challenges include the selected audience and browser origin. Session lookup independently checks audience. The separate database supplies another isolation boundary.

A prototype challenge/login/logout cannot replace or clear the default profile's differently named cookies, or vice versa. Frontends use ordinary credentialed fetch; do not manually select/read HttpOnly cookies. The M6 HTTP regression exercises two profiles against one disposable database and a shared host-wide cookie jar, verifies both operation directions, and rejects a renamed default-profile token at the prototype audience. This deliberately stronger shared-database test never accesses the actual source database.

## Explicit public-key initialization and fixture clock

Generate a disposable mock-wallet Ed25519 key in memory in the integrating client. Supply **only its base58 public key** to this trusted CLI:

```sh
python3 tools/prototype.py init --trader BASE58_PUBLIC_TRADER_KEY
```

The response supplies the account hex, public trader identities, immutable config, `purpose=synthetic_test` and fixture time. It is idempotent for that public key and refuses conflicting immutable origins. Maximum 32 fixture accounts. No private key is read, printed, written or imported; no account initialization HTTP route exists.

The fixture uses a historical source-only SDK development PDA derivation (`setl8-sdk-dev-v1`, localnet, synthetic `[1;32]` genesis), challenge ID 0, phase 2, tier index 8 and size `100000000000` micro USD. This registers a local origin; it does not purchase, create on-chain, start a lifecycle phase or claim chain provenance. Its only configured market is launch **BTC, market 0**, with accepted launch feed/class/quantity limits, sessions, leverage, fees and spread. Other markets in the shared catalog are not supported by this fixture account.

Evaluator time starts at **`1791813600` Unix seconds**, an explicit synthetic historical clock. It is not browser/host time. CLI times are restricted to that second through `1791900000` inclusive. Do not put today's wall-clock client_time into this fixture and infer a usable executable quote from chart reads.

Only the operator CLI can provide synthetic samples, close a source second, drain and run the worker:

```sh
python3 tools/prototype.py advance ACCOUNT_HEX 1791813600 60000
# Submit an independently signed Market intent, nonce explicitly chosen by the developer.
python3 tools/prototype.py tick ACCOUNT_HEX 1791813601
python3 tools/prototype.py drain ACCOUNT_HEX open-1
python3 tools/prototype.py work ACCOUNT_HEX
python3 tools/prototype.py recover ACCOUNT_HEX

python3 tools/prototype.py advance ACCOUNT_HEX 1791813610 60100
# Submit an independently signed Close intent with another explicit nonce.
python3 tools/prototype.py tick ACCOUNT_HEX 1791813611
python3 tools/prototype.py drain ACCOUNT_HEX close-2
python3 tools/prototype.py work ACCOUNT_HEX
```

`advance` takes an integer manufactured USD price in 1..1000000. It archives clearly labeled manufactured GMX-shaped metadata/tickers, normalizes them with the unchanged exact adapter and feeds the existing **synthetic-only** delivery connector. All nine GMX fixture symbols receive the supplied manufactured price; only BTC is delivered to this account. This is test input generation, not acquisition or a multi-market trading policy. The `prototype-synthetic-ACCOUNT_HEX` stream policy and raw request/header evidence retain the synthetic label. Endpoints in these manufactured envelopes identify the provider shape only: no provider request is made. Maximum 128 receipts per stream, 16 delivery records per invocation and 256 ordered inputs for CLI processing, with explicit refusals at bounds. Existing HTTP ingress/request bounds remain in force; this is not a general retention or disk-quota implementation.

Source seconds must progress under the already accepted synthetic connector's fail-closed checks. Duplicate/conflicting captures and late/regressing samples retain its existing behavior. Drain request keys are explicit and at most 80 characters. No timer, automatic price pump, scheduled worker, public sample/tick/drain endpoint, lifecycle call or recorded-real-stream admission is introduced.

## Frontend order and status contract

Use the unchanged [frontend API](FRONTEND_API.md) / [TypeScript v1 declarations](../contracts/frontend-v1.d.ts), with base URL **`http://127.0.0.1:8790`** and the exact configured frontend Origin. Login challenge signing is separate from canonical order signing. Authenticated reads of `/v1/accounts`, account overview/positions/activity/journals, intent status and account updates work as before. All read prices/times/counters are decimal strings.

Build the 48-byte order and signing message with accepted SDK **0.1.0-dev.4**, profile **setl8-sdk-dev-v1**; sign the exact returned message bytes with the fixture account's trader key. Submit:

```text
POST /v1/accounts/ACCOUNT_HEX/intents
Origin: http://127.0.0.1:5173
Content-Type: application/json
X-Setl8-Csrf: CSRF_FROM_CURRENT_SESSION
credentials: include

{"nonce":1,"order":"96 lowercase hex characters","signature":"128 lowercase hex characters"}
```

The demo uses SDK Market then Close orders, market 0, side 0, quantity `1000000`, zero price/SL/TP/target_nonce and client_time `1791813600` / `1791813610`; nonces 1 and 2 belong only to its fresh disposable account. Quantity uses the SDK's exact units; no lots/notional UI conversion is invented. A nonce is a JSON u32 in this compatibility POST. The SDK owns binary encoding and signing-message construction. Retain exact bytes and signature for retry while that disposable client is alive.

A committed receipt is `{"api_version":"1","input_seq":"2","duplicate":false,"state":"received"}` in a fresh fixture after its sample. An identical signed message returns that sequence with `duplicate=true`, including after gateway restart. A different validly signed payload reusing the nonce returns **409 `nonce_conflict`**. Receipt acknowledgement is distinct from evaluation. Execution requires explicit operator tick/drain/work. GET `/v1/accounts/ACCOUNT_HEX/intents/1` reports existing `received` / `evaluator_accepted` / `executed` / `refused` evidence, `completion:null`, `complete_outcomes_available:false`, and chain finality unavailable. Sample journals and account state, rather than a fabricated full outcome, demonstrate the Market/Close effects.

There is **no nonce allocator**, complete outcome API, lifecycle application API, or execution-ready price API. Missing samples, a later closing Tick, worker invocation or supported account-market config are genuine prerequisites; do not infer completion from a 200 receipt or an empty read. A reconnecting client with lost exact signed bytes needs operator reconciliation; it must not guess a new nonce from incomplete history. Frontend signing/submission integration still requires Origin's separate review/authorization.

## Bounded automated demonstration

```sh
python3 tools/prototype.py demo
```

Requires setup and an already running prototype gateway. The driver creates an in-memory disposable trader, initializes its synthetic account, authenticates over actual HTTP, submits/open-retries/conflicts, explicitly ticks/drains, runs separate worker/recovery processes, closes, verifies two durable canonical journal batches, restarts **only the prototype gateway**, checks the session and same receipt again, reads committed state and logs out its disposable session. Each run creates a fresh synthetic account and preserves earlier evidence. At 32 accounts it refuses rather than resets. Output is compact; complete successful public fixture evidence and command logs are under `.local/prototype/demo-*.json` / `*.log`. No trader private key, cookie or CSRF token is included. A failed interrupted run can leave a synthetic account; inspect it rather than treating it as complete.

## Immutable provenance and remaining gates

SDK archive SHA-256: `5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd`; SDK 294-file aggregate: `4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1`. Runtime source `2c70883ac805f02844530cab5989a98f769ef73e`, 57-file aggregate `08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5`. No adjacent mutable checkout is used. `setup` verifies accepted archive/tree/runtime before building. All vendor/interface pins remain immutable.

The reviewed combined runtime/compatible SDK release, historical configuration application, complete outcomes, checkpoints/retention and reviewed lifecycle contract remain pending. MarketConfigurationChanged stays parked and configuration barriers stay blocked. Live admission remains disabled, production reorder policy null, lifecycle operator-only. No signer integration, real-authority signing, chain submission/finality, verdicts, purchases, resets, scaling, payouts or Live behavior is implemented here. A synthetic pass does not establish real-market, real-wallet browser, hosted or deployed compatibility.

### Independent scope of the 256-input CLI limit

`INPUT_LIMIT=256` is a backend prototype resource bound on loading and replaying an account's entire ordered history in memory in a short-lived local worker. It permits 32 iterations of this driver's eight-input demonstration while keeping the explicitly experimental replay workload small. This is a developer harness budget, not a measured production capacity or runtime semantic limit. The account-count, receipt-count and invocation/time bounds are independent additional operational limits. The HTTP intake retains its existing ingress/rate semantics; it is not silently capped by this CLI constant. At/beyond the CLI bound, commands refuse further CLI work rather than truncate, delete, checkpoint, reset or pretend to have processed the history. Exact HTTP retry keeps the existing durable semantics.

The constant is not read from, compared with, or used to route around the canonical refusal-detail cap. It does not ensure that all possible refusal details fit or authorize reliance on that upstream behavior. Canonical behavior is unchanged; complete outcomes remain unavailable. The demo checks only its supported fresh-account Market/Close effects, persisted journal evidence and exact replay equality. Reaching this local operational bound requires operator review or a separately reviewed resource plan, not a runtime/outcome workaround.
