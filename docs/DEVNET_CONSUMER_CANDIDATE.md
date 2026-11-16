# Genuine devnet consumer candidate — 3 November 2026

Initial checkpoint (before the subsequent SDK approval below): backend source and disposable-fixture implementation; **not activated, not an end-to-end devnet execution claim**. The normal localhost3000 API is still the frontend-owned older `566e6946…` build. No existing service was stopped or rebuilt in place. The pending dev.6 SDK is still awaiting Origin hash/source review; no candidate adoption or root SDK/runtime repin is inferred here.

This follows the separately preserved [execution path plan](DEVNET_EXECUTION_PATH_PLAN.md). Earlier reports and fixture logs remain historical evidence. In particular, the 2 November source-second worker fixtures predate the arrival-clock correction described below and do not validate the corrected admission contract.

## Implemented source surfaces

All routes inherit the gateway's existing request/body/concurrency/rate/origin/Host boundary and wallet session behavior. Execution POST also requires the existing CSRF token and the actual immutable configured trader signature. No admin signing authority is introduced.

| Route | Result |
|---|---|
| `GET /v1/devnet/rehearsal-settlements/A1` | Exact immutable reviewed public example. Any authenticated wallet can read it; it is never added to that wallet's private account list. |
| `GET /v1/devnet/execution/context` | Owner-only genuine registry entry or null, source evidence/ages, actual host signing clock, separate actor clock and explicit missing/stale/blocked reasons. |
| `GET /v1/devnet/execution/accounts/{accountHex}/ledger` | Local result/view, ordered receive/process cursors, worker state, exact SDK-decoded Fill/Close/Fee rows, original journals and separate finalized-chain head. |
| `POST /v1/devnet/execution/accounts/{accountHex}/intents` | Existing canonical `SignedIntent`, exact nonce idempotency, finite source/config/owner/order/finality checks. |
| `GET /v1/devnet/execution/accounts/{accountHex}/intents/{nonce}` | Exact recorded signed bytes/signature with numeric nonce, immutable input hash/sequence and explicit host admission/arrival tick/source sequences. |

Execution routes return authenticated `503 devnet_consumer_unavailable` before the dedicated extension is installed or outside the fixed marked DEV3000 store. Absence is not permission to initialize a runtime from browser data. Normal `/v1/accounts/{account}/intents` also intercepts registered genuine accounts into the finite gate, so it cannot bypass these checks. Other existing account behavior is preserved.

The exact additive frontend contract is [devnet-execution-v1.d.ts](../contracts/devnet-execution-v1.d.ts); settlement contract is [devnet-settlement-history-v1.d.ts](../contracts/devnet-settlement-history-v1.d.ts). `publication_compilation` includes a future `reviewed_ready` alternative, but the current implementation truthfully reports `unavailable_pending_reviewed_p30_adapter`.

## Actual arrival clock correction

Provider sample time, verifier receive time, backend import receive time, durable backend admission time and evaluator clock are distinct facts. `context.clock_unix_s` is actual backend wall time when a finite source GO is fresh, rather than a provider timestamp. Context is advisory; admission captures a fresh database host time and validates signed Market/Close time against that actual admission second with the canonical ±5-second bound. A delayed wallet must reject/review/re-sign; no timestamp rewrite, paused clock or delegated identity exists.

One atomic intake transaction appends:

1. Exact original sample timestamp/value with actual backend admission receive time and the canonical unsigned source2 digest of 32 zero bytes.
2. An explicit host `Tick(actualArrivalSecond)` using the already supported operator time-input API.
3. The original trader-signed intent, followed by immutable metadata including admission ns, arrival second and both prior input sequences.

The source is applied before the host Tick. A source behind the previously committed actor clock remains blocked; there is no late-sample evaluator patch. The worker waits until actual host time has reached `arrivalSecond+1`, then appends exactly that closing Tick and an ordinary canonical drain. No provider-source second, wallet-signed second or synthetic time controls execution placement. This finite one-market host ordering makes no production reorder-policy decision.

The corrected disposable regression uses a provider timestamp three seconds behind actual arrival and verifies the SDK-decoded Fill time equals the actual recorded arrival second. Original source timestamp/value/receive ns remain unchanged. A separate pure boundary check rejects a signed timestamp twenty seconds behind actual admission, even if a caller would prefer that older source second.

## Finite source, origin and recovery boundaries

Only one genuine genesis account is permitted, with at most one BTC market0 Market and one whole Close. Market must have no SL/TP, limit/target or alternate market; Close must use qty0. Accepted source mapping is class6/source2/feed `c9970690cb8f84ccf28015018833aa73ca3566177b52a85ab6f18593e45f65c8`, maxAge15/status1/week session0–10080. Source2 comes from the reviewed feed mapping, not an invented on-chain `Market.source` field. Current deployed Market/RuleSet values must be verified through the reviewed SDK driver, not copied from fixture quantity/fee settings.

Pure validation rejects stale/future/regressing/duplicate source times, missing provider timestamps, wrong GMX instrument/basis/price meaning and non-exact or overflowing integer prices. Metadata references and original observations are retained. Freshness is checked at intake, before new canonical processing and immediately before invoking durable commit. The worker never restamps an old sample to make it fresh.

`VerifiedOrigin` and `VerifiedBurst` have private fields and no public serde, HTTP or CLI constructor. Their trusted SDK/raw-export/current-chain producer is **not implemented/adopted yet**. The current import functions are therefore unreachable from ordinary requests. A fresh genuine purchase/origin, raw hash/manifest verification and fresh deployed Market/RuleSet/config consistency are hard operational dependencies. No live recorder or verifier burst was started by this work.

Genesis math checks exact account/trader/challenge/open time/size/phase1/seq0/head/active/flat/not-held/not-pending consistency with the accepted runtime. An existing nonzero-head A1 cannot be restored by assigning its displayed balance. Complete historical replay/checkpoint/lifecycle APIs remain absent.

Each intent/source/arrival Tick commits together. Exact already-recorded nonce retries reconcile the immutable payload before current freshness/quota/finality gates; changed payload conflicts. Worker closing Tick/drain have durable one-per-nonce markers. The existing runtime stays on its OS thread; no unsafe Send or canonical changes were made. New source jobs carry a finite host deadline. Committed-prefix replay ignores today's source age and verifies prior results; stale unprocessed work is preserved behind a reconciliation barrier. A live account lease is never stolen, and transient DB/lease contention retries from recorded state with a bounded delay.

Close requires the previous local journal sequence/hash to match independently recorded finalized-chain evidence and one existing position. At most one publication is in flight; unknown/reported/blocked publication prevents another economic action. Observed/local processing is separate from finalized publication. No code currently creates finalized-head rows from unverified input.

## Durable metadata and trusted signing resolver

`development_migrations/0002_devnet_rehearsal.sql` is a separate, **uninstalled** dedicated-profile extension. Normal migrations1–14 remain byte-identical. It adds immutable registry/GO/intent/barrier/finalized-head/drain/publication-evidence/work-context tables plus mutable operational worker state. `dev3000 devnet-migrate` guards the fixed database, marker, directory and extension hash; it is not part of ordinary launcher startup, and it was not run against DEV3000.

The fixed-local resolver is `setl8-gateway dev3000 resolve-signing-work`, accepting at most8KiB strict reference JSON and returning at most64KiB trusted JSON or a nonzero unavailable error. It has no caller database URI, URL, approval boolean or source blob. Exact wire/hash bases are frozen in [devnet-signing-work-v1.d.ts](../contracts/devnet-signing-work-v1.d.ts), SHA256 `e929da1fe1b7bf787d995a8397f45382ef0d3e0a953132fce99a08aae499dbc2`.

Resolver checks the actual marked store, live holder/epoch/expiry, immutable prepared reference/message/context, original serialized JournalWork and ordered intent, exact actual account bytes/base58/trader, original canonical view record, wallet signing message+signature, official journal decode/rehash, sequence/head/CU metadata, durable provenance and original evidence digests. All newly required run/instance/fence/state/source/configuration fields must be supplied by a trusted immutable producer record; absence never gets values from the request. Canonical view hashing is not a runtime restore/checkpoint API.

No reviewed P30 publisher/work-context producer exists yet, so the resolver cannot return a usable real prepared job. Its trusted raw-account/source proof producer and successful real prepared-job path remain untested/unavailable until SDK adoption. Signer independent two-RPC policy remains separate.

A resolver response is a read snapshot, not a held lease across async RPC. The signer adapter must resolve, perform independent async checks, freshly re-resolve before its finite local reservation and re-resolve immediately before any future authority release. Exact body/fence/expiry must still match. Backend and signer databases are not one atomic transaction. Ambiguous recheck/reservation/signature/submission stays reserved/unknown; timeout never authorizes a replacement. Authority release is still disabled and requires separate precise human approval.

## A1 historical transfer

The exact approved JSON body is stored under `dependencies/devnet-history/fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f/`, together with the review/result/raw manifest and fourteen original response files. The route compiles that exact body and verifies its SHA256 before serving it. It does no RPC, DB import, settlement or current-balance lookup.

It reports the independently reviewed five finalized receipts and200000000 test-token atoms transferred to the A1 trader's ATA. A1 belongs to trader7ur…, not the connected J95 owner. Full typed claim fields/event correlation remain unverified. It proves neither current wallet balance, infrastructure independence, connected-owner history nor live app execution. No repeated finalize/settle/funding is authorized.

## Checks actually performed and limits

Separate validation inventory: [devnet-consumer-candidate-evidence.json](devnet-consumer-candidate-evidence.json). Corrected disposable fixtures were retained at `.local/devnet-validation/20261103T073831Z`; their PostgreSQL55460 was stopped. Earlier2November fixture outputs remain preserved and are superseded only for the corrected arrival-time behavior. The default build was produced in `target/debug`, not installed into any running profile.

Focused validation includes exact e18/i128 and timestamp bounds, missing provider time/source identity, genesis mismatch/nonzero-head refusal, pure dev.4 48/93-byte codec binding to P30 account bytes/trader/nonce, strict resolver reference/hash/fence helpers, immutable extension SQL, real loopback session/origin/body-limit/logout behavior, actual runtime journal execution/replay in a fabricated disposable fixture, held-lease wait, exact retry/conflict, committed-prefix replay after deadline, and stale unprocessed-job blocking. It does not include a real genuine purchase import, authenticated real intent intake on marked DEV3000, real GO import, successful prepared P30 signing-work resolution, external authority signing, simulation, broadcast or finalized app execution/settlement.

Scoped clippy passes with the previously documented `too_many_arguments` allowance for unrelated saved preparation code. No clean full-workspace `-D warnings` claim is made. Default gateway/execution checks and the seven launcher-ownership/freshness guards were run; broad old ignored database campaigns were not rerun against any source store.

Read-only before/after selected immutable-history counts/digests and read-lineage/revision snapshots match for source55438, prototype55450 and DEV3000. P30's first read used an incorrect nonexistent database name; its corrected read uses the name from its recorded service profile and is current-state evidence only, not a full paired preservation assertion. The extension is absent from all existing stores. Source/SDK file checks and unchanged Cargo.lock are recorded separately.

Existing services remain frontend3000 PID83817, gateways8788/8790/8791/8792 PIDs50081/59588/90268/53119 and PostgreSQL55438/55450/55452/55456 PIDs94665/58162/89891/53107 at last observation. New-profile API/PG remain owned by `frontend-ab63d8fd-a692-4f45-b009-0f91cd82263c`. Any later rebuild/restart must go through that owner after review, preserving the freshness guard. No reset, seed into existing history, session revocation outside the disposable fixture, key read, chain submission, deployment, commit or push occurred.

## Remaining next dependencies

1. Origin-approved immutable SDK dev.6 artifact/descriptor and constrained actual P30 reader/compiler adoption in its separate tool workspace; keep root dev.4/runtime/vendor immutable.
2. Reviewed trusted genuine-origin and finite GMX export/raw/current-chain factories, precise acquisition context and real purchased genesis. The2November readiness snapshot is historical readiness only, not fresh execution GO.
3. Durable P30 prepared-work producer and independently reviewed signer adapter/rechecks, followed by a separate precise human authority grant for an exact action. No keys or signing needed for code review.
4. Coordinated frontend-owner build/extension installation and real local integration checks; no claim that these source routes are available in the currently running binary.
5. Operator-only real lifecycle progression and actual configured pass/settlement delay. One Market/Close cannot promise pass eligibility or next-day same-purchase settlement; existing keeper remains separate.

## Subsequent checkpoint — SDK approval, jobs and real-closure preflight

Origin subsequently approved exact dev.6 source7ac5a6…/npmac7067…/descriptor00d100…/review2a505c…. It is provisioned through `tools/provision_p30_actions_sdk.py` into a separate immutable hash-addressed source tree and separately locked `tools/p30-actions-adapter` process. Root dev.4/dev.5/vendor/runtime/lock remain untouched. `tools/build_devnet_adapter.py` seals a hash-named local executable and source recipe. The gateway rejects binary or adapter-source drift. `reviewed_ready` now means that reviewed SDK compiler process is available; it does not mean an armed pipeline or signing authority. No running service was replaced.

The adapter performs actual SDK current Market/RuleSet/config readers and fixed post_journal prepare/validate/compile, canonical8-event/3-proof/CU/packet limits, and explicit waiting_for_finalized_clock. Both archived readiness snapshots decode identically through this backend adapter, with no new RPC. The original Rust SOURCE and separately approved TS NPM identities remain distinct and bound by descriptor/profile/review. A real canonical-journal-to-P30-compiler integration fixture remains outstanding.

Authenticated CSRF purchase-observation and source-context triggers, owner job reads, immutable subject/request recovery and terminal unknown states are implemented as durable source candidates. They have no arm route. Exact DTOs, original origin proof fields and prepared compiler snapshot/blockhash/fee provenance are in `contracts/devnet-chain-evidence-v1.d.ts`. Recovery first uses the exact owner/request ID, then only the current armed run; it never chooses an unrelated latest wallet job. A dedicated disposable regression verifies subject echoes, conflicts, expired-request recovery, ownership and terminal unknown behavior. Job GET does not acquire data. The actual external job orchestration remains unfinished.

The proposed first genuine2.5K run policy fixes Market nonce1 and whole Close nonce2, qty0 for Close and an armed Market ceiling at most10000 units (0.01BTC), with current SDK minimum/step. It is not a nonce allocator or authority grant. New admission requires those exact references, prior exact Market1 evidence/finalized head for Close2 and positive step-aligned bounded quantity.

Origin approved disposable canonical closure preflight after the real arrival second has actually closed. It replays only the exact committed prefix, original candidate sample/actual-arrival Tick/signed intent/real-closed Tick/drain on an OS-owned disposable runtime, without a live worker lease or canonical writes. It requires positive matching nonce/quantity/time execution and no canonical failure; it does not interpret refusal-cap completeness or invent a margin reason. Failed advice is durably audited and consumes no Market admission. Immediately before atomic admission, freshness/run/prefix/fence are rechecked; arrival and commit ns are distinct. The worker now verifies actual canonical results against the recorded advice before committing each input. The focused valid-small-order, insufficient-margin/no-admission, lease/replay/expiry and job tests pass in `.local/devnet-validation/20261103T124748Z`, whose PostgreSQL was stopped. An earlier fixture failure was caused by a test call retaining the old larger quantity; its failed log is preserved.

A default-off one-use RPC capture foundation is source code only, with no armed slots or calls. It is not yet connected to a verified current-chain/origin factory. Verifier-owned burst invocation/export validation, the durable prepared-work producer, actual pipeline orchestration and final compiler proof remain implementation work, not merely operational approvals. This checkpoint must not be represented as a working end-to-end devnet app. The evidence JSON names those remaining gaps explicitly.

## November 4 connected implementation checkpoint

The later connected candidate implements the durable producer, fixed signer transport, one-use broadcaster and finalized effect observation in source. The preceding checkpoints remain historical evidence. The current scope, exact handoff and test boundary are in [BTC devnet connected backend candidate](DEVNET_CONNECTED_PIPELINE.md).
