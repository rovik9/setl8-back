#!/usr/bin/env python3
"""Owner-only DEV3000 gateway switch for an auth/read maintenance window."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import time

import dev3000 as profile

ROLLBACK = profile.BASE / 'gateway-switch-rollback.json'


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def checked_recipe(path, expected_hash):
    require(re.fullmatch(r'[0-9a-f]{64}', expected_hash), 'exact recipe digest required')
    require(profile.sha(path) == expected_hash, 'recipe digest mismatch')
    recipe = json.loads(path.read_bytes())
    require(recipe.get('format') == 'setl8-devnet-controlled-local-build-v1', 'controlled build recipe required')
    require(profile.freshness(recipe)['fresh'], 'source or ordinary migration drift')
    for name, tree in [('runtime', 'vendor/lev'), ('sdk', '.deps/setl8-sdk-0.1.0-dev.4')]:
        pin = json.loads((profile.ROOT / f'interfaces/{name}-pin.json').read_bytes())
        for filename, digest in pin['files'].items():
            require(profile.sha(profile.ROOT / tree / filename) == digest, f'immutable {name} drift')
    return recipe


def checked_artifact(recipe):
    path = Path(recipe['executable'])
    require(path.is_absolute() and path.is_file() and not path.is_symlink()
            and path.resolve().is_relative_to(profile.BASE.parent)
            and profile.sha(path) == recipe['sha256']
            and path.name == 'setl8-gateway-' + recipe['sha256'],
            'content-addressed gateway artifact mismatch')
    require(recipe['migration_sha256'] == profile.migration_inputs(), 'ordinary migration drift')


def database():
    profile.db_identity()
    snapshot = profile.sql("""SELECT json_build_object(
      'schema',(SELECT max(version) FROM _sqlx_migrations),
      'migrations_ok',(SELECT count(*)=14 AND bool_and(success) FROM _sqlx_migrations),
      'extension',to_regclass('public.devnet_rehearsal_schema') IS NOT NULL,
      'lineage',(SELECT feed_id FROM read_revision_clock))""")
    require(snapshot['schema'] == 14 and snapshot['migrations_ok'] and not snapshot['extension'],
            'read-only switch requires ordinary schema 14 and absent devnet extension')
    return snapshot


def stop_gateway(state, owner):
    gateway = profile.checked('gateway', state)
    if gateway is None:
        return
    require(gateway['owner'] == owner, 'borrowed gateway')
    os.kill(gateway['pid'], signal.SIGINT)
    for _ in range(100):
        if profile.process(gateway['pid']) is None and not profile.occupied(8792) and not profile.listeners(8792):
            state['gateway'] = None
            state['phase'] = 'stopped'
            profile.save(profile.STATE, state)
            return
        time.sleep(0.1)
    raise RuntimeError('gateway graceful stop did not finish; preserve recorded identity')


def start_gateway(state, recipe, owner):
    require(profile.checked('gateway', state) is None, 'gateway slot not empty')
    checked_artifact(recipe)
    state['build'] = recipe
    state['gateway'] = None
    state['phase'] = 'stopped'
    profile.save(profile.STATE, state)
    with (profile.BASE / 'gateway.log').open('ab') as log:
        child = subprocess.Popen([recipe['executable'], 'dev3000', 'serve'],
                                 cwd=profile.ROOT, env=profile.ENV, stdin=subprocess.DEVNULL,
                                 stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    for _ in range(50):
        identity = profile.process(child.pid)
        if identity and f"{recipe['executable']} dev3000 serve" in identity:
            break
        require(child.poll() is None, 'gateway exited before identity check; inspect log')
        time.sleep(0.05)
    else:
        raise RuntimeError('gateway identity unavailable; reconcile process before retry')
    state['gateway'] = {'pid': child.pid, 'identity': identity, 'executable': recipe['executable'],
                        'sha256': recipe['sha256'], 'owner': owner}
    profile.save(profile.STATE, state)
    for _ in range(60):
        require(child.poll() is None, 'gateway exited; inspect retained log')
        if profile.listeners(8792) == {child.pid}:
            break
        time.sleep(0.1)
    else:
        raise RuntimeError('gateway listener missing; retain ownership record')
    profile.checked('gateway', state)
    require(profile.api_ready(), 'exact-origin gateway readiness failed; rollback is explicit')
    state['phase'] = 'running'
    profile.save(profile.STATE, state)


def finalize(owner, accepted_sha256):
    require(re.fullmatch(r'[0-9a-f]{64}', accepted_sha256), 'exact accepted gateway digest required')
    profile.marker()
    state = profile.load()
    gateway = profile.checked('gateway', state)
    require(gateway is not None and gateway['owner'] == owner and state['phase'] == 'running',
            'accepted running owner gateway required')
    require(gateway['sha256'] == state['build']['sha256'] == accepted_sha256,
            'accepted process/build digest mismatch')
    checked_artifact(state['build'])
    pg = profile.checked('postgres', state)
    require(pg is not None, 'marked PostgreSQL required')
    before = database()
    require(ROLLBACK.is_file() and not ROLLBACK.is_symlink(), 'retained rollback record required')
    raw = ROLLBACK.read_bytes()
    retained = json.loads(raw)
    require(retained['owner'] == owner and retained['postgres'] == pg and retained['database'] == before
            and retained['candidate_sha256'] == accepted_sha256, 'accepted rollback scope mismatch')
    checked_artifact(retained['prior_build'])
    require(profile.api_ready(), 'accepted gateway readiness failed')
    history = profile.BASE / 'gateway-switch-history'
    require(not history.is_symlink(), 'history directory symlink refused')
    history.mkdir(exist_ok=True)
    digest = profile.sha(ROLLBACK)
    archive = history / (digest + '.json')
    if archive.exists():
        require(not archive.is_symlink() and archive.read_bytes() == raw, 'rollback archive conflict')
    else:
        with archive.open('xb') as output:
            output.write(raw)
            output.flush()
            os.fsync(output.fileno())
    require(profile.checked('gateway', state) == gateway
            and profile.checked('postgres', state) == pg and database() == before
            and ROLLBACK.read_bytes() == raw, 'identity changed before finalization')
    profile.save(history / (digest + '.accepted.json'),
                 {'owner': owner, 'gateway': gateway, 'postgres': pg, 'database': before,
                  'accepted_build': state['build'], 'archived_rollback_sha256': digest})
    ROLLBACK.unlink()
    return {'operation': 'finalize', 'gateway': gateway, 'postgres': pg, 'database': before,
            'archived_rollback': str(archive), 'archived_rollback_sha256': digest}


def switch(command, owner, recipe_path=None, recipe_sha256=None):
    profile.marker()
    state = profile.load()
    old = profile.checked('gateway', state)
    require(old is None or old['owner'] == owner, 'borrowed gateway')
    require(old is None or old['sha256'] == state['build']['sha256'],
            'current process and build record disagree')
    pg = profile.checked('postgres', state)
    require(pg is not None, 'existing marked PostgreSQL required')
    before = database()
    if command == 'activate':
        require(old is not None and state['phase'] == 'running', 'original running owner gateway required')
        require(not ROLLBACK.exists(), 'pending rollback record; resolve it first')
        checked_artifact(state['build'])
        recipe = checked_recipe(recipe_path, recipe_sha256)
        checked_artifact(recipe)
        require(recipe['sha256'] != old['sha256'], 'candidate already serving')
        profile.save(ROLLBACK, {'owner': owner, 'postgres': pg, 'database': before,
                                'prior_build': state['build'], 'candidate_sha256': recipe['sha256']})
    else:
        require(ROLLBACK.is_file() and not ROLLBACK.is_symlink(), 'owned rollback record required')
        retained = json.loads(ROLLBACK.read_bytes())
        require(retained['owner'] == owner and retained['postgres'] == pg
                and retained['database'] == before, 'rollback owner or database identity mismatch')
        recipe = retained['prior_build']
        checked_artifact(recipe)
        require(state['build']['sha256'] in {retained['candidate_sha256'], recipe['sha256']},
                'active recipe outside rollback record')
        if old is not None and old['sha256'] == recipe['sha256']:
            require(profile.api_ready(), 'retained original not ready')
            ROLLBACK.unlink()
            return {'gateway': old, 'postgres': pg, 'database': before, 'operation': 'already_original'}
    stop_gateway(state, owner)
    start_gateway(state, recipe, owner)
    require(profile.checked('postgres', state) == pg and database() == before,
            'marked database identity changed during gateway switch')
    if command == 'rollback':
        ROLLBACK.unlink()
    return {'gateway': state['gateway'], 'postgres': pg, 'database': before, 'operation': command}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['activate', 'rollback', 'finalize'])
    parser.add_argument('--owner', required=True)
    parser.add_argument('--recipe', type=Path)
    parser.add_argument('--recipe-sha256')
    parser.add_argument('--accepted-sha256')
    args = parser.parse_args()
    require(re.fullmatch(r'[A-Za-z0-9_.:-]{1,100}', args.owner), 'recorded owner required')
    require((args.recipe is not None and args.recipe_sha256 is not None)
            if args.command == 'activate' else (args.recipe is None and args.recipe_sha256 is None),
            'activate takes one exact reviewed recipe, rollback uses the retained record')
    require((args.accepted_sha256 is not None) == (args.command == 'finalize'),
            'finalize requires the exact reviewed accepted digest')
    profile.marker()
    with (profile.BASE / 'operator.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        result = finalize(args.owner, args.accepted_sha256) if args.command == 'finalize' else switch(
            args.command, args.owner, args.recipe, args.recipe_sha256)
        print(json.dumps(result))


if __name__ == '__main__':
    main()
