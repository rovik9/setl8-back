# Owner-authorized initial export and provenance

The user explicitly authorized this milestone's local export into protected paths. That session instruction overrides the preliminary CLAUDE.md rule requiring manual owner copying. No request for the owner to copy files is needed. After this export, vendor/lev and interfaces/*-pin.json are immutable accepted snapshots. Application code and Cargo adaptations stay outside vendor/. The original protected-directory README files were preserved.

The exact procedure was:

1. Clone the existing backend into /Users/rovik/Documents/setl8-back and switch to codex/execution-recovery-foundation; preserve the clean main scaffold.
2. Read Git state in lev/vault/shared. Their current HEADs exactly matched the three accepted revisions, with only six pre-existing untracked .DS_Store files in lev. No contract command built, formatted, generated, deployed or wrote source.
3. Run `python3 tools/evidence.py export --lev /Users/rovik/Documents/setl8-lev-trading --sdk /Users/rovik/Documents/setl8-sdk --archive <accepted milestone-4 tar.gz>`. It enumerates tracked files at the accepted lev commit; selects only engine, journal-types, evaluator, verifier Cargo.toml/src plus seven named source documents/configs; compares working bytes to git-show bytes; copies them unchanged. The manifest records every path/hash and aggregate fingerprint. No upstream integration tests with fixed private test seeds, build outputs, wallets or unrelated program source were copied.
4. Verify archive SHA-256 5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd. Read all 294 tar files without extracting/writing into the SDK. Compare each with the adjacent workspace and pin every hash plus aggregate content fingerprint in interfaces/sdk-pin.json. SDK files were not edited, formatted or built in place; the backend build uses its own target/ directory.
5. Add application Cargo bindings in runtime/engine and runtime/evaluator. The lib path points to unchanged vendor/lev/crates/*/src/lib.rs. Engine/evaluator package names/version are retained. Their dev-dependency manifests are application-selected for the imported inline unit tests only. The evaluator's journal dependency resolves to the SDK's exact byte-identical journal-types copy; engine points to its application binding. This avoids Cargo's duplicate path-package identity without modifying either source snapshot. The unused verifier interface source is preserved but is not a backend verifier service.
6. Copy the unchanged cu-runtime.json to backend handover/cu-runtime.json, because an upstream inline unit test resolves `CARGO_MANIFEST_DIR/../../handover/cu-runtime.json`. This is an explicit test-fixture path adaptation outside vendor/, checked byte-for-byte by tools/evidence.py. No compute table was regenerated.

`python3 tools/evidence.py check` verifies imported files, unexpected export files, SDK archive file hashes, shared journal bytes, aggregate fingerprints, application pins and the measurement fixture. `--lev SOURCE` additionally verifies the current upstream revision and copied working files; it refuses drift. The initial export command refuses to replace existing accepted manifests. Future changes require a reviewed candidate snapshot/version and an owner-authorized export, not patching vendor/ to make tests pass.

Fingerprints use SHA-256 of sorted UTF-8 `path + NUL + lowercase_file_sha256 + newline` records. This is a content fingerprint, not a Cargo registry checksum or binary reproducibility claim.

- Runtime (57 files): 08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5.
- SDK (294 files): 4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1.
- Runtime source revision: 2c70883ac805f02844530cab5989a98f769ef73e.
- SDK: 0.1.0-dev.4 / setl8-sdk-dev-v1. Vault 4ca958c7b958a3de2e07cc9060cf3a4a93060396; shared 3b0580c47979387e03f11c280d93a5870c66cd3e.

No commits are authorized by this milestone request, so all changes remain local/uncommitted. If commits are later authorized, keep the protected export in a separate `export:` commit and application changes in subsequent commits. The existing protected-path guard is unchanged. Author/committer must be Rovik <therovikdev@gmail.com>, without attribution trailers. No PR/push/remote resource/deployment was created.
