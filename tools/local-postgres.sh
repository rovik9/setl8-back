#!/usr/bin/env bash
# Dedicated loopback-only test cluster. Never uses the default PostgreSQL service.
set -euo pipefail
cd "$(dirname "$0")/.."
pg_bin="${SETL8_PG_BIN:-/opt/homebrew/opt/postgresql@15/bin}"
pg_root="$PWD/.local/postgres"
pg_port="55438"
case "${1:-}" in
  start)
    mkdir -p "$pg_root/socket"
    if [ ! -f "$pg_root/data/PG_VERSION" ]; then
      "$pg_bin/initdb" -D "$pg_root/data" --auth=trust --no-locale --encoding=UTF8 >/dev/null
      cat >> "$pg_root/data/postgresql.conf" <<CONF
listen_addresses = '127.0.0.1'
port = $pg_port
unix_socket_directories = '$pg_root/socket'
fsync = on
synchronous_commit = on
full_page_writes = on
CONF
    fi
    if ! "$pg_bin/pg_ctl" -D "$pg_root/data" status >/dev/null 2>&1; then
      "$pg_bin/pg_ctl" -D "$pg_root/data" -l "$pg_root/server.log" start -w
    fi
    if ! "$pg_bin/psql" -h "$pg_root/socket" -p "$pg_port" -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname='setl8_back_local'" | rg -q 1; then
      "$pg_bin/createdb" -h "$pg_root/socket" -p "$pg_port" setl8_back_local
    fi
    echo "export SETL8_DATABASE_URL=postgresql://127.0.0.1:$pg_port/setl8_back_local"
    ;;
  stop) "$pg_bin/pg_ctl" -D "$pg_root/data" stop -m fast -w ;;
  status) "$pg_bin/pg_ctl" -D "$pg_root/data" status ;;
  *) echo 'usage: tools/local-postgres.sh start|stop|status' >&2; exit 2 ;;
esac
