# B1 synthetic runtime readiness — 2026-11-01

**The existing synthetic backend passed one finite Market → durable receipt → evaluation → Close journey without rebuilding or restarting any service.** This is actual local HTTP/storage/historical canonical evaluator evidence using manufactured prices and a disposable synthetic account. It is not a browser screenshot test, devnet account purchase, real-market test, transaction submission or proof that a public demo URL runs this engine.

Origin's current instruction supersedes the older external B1 prompt's restart/browser/script steps. `integration/prompts/B1-BACK-DEMO-RUNTIME.md`, its common rules and backend/frontend prototype documents were read as baseline data. The existing `prototype.py demo` was deliberately not invoked because it includes a gateway restart. The finite check used only guarded init/advance/tick/drain/work/recover operations and actual authenticated local HTTP. No integration-folder or frontend file was edited.

## Current services and immutable build

| Profile | Gateway | PostgreSQL | Preserved identity |
|---|---|---|---|
| Source | 127.0.0.1:8788, PID50081 | 127.0.0.1:55438, PID94665 | setl8_back_local; no writes by this check |
| Synthetic prototype | 127.0.0.1:8790, PID59588 | 127.0.0.1:55450, PID58162 | setl8_back_prototype; `setl8.prototype=setl8-prototype-v1` |
| P30 read/auth | 127.0.0.1:8791, PID90268 | 127.0.0.1:55452, PID89891 | setl8_p30_isolated; no writes by this check |

All three `/healthz` reads returned200/alive. Listener handles were identical before and after. No service was started, stopped or restarted. The prototype executable remains `.local/prototype/bin/setl8-gateway`, SHA256 `53a3c64e017e41e593a19a487b4f91f6ee080e688730b47586fffface7836f8b`, matching its guarded process/build record. Its preserved configuration is `.local/prototype/gateway.json`: audience `http://127.0.0.1:8790`, browser Origin `http://127.0.0.1:5173`, no administrators. No CORS or authentication relaxation was introduced.

The P30 copied executable remains9e30e9. No new candidate binary was installed, schema15 was not applied, and the saved V2 preparation candidate is unchanged/inactive. It is not a dependency of this BTP runtime check. Existing source executable inode/on-disk distinctions recorded in earlier reports were not altered or reinterpreted.

## Actual finite journey

Evidence directory: `.local/b1-runtime/1793530462870190000/`. The public fixture is:

- Account hex: `02a1fb24a1555fdda3de5e385d7d436a9e5ad4ed8f2f58e1fa208b004d94b26d`.
- Disposable public wallet: `GQY8LEafX534JpXt53gx3NdxwsBnpcB89AGKWMzG78kS`.
- Explicit purpose: `synthetic_test`; no funds and no deployed origin.
- SDK0.1.0-dev.4 / `setl8-sdk-dev-v1`, historical runtime; BTC market0 only.

A new Ed25519 identity was generated in memory. Only its public identity was passed to the existing guarded initialization CLI. Its key was never read from disk, exported, printed or saved. The process authenticated over actual8790 HTTP, held cookie/CSRF values only in memory, then logged out and confirmed401 for that disposable session. Other sessions were not revoked. The disposable identity has now been discarded; frontend testing must create its own controller/wallet/account rather than impersonate or recover this identity.

1. Stage a manufactured60000USD price at fixture second1791813600. Canonical SDK encoding produced a48-byte Market order and93-byte signing message: market0, side0, qty1000000, zero price/SL/TP/target nonce, explicit nonce1. An authenticated POST committed a received receipt before evaluation.
2. An identical signed retry returned the same input sequence with duplicate=true. A separately validly signed conflicting Close payload reusing nonce1 returned409/nonce_conflict. The request without CSRF returned403.
3. Explicit tick1791813601, named drain, and worker execution produced one stored BTC position of qty1000000. Authenticated overview/positions/status reads confirmed the position and executed evidence.
4. Stage a manufactured60100USD price at1791813610. Whole-position Close used qty0, side0, all protective/target fields0 and explicit nonce2. Explicit tick1791813611, named drain and worker execution produced positions[]. Authenticated Close status is executed, with exactly two canonical journal batches.
5. Fresh worker recovery matched the closed state exactly. Reposting the original Market after Close still returned the original duplicate receipt without executing another position. No gateway restart was used or claimed.

Unauthenticated owner reads returned401; Origin5174 against8790 returned403. The prototype session cookie could not authenticate source8788 or P308791 (both401). The evaluated view still reports live market admission=false and lifecycle application=operator_only. Intent status retains completion=null, complete_outcomes_available=false and chain_finality=unavailable. These limitations were not replaced with fabricated outcomes.

## Preservation and retention effects

Read-only repeatable snapshots hashed every existing immutable row in the15 documented history tables for source and prototype. All10899 prior source rows and429 prior prototype rows were retained byte-for-byte in their recorded projections. Source gained no history rows. All48 rows across the P30 purchase evidence/import/version/context tables were unchanged, with no additions. All16 saved preparation-candidate source/design/interface files and the extra recorded pin/config/executable files matched before/after.

Only the new prototype journey added evidence:1 account,8 ordered inputs,8 processing results,2 journal-work rows,3 raw observations,3 normalization results,18 normalized manufactured GMX-shaped samples and2 observation deliveries. Existing raw content was deduplicated; no new raw-blob content was needed. The3 archived envelopes are recording evidence for the synthetic metadata/ticker workflow, not live GMX responses. Fixture metadata also records the new synthetic account.

Source feed UUID `0e2f496f-9d0e-42c9-b024-e38a96257b29` stayed revision8805/floor0. Prototype UUID `ca1c84b4-d43f-40fd-b5d5-cabf01ec23bc` stayed the same and advanced416→457 from the authorized synthetic additions. P30 core UUID `8881aa93-ed92-41c8-8e98-68f379c09e15` stayed revision0, and purchase lineage `b527c8cf-d7b3-452c-991f-1905b988bd1b` stayed revision3.

Prototype fixture count advanced15→16 of the32-account bound. Records are intentionally durable; no cleanup/reset/truncation was performed. A later frontend controller consumes another account slot. Stream receipts remain bounded128; CLI whole-account input loading/replay remains bounded256; per invocation delivery remains16. This eight-input run does not establish general runtime capacity or fix pending complete-outcome APIs. At limits or interrupted work, inspect existing evidence and reconcile; do not reset, guess nonces or silently skip inputs.

Accepted original SDK294-file hashes/archive, runtime57-file hashes and P30 immutable SDK source check all passed. Root Cargo.lock, frozen V1 declaration, vendor/runtime/SDK pins and saved candidate files remained unchanged. Live admission stays disabled, production reorder policy unset, lifecycle operator-only and historical configuration barriers blocked.

## Exact frontend handoff and sequential modes

The normal frontend was observed on5173 as PID12560. Origin identifies it as the frontend-owned normal demo build using API8788 with prototype opt-in off. It was not stopped, altered or restarted. The frontend also has an old public prototype ownership record `.local/prototype-session.json` naming PID16437; a read-only process check found that PID absent. The record was not deleted. The frontend owner must inspect/reconcile this stale record before invoking its launcher, which otherwise refuses an existing record.

The BTP modes must be explicit and sequential unless frontend separately reviews another isolated setup:

1. Show the genuine lev devnet `/buy` and `/my-account` pages under the frontend's direct devnet contract. Actual wallet transaction authorization belongs to that flow and the user. Do not send its wallet/account into the synthetic backend, invent a synthetic account for a real purchase or substitute synthetic journals for ownership.
2. Under a deliberate frontend-owner handoff, leave5173's normal mode, inspect its stale prototype ownership record, then use the existing `npm run prototype` launcher. Backend does not manage this frontend process. The launcher requires8790 already healthy, binds5173, creates its own disposable in-memory controller, and opens its controlled Chromium window. A bare `/app/terminal` URL or query parameter does not supply the controller, signing authority or opt-in.
3. The page must visibly say “Simulated prices - synthetic account”; devnet pages must identify test tokens/no real funds. Use the controller's Connect → Disposable synthetic wallet → login, stage-open, inspect/sign, submit, identical retry, evaluate, stage-close, inspect/sign/submit/evaluate flow documented in frontend `docs/PROTOTYPE_FRONTEND.md`. Frontend captures/screenshots are still pending and must identify the actual mode.
4. To return, the frontend owner stops only its verified prototype frontend/controller/browser session and restarts its normal demo mode. Backend profiles can remain running throughout.

Synthetic requests require Host127.0.0.1:8790, exact Originhttp://127.0.0.1:5173, credentials included and prototype-specific HttpOnly cookies. Login signs the exact challenge separately from canonical order signing. POST intents requires current session CSRF and JSON. The API is `POST /v1/accounts/{hex}/intents` with `{nonce:u32,order:96lowercasehex,signature:128lowercasehex}`. Read overview/positions/journals/status through `/v1/accounts/{hex}` and its documented subroutes. Requests keep SDK money/quantity/time units exact; displayed quantity1 maps to1000000 order units in this accepted frontend. Do not use today's wall time in this fixture.

A hosted/public demo URL cannot directly turn a viewer's127.0.0.1 into this Mac's engine or satisfy its accepted browser Origin. No public proxy, tunnel, origin exception or remote control endpoint was introduced. A public visual simulation may be shown only with honest labeling; genuine local evaluator screenshots require the controlled local session.

## Operator sequence and reversible service controls

From `/Users/rovik/Documents/setl8-back`, inspect first:

```sh
python3 tools/prototype.py status
```

The existing guarded tool provides the reversible controls if a later operator explicitly needs them:

```sh
# Reuse preserved data/config/executable; refuses unrelated occupied ports or identity/hash mismatch.
python3 tools/prototype.py start
# Gracefully stop only verified prototype gateway and its PostgreSQL; leaves frontend/source/P30 alone.
python3 tools/prototype.py stop
# Later reopen the same preserved database; no setup/build/reset/restore.
python3 tools/prototype.py start
```

These up/down commands were documented, **not run in this readiness check**. Do not use `setup`, `restart-gateway` or `demo` for this no-restart handoff. Do not stop55450 while a frontend-owned synthetic session is using it.

For a **new exclusive controller identity only**, initialization takes its public key:

```sh
python3 tools/prototype.py init --trader DISPOSABLE_PUBLIC_KEY
python3 tools/prototype.py advance NEW_ACCOUNT_HEX 1791813600 60000
# Controller inspects/signs exact SDK Market nonce1 and posts authenticated intent.
python3 tools/prototype.py tick NEW_ACCOUNT_HEX 1791813601
python3 tools/prototype.py drain NEW_ACCOUNT_HEX UNIQUE_OPEN_REQUEST_KEY
python3 tools/prototype.py work NEW_ACCOUNT_HEX
python3 tools/prototype.py advance NEW_ACCOUNT_HEX 1791813610 60100
# Controller inspects/signs exact SDK whole-position Close nonce2 (qty0) and posts it.
python3 tools/prototype.py tick NEW_ACCOUNT_HEX 1791813611
python3 tools/prototype.py drain NEW_ACCOUNT_HEX UNIQUE_CLOSE_REQUEST_KEY
python3 tools/prototype.py work NEW_ACCOUNT_HEX
python3 tools/prototype.py recover NEW_ACCOUNT_HEX
```

These are the explicit dependencies used in this successful journey. The frontend controller already sequences them; do not also run them against the same account from another operator. Fresh-account nonces1/2 do not authorize guessed values on existing records. Retain exact signed bytes for idempotent retries while the disposable client lives; after losing them, reconcile rather than guess.

The new `tools/b1_runtime_readiness.py` runs the finite backend-only check and preservation snapshots; `tools/b1_runtime_journey.mjs` is its bounded in-memory wallet/SDK/HTTP driver. Running it again intentionally consumes one new synthetic fixture and adds history. No automatic reruns, timers or services were added. One successful journey was run, not a full suite. After that run, the harness removed a fixed PID assertion in favor of the existing ownership guards and strengthened source/P30 preservation assertions; saved snapshots were checked against the stronger assertions, and syntax checks passed. The journey was not rerun solely for those harness-only changes.

Separate evidence: `docs/b1-runtime-readiness-evidence.json`, SHA256 `ef4e318c78a58b30b05b2f84906c4799eeafb60dd8adba14413bb5e881cc07b3`, indexing before/after snapshots, public operator outputs, journey result and tool hashes. No private key, cookie or CSRF value is included. No new provider call, chain transaction, account funding, airdrop, mint, canonical export/proof regeneration, commit, push, frontend process change or deployment occurred.
