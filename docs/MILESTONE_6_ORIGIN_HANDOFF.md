# Backend M6 origin handoff

M6 is implemented and locally validated. Request Origin review before frontend submission integration. Full report: [MILESTONE_6.md](MILESTONE_6.md); separate [validation](milestone-6-evidence.json) and [source preservation](milestone-6-source-preservation.json); runnable frontend/operator contract: [PROTOTYPE.md](PROTOTYPE.md).

```sh
cd /Users/rovik/Documents/setl8-back
python3 tools/prototype.py setup   # explicit stopped-profile build/init; no account seed
python3 tools/prototype.py start
python3 tools/prototype.py status
python3 tools/prototype.py init --trader BASE58_DISPOSABLE_PUBLIC_TRADER_KEY
python3 tools/prototype.py demo    # actual HTTP + separate worker/replay + own-gateway restart
python3 tools/prototype.py stop    # only verified prototype services, data preserved
```

**Currently running:** gateway `http://127.0.0.1:8790` PID 59588, own PostgreSQL 55450 PID 58162. Browser Origin is exactly `http://127.0.0.1:5173`, admins empty. Executable `.local/prototype/bin/setl8-gateway` SHA `53a3c64e017e41e593a19a487b4f91f6ee080e688730b47586fffface7836f8b`. Its build cache was reclaimed after a disk-full report write; executable/data/logs remain present. Setup regenerates cache when explicitly stopped.

**Frontend contract:** unchanged accepted wallet login/intent/read/update APIs at base URL 8790. Distinct `setl8_prototype_login` / `setl8_prototype_session` cookies avoid host-wide collisions with the 8788 default names. Exact Host/Origin/audience/CSRF and actual trader signature remain required. Use SDK 0.1.0-dev.4 / setl8-sdk-dev-v1 to create 48-byte orders and exact signing bytes. POST `{nonce: JSON-u32, order: 48-byte-hex, signature: 64-byte-hex}`. Exact retry reuses the receipt; changed signed content with the same nonce yields 409 nonce_conflict. Receipt means durable `received`; read status/journals/account state after explicit operator tick/drain/work. Full completion remains null/unavailable. No nonce allocator or lifecycle/mutation operator HTTP API exists.

**Fixture prerequisite:** initialize the frontend's own in-memory mock-wallet public key using CLI; no real authority or persisted key. Account config is accepted launch BTC market 0, phase 2/tier 8, synthetic starting time 1791813600. Operator-only `advance ACCOUNT SECOND INTEGER_SYNTHETIC_USD`, `tick`, `drain`, `work`, `recover` supply the accepted local path. Developer must explicitly choose nonce and use fixture time, not infer current time or executable prices from recorded charts. Retained latest successful public identity: account `ff7a39c5f30ebb2514e74b5b3d8a02a43622e6e5f0731f0c6460d1f9ee41e6e9`, trader `CnDxgC43v3P78raQAnkk4JNfM82dqCuYJB78EGJb6xhh`. Its private key is gone and session revoked; it is evidence, not a reusable signing identity.

**Checks:** 3 Rust tests, 6 Python tests, 2 complete successful synthetic HTTP execution drivers, prototype database stop/start + exact replay, explicit-public-key CLI idempotency, gateway-only restart + exact receipt/session preservation, locked all-target gateway Clippy, formatting/Python compilation/Graphify/diff checks and runtime57/SDK294 pins. Cookie test simulates a shared browser jar in both directions using only the isolated DB. Full logs under `.local/m6/` and `.local/prototype/`. Earlier failed fixture display comparison is preserved, not relabeled as a pass. No unrelated full campaign rerun.

**Isolation:** all 10,899 existing immutable source rows across 15 tables, source UUID/revision 8805, 18 protected artifact/config/executable hashes and unchanged accepted implementation files preserved. Source gateway PID50081/8788 and PostgreSQL PID94665/55438 unchanged. No source mutation, restore, seed, auth write or restart. No other-repo edit.

**256-input CLI bound:** independent small full-history loading/replay resource budget (32 groups of an eight-input scenario), not derived from the upstream refusal cap, not complete outcomes, not a checkpoint/truncation/reset policy. At the bound CLI work refuses. Existing HTTP ingress semantics remain separate. No new refusal API/cap reliance.

Historical runtime/SDK pins remain immutable; archive `5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd`, SDK aggregate `4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1`, runtime aggregate `08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5`. Combined candidate, historical configuration, full outcomes, nonce allocation, checkpoint/retention and lifecycle handoffs remain gates. Live admission disabled, production reorder null, lifecycle operator-only, configuration barriers blocked and MarketConfigurationChanged parked. No live/deployed trading claim, signer/submission, deployment, real keys, commit or push.
