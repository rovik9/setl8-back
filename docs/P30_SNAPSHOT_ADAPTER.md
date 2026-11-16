# P30 offline snapshot adapter checkpoint

This additive backend adapter consumes supplied account snapshots and calculates catalogue/quote candidates. It does not acquire RPC data, authenticate a deployment, serve a quote, sign, submit, register an evaluator account or apply lifecycle. Ordinary gateway purchase capability remains disabled. Acquisition work and its actual evidence are reported separately in [P30_ACQUISITION.md](P30_ACQUISITION.md).

## Immutable adoption

Origin accepted narrow purchase/account-read consumption of SDK `0.1.0-dev.5`, namespace `p30_devnet`, profile `p30-devnet-2026-10-31-v1`. Archive SHA256: `b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f`; candidate manifest: `012c1d9bc861d89b3898b3fc1597d2cfa3c6aae4f18b524fa906ed1fc7f70b0b`; descriptor: `077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6`.

`tools/provision_p30_sdk.py` verifies the checked-in hash-addressed archive, the manifest and all 311 listed source hashes, plus the manifest itself (312 members). It rejects unsafe/duplicate/non-file archive members and unexpected extracted files. Extraction lives under `.deps/p30/<archive SHA>`. Clean machines can provision from the recorded archive without an adjacent checkout. `--check` verifies existing materialization. No mutable branch is resolved.

`tools/p30-snapshot-adapter` is a separate Cargo workspace with its own lockfile and exact `p30-sdk` alias. It avoids replacing the accepted gateway/runtime dependency graph. Builds use `CARGO_TARGET_DIR=.local/purchase-foundation/target`, `--locked --offline`. Original dev.4 SDK, `vendor/`, SDK/runtime pins and root lockfile remain unchanged from the accepted task baseline.

## Input and output

The bounded stdin/stdout interface is specified in [p30-snapshot-v1.d.ts](../contracts/p30-snapshot-v1.d.ts). It accepts at most 64 KiB, rejects unknown fields and duplicate descriptor fields, and requires two named supplied finalized snapshots with all 11 exact roles. Labels do not attest endpoint identity or infrastructure independence. Context slots are separately retained; `minimum_context_slot` is a floor, never an exact historical bank. Raw-response hashes are caller claims at this layer; computed snapshot/account hashes bind the supplied normalized bytes.

SDK checked readers validate config, ruleset, registry, vault and wallet identities/layouts. Every registry tier must agree with the ruleset's price and size. Wallet absence must be explicitly supplied by both observations; malformed/missing acquisition is not converted to absence. Counter overflow, occupied next account, banned wallet and active-account capacity refuse a candidate. The classic SPL reader checks mint owner/initialization/six decimals and each token account's exact derived address, mint, authority and usable state. Prices, fees, balances, slots and times remain decimal strings. Fees use integer ceiling: `(price_atoms * bps + 9999) / 10000`, implemented with u128 intermediates and checked u64 output.

Each result always states `authoritative_quote:false`, `serving_capability:"disabled"`, `actual_charge:null`, `verified_ownership:false`, and `reservation:false`. Estimated SOL fees/rent are null. Account presence/owner/data hashes and supplied provenance remain exposed. Public quote amounts reserve no counter or funds. SDK-owned account-pair decoding is an unadmitted observation only: the canonical TradingAccount layout has no tier index, so `tier_index:null` is explicit; no substitute field is invented.

## Validation and evidence limits

Seven focused consumer tests pass, including exact amounts beyond JavaScript's safe range and overflow, descriptor/context/role disagreements, wallet absence and next-account handling, SPL mint/token constraints, owned-pair mismatch, bounded JSON/CLI behavior and USDT/USDC isolation. Scoped Clippy with warnings denied, formatting and strict TypeScript declarations pass. Logs and artifact hashes are in [p30-snapshot-adapter-evidence.json](p30-snapshot-adapter-evidence.json).

All seven tests use synthetic fixtures. The SDK codec corpus intentionally contains a one-tier registry alongside a ten-tier ruleset; it is not a coherent economic deployment snapshot. The backend's separately generated ten-tier consumer fixture preserves strict economics checks. No test fixture is represented as chain or wallet evidence. SDK campaigns and the already accepted purchase-foundation campaign were not rerun for this independent adapter.

## Preservation and remaining gates

Saved read-only preservation comparison retains 10,899 existing source rows and 429 prototype rows, both lineage UUIDs/revisions, migration 12, zero purchase tables and original service PIDs. No listener was started or stopped by this adapter. The previously reported unattributed root on-disk gateway build remains an explicit exception: disk SHA `2f0bb5913979bcc0b277e680a9355ead2f3b6f8ad1714a8fda76fc1848f64147` differs from initial task baseline; the source process was not restarted and still maps a different inode. No loaded-byte hash or attribution is asserted. See the accepted [purchase foundation report](PURCHASE_FOUNDATION.md).

Fresh authenticated acquisition, program image/upgrade checks, receipt observer/matcher, ownership discovery and a separately reviewed isolated serving profile remain required. No runtime re-export, pending API workaround, live market admission, production reorder policy, automatic lifecycle, partial TP workaround, signing or submission is introduced. The original service databases/configuration and other repositories remain untouched.
