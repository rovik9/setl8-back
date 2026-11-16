# Accepted SDK source artifact

`setl8-sdk-0.1.0-dev.4.tar.gz` is the exact accepted source archive, SHA-256:

`5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd`

It is stored with this backend so clean-machine/hosted CI builds do not depend on an adjacent checkout, branch, network SDK download or mutable release URL. `python3 tools/provision_sdk.py` checks that archive, every one of the 294 accepted file hashes and the content aggregate in the unchanged `interfaces/sdk-pin.json`, then safely provisions `.deps/setl8-sdk-0.1.0-dev.4`. Existing corrupt output is refused, not silently repaired. Use `--check` to verify without extraction. The extracted sources stay byte-identical; application manifests exclude their nested workspace and bind paths into it without modifying SDK manifests/source.

The SDK content aggregate is `4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1`. `sdk-pin.json` retains its original historical dependency path as import evidence; the executable Cargo dependency now points to `.deps`. Registry dependencies still need normal Cargo availability and are controlled by Cargo.lock/checksums; this is not an air-gapped toolchain bundle. No deployed compatibility is implied by this development-source artifact.
