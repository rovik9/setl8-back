#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
python3 tools/provision_sdk.py --check
python3 tools/evidence.py check
packages=(setl8-common setl8-storage setl8-evaluator-service setl8-execution setl8-gateway setl8-publisher setl8-ingestion setl8-observation setl8-chain-indexer)
fmt_args=()
for package in "${packages[@]}"; do fmt_args+=(-p "$package"); done
cargo fmt "${fmt_args[@]}" --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 -m unittest discover -s tools/tests -v
scripts/test_guards.sh
if [ "${1:-}" = database ]; then
  : "${SETL8_TEST_DATABASE_URL:?dedicated test URL required}"
  cargo test -p setl8-gateway --test http --locked -- --ignored --test-threads=1
  cargo test -p setl8-execution --test foundation --locked -- --ignored --test-threads=1
  cargo test -p setl8-ingestion --lib --locked -- --ignored --test-threads=1
  cargo test -p setl8-ingestion --test operations --locked -- --ignored --test-threads=1
  cargo test -p setl8-ingestion --test market_data --locked -- --ignored --test-threads=1
  cargo test -p setl8-chain-indexer --test chain --locked -- --ignored --test-threads=1
fi
