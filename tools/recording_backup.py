#!/usr/bin/env python3
"""Local custom-format PostgreSQL backup and isolated, verified restore. No deletion."""
import argparse
import hashlib
import json
import os
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PG = Path(os.environ.get('SETL8_PG_BIN', '/opt/homebrew/opt/postgresql@15/bin'))
SOURCE = 'postgresql://127.0.0.1:55438/setl8_back_local'
ENV = {**os.environ, 'PGOPTIONS': '-c timezone=UTC -c statement_timeout=30000'}

def sha_file(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            h.update(chunk)
    return h.hexdigest()

def psql(url, query):
    return [str(PG / 'psql'), '-X', '-A', '-t', '-v', 'ON_ERROR_STOP=1', url, '-c', query]

def query(url, sql):
    return subprocess.check_output(psql(url, sql), env=ENV, text=True).strip()

def ident(name):
    return '"' + name.replace('"', '""') + '"'

def relation_hash(url, name, order):
    # PostgreSQL streams sorted rows; Python retains one bounded application row.
    command = psql(url, f'SELECT row_to_json(t)::text FROM public.{ident(name)} t ORDER BY {order}')
    process = subprocess.Popen(command, env=ENV, stdout=subprocess.PIPE)
    h = hashlib.sha256()
    count = 0
    try:
        for line in process.stdout:
            h.update(line)
            count += 1
    finally:
        process.stdout.close()
    if process.wait() != 0:
        raise RuntimeError('database fingerprint query failed')
    return {'rows': count, 'sha256': h.hexdigest()}

def snapshot(url):
    tables = query(url, "SELECT tablename FROM pg_tables WHERE schemaname='public' ORDER BY tablename").splitlines()
    result = {}
    for name in tables:
        # Every application table has a primary key. Refuse an ambiguous row order.
        escaped = name.replace("'", "''")
        keys = query(url, "SELECT string_agg(quote_ident(a.attname),',' ORDER BY k.ord) FROM pg_index i CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(attnum,ord) JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.attnum WHERE i.indisprimary AND i.indrelid=('public.'||quote_ident('" + escaped + "'))::regclass")
        if not keys:
            raise ValueError('backup fingerprint requires a primary key: ' + name)
        result[name] = relation_hash(url, name, keys)
    result['view:chain_lifecycle_review'] = relation_hash(url, 'chain_lifecycle_review', 'network,slot,blockhash,event_index,account')
    result['sequences'] = json.loads(query(url, "SELECT COALESCE(jsonb_agg(jsonb_build_object('name',sequencename,'last_value',last_value,'increment_by',increment_by) ORDER BY sequencename),'[]'::jsonb) FROM pg_sequences WHERE schemaname='public'"))
    return result

def verify_database(url):
    binary = ROOT / 'target/debug/setl8-ingestion'
    if not binary.is_file():
        raise RuntimeError('build setl8-ingestion before database verification')
    output = subprocess.check_output([str(binary), 'verify-db'], env={**ENV, 'SETL8_DATABASE_URL': url}, text=True)
    return json.loads(output)

def verify_backup(directory):
    directory = Path(directory)
    if directory.is_symlink():
        raise ValueError('backup directory symlink refused')
    for name in ('manifest.json', 'manifest.sha256', 'database.dump'):
        path = directory / name
        if path.is_symlink() or not path.is_file():
            raise ValueError('missing or unsafe backup file: ' + name)
    if (directory / 'manifest.json').stat().st_size > 4 * 1024 * 1024:
        raise ValueError('backup manifest too large')
    data = (directory / 'manifest.json').read_bytes()
    if hashlib.sha256(data).hexdigest() != (directory / 'manifest.sha256').read_text().strip():
        raise ValueError('backup manifest hash mismatch')
    manifest = json.loads(data)
    if manifest['format'] != 'setl8-postgres-backup-v1' or manifest['source'] != SOURCE:
        raise ValueError('unsupported backup identity')
    if sha_file(directory / 'database.dump') != manifest['dump_sha256']:
        raise ValueError('backup dump hash mismatch')
    return manifest

def backup(directory):
    directory = Path(directory)
    if directory.exists() or directory.is_symlink():
        raise ValueError('choose a new backup directory; existing backups are never overwritten')
    # Require a quiescent local recording source; before/after fingerprints also
    # detect legacy writers or other application mutations during pg_dump.
    if query(SOURCE, 'SELECT count(*) FROM recorder_owners WHERE lease_until>clock_timestamp()') != '0':
        raise ValueError('stop active recording runs before this local backup drill')
    verified = verify_database(SOURCE)
    before = snapshot(SOURCE)
    directory.mkdir(parents=True)
    dump = directory / 'database.dump'
    subprocess.run([str(PG / 'pg_dump'), '--format=custom', '--no-owner', '--no-privileges', '--file', str(dump), SOURCE], env=ENV, check=True)
    with dump.open('rb') as f:
        os.fsync(f.fileno())
    after = snapshot(SOURCE)
    if before != after:
        raise ValueError('source changed during backup; dump preserved without a complete manifest')
    manifest = {'format': 'setl8-postgres-backup-v1', 'source': SOURCE,
                'postgres_version': subprocess.check_output([str(PG / 'pg_dump'), '--version'], text=True).strip(),
                'dump_sha256': sha_file(dump), 'dump_bytes': dump.stat().st_size,
                'snapshot': before, 'raw_and_normalization_verification': verified,
                'boundary': 'pg_dump consistent snapshot; quiescent source verified unchanged before/after',
                'scope': 'full public application SQL state, schema, sequences and derived lifecycle review; source-only SDK/runtime are supplied separately',
                'recorders_auto_started_on_restore': False}
    data = (json.dumps(manifest, indent=2) + '\n').encode()
    for name, payload in [('manifest.json', data), ('manifest.sha256', hashlib.sha256(data).hexdigest().encode())]:
        with (directory / name).open('xb') as f:
            f.write(payload)
            f.flush()
            os.fsync(f.fileno())
    return {'backup': str(directory), 'manifest_sha256': hashlib.sha256(data).hexdigest(),
            'dump_sha256': manifest['dump_sha256'], 'dump_bytes': manifest['dump_bytes'],
            'verified': verified, 'source_unchanged': True}

def restore(directory, name):
    if not re.fullmatch(r'setl8_back_restore_[0-9_]{1,48}', name):
        raise ValueError('restore target must be a new setl8_back_restore_<digits> database')
    manifest = verify_backup(directory)
    if query(SOURCE, "SELECT count(*) FROM pg_database WHERE datname='" + name + "'") != '0':
        raise ValueError('restore target already exists; no database is overwritten')
    before = snapshot(SOURCE)
    target = 'postgresql://127.0.0.1:55438/' + name
    subprocess.run([str(PG / 'createdb'), '-h', '127.0.0.1', '-p', '55438', '--template=template0', name], env=ENV, check=True)
    subprocess.run([str(PG / 'pg_restore'), '--exit-on-error', '--single-transaction', '--no-owner', '--no-privileges', '--dbname', target, str(Path(directory) / 'database.dump')], env=ENV, check=True)
    restored = snapshot(target)
    if restored != manifest['snapshot']:
        raise ValueError('restored application tables/sequences/review differ from the backup')
    verified = verify_database(target)
    if snapshot(SOURCE) != before:
        raise ValueError('original source changed during isolated restore verification')
    result = {'database': name, 'isolated_restore': True, 'all_table_sequence_review_fingerprints_equal': True,
              'verified': verified, 'source_unchanged': True, 'recorders_started': False,
              'scope': 'local isolated logical restore; not replication, point-in-time recovery or failover certification'}
    path = Path(directory) / (name + '-verification.json')
    with path.open('x') as f:
        json.dump(result, f, indent=2)
        f.write('\n')
        f.flush()
        os.fsync(f.fileno())
    return result

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['backup', 'verify', 'restore'])
    parser.add_argument('directory', type=Path)
    parser.add_argument('database', nargs='?')
    args = parser.parse_args()
    if args.command == 'backup':
        result = backup(args.directory)
    elif args.command == 'restore':
        result = restore(args.directory, args.database or '')
    else:
        m = verify_backup(args.directory)
        result = {'verified': True, 'dump_sha256': m['dump_sha256'], 'dump_bytes': m['dump_bytes']}
    print(json.dumps(result, indent=2))

if __name__ == '__main__':
    main()
