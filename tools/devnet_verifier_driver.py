"""Fixed verifier-owned single-burst bridge. No backend GMX transport or signing.
The parent must independently check fresh chain state before and after this call.
No defaults arm acquisition; run plan and immutable stage evidence are read from marked55456.
"""
from pathlib import Path
import argparse, hashlib, json, os, re, subprocess, sys, time
ROOT = Path(__file__).resolve().parents[1]
VERIFIER = Path('/Users/rovik/Documents/setl8-verif')
SOURCE_SHA = '50cd34c60350b1b2ddc89cc2ba524c12b5ea136e2a84b960ac64d6ff30c15c5b'
DB = 'postgresql://127.0.0.1:55456/setl8_back_dev3000'

def sha(b):
    return hashlib.sha256(b).hexdigest()

def canonical(v):
    return json.dumps(v, sort_keys=True, separators=(',', ':'), ensure_ascii=False).encode()

def limited(path, cap):
    path = Path(path)
    if not (not path.is_symlink() and path.is_file() and (path.stat().st_size <= cap)):
        raise RuntimeError('regular bounded evidence file required')
    b = path.read_bytes()
    if not len(b) <= cap:
        raise RuntimeError('guard rejected')
    return b

def reviewed_config(path, expected_identity, expected_file_sha):
    from verifier.btc_burst import configuration
    from verifier.config import identity, load

    raw = limited(path, 131072)
    if sha(raw) != expected_file_sha:
        raise RuntimeError('fixed operational config file hash mismatch')
    expected = configuration(VERIFIER / 'data/devnet-btc-on-demand-v1')
    loaded = load(path)
    if (limited(path, 131072) != raw or loaded != expected
            or identity(loaded) != expected_identity):
        raise RuntimeError('fixed operational config not installed/reviewed')
    return loaded


def source_guard():
    frozen = VERIFIER / 'releases/predecessor-guard-v1'
    raw = limited(frozen / 'SOURCE_MANIFEST.json', 65536)
    if not sha(raw) == SOURCE_SHA:
        raise RuntimeError('verifier source manifest changed')
    files = json.loads(raw)
    if not len(files) == 35:
        raise RuntimeError('guard rejected')
    for name, digest in files.items():
        if not ('..' not in Path(name).parts and (not Path(name).is_absolute())):
            raise RuntimeError('guard rejected')
        if not sha(limited(VERIFIER / name, 2 * 1024 * 1024)) == digest:
            raise RuntimeError('current verifier source changed: ' + name)
        if not sha(limited(frozen / name, 2 * 1024 * 1024)) == digest:
            raise RuntimeError('frozen verifier source changed: ' + name)
    return files

def query(sql):
    env = {k: v for k, v in os.environ.items() if not k.startswith('PG')}
    env['PGOPTIONS'] = '-c default_transaction_read_only=on -c statement_timeout=2000'
    out = subprocess.check_output(['/opt/homebrew/opt/postgresql@15/bin/psql', DB, '-XqAt', '-v', 'ON_ERROR_STOP=1', '-c', sql], env=env, timeout=5)
    return json.loads(out)

def write_once(path, b):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open('xb') as f:
        f.write(b)
        f.flush()
        os.fsync(f.fileno())

def main():
    p = argparse.ArgumentParser()
    p.add_argument('phase', choices=['open', 'close'])
    p.add_argument('--run', required=True)
    p.add_argument('--job', required=True)
    a = p.parse_args()
    if not (re.fullmatch('[0-9a-f]{64}', a.run) and re.fullmatch('[0-9a-f]{64}', a.job)):
        raise RuntimeError('guard rejected')
    source_guard()
    identity = query("SELECT json_build_object('marker',current_setting('setl8.profile',true),'directory',current_setting('data_directory'),'db',current_database(),'port',inet_server_port())")
    if not identity == {'marker': 'setl8-localhost3000-v1', 'directory': str(ROOT / '.local/dev3000/postgres'), 'db': 'setl8_back_dev3000', 'port': 55456}:
        raise RuntimeError('fixed marked database required')
    row = query("SELECT json_build_object('plan_hex',encode(r.plan_bytes,'hex'),'plan_sha',r.plan_sha256,'state',j.state,'context_hex',encode(s.evidence_bytes,'hex'),'context_sha',s.evidence_sha256,'received',s.received_ns::text,'now',floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric::text) FROM devnet_rehearsal_runs r JOIN devnet_rehearsal_jobs j USING(run_id) JOIN devnet_rehearsal_stage_contexts s ON s.job_id=j.job_id WHERE r.run_id='" + a.run + "' AND j.job_id='" + a.job + "' AND r.expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000) ORDER BY s.received_ns DESC LIMIT 1")
    if not (row and row['state'] == 'observing'):
        raise RuntimeError('source job not observing')
    plan_bytes = bytes.fromhex(row['plan_hex'])
    if not sha(plan_bytes) == row['plan_sha']:
        raise RuntimeError('guard rejected')
    plan = json.loads(plan_bytes)
    evidence = bytes.fromhex(row['context_hex'])
    if not sha(evidence) == row['context_sha']:
        raise RuntimeError('guard rejected')
    stage = json.loads(evidence)
    now = int(row['now'])
    if not (0 <= now - int(row['received']) < 15000000000 and stage['phase'] == a.phase):
        raise RuntimeError('fresh stage chain evidence absent')
    if not (plan['format'] == 'setl8-devnet-armed-run-v1' and plan['verifier_acquisition_enabled'] is True):
        raise RuntimeError('explicit verifier acquisition plan required')
    context = plan['verifier_context']
    context_hash = sha(canonical(context))
    if not (context_hash == plan['verifier_context_sha256'] and stage['immutable_context_sha256'] == context_hash):
        raise RuntimeError('guard rejected')
    sys.path.insert(0, str(VERIFIER))
    config_path = VERIFIER / 'config/devnet-btc-on-demand-v1.json'
    reviewed_config(config_path, plan['verifier_config_sha256'], plan['verifier_config_file_sha256'])
    control = ROOT / '.local/devnet-bridge/runs' / a.run
    context_path = control / 'verifier-context.json'
    if context_path.exists():
        if not limited(context_path, 8192) == canonical(context):
            raise RuntimeError('immutable context conflict')
    else:
        write_once(context_path, canonical(context))
    issued = time.time_ns()
    expires = min(issued + 30000000000, int(plan['expires_unix_ns']))
    if not issued < expires:
        raise RuntimeError('guard rejected')
    go = {'format': 'setl8-btc-acquisition-go-v1', 'phase': a.phase, 'approval_ref': plan['verifier_acquisition_approval_ref'], 'context_sha256': context_hash, 'config_sha256': plan['verifier_config_sha256'], 'issued_ns': str(issued), 'expires_ns': str(expires)}
    go_path = control / (a.phase + '-go.json')
    write_once(go_path, canonical(go))
    env = {**os.environ, 'PYTHONDONTWRITEBYTECODE': '1'}
    proc = subprocess.run([sys.executable, str(VERIFIER / 'tools/btc_go.py'), a.phase, '--config', str(config_path), '--go', str(go_path), '--context', str(context_path)], cwd=VERIFIER, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=45)
    result_bytes = limited(VERIFIER / 'data/btc-go-control-v1' / (a.phase + '-evidence/result.json'), 65536)
    receipt = json.loads(result_bytes)
    if not (proc.returncode == 0 and receipt['state'] == 'new_btc_recorded' and (receipt['account_context_sha256'] == context_hash)):
        raise RuntimeError('burst did not produce usable new BTC evidence')
    prefix = VERIFIER / 'data/btc-go-control-v1' / (a.phase + '-evidence/prefix')
    anchor = VERIFIER / 'data/btc-go-control-v1' / (a.phase + '-evidence/anchors/prefix.sha256')
    manifest_hash = limited(anchor, 100).decode().strip()
    if not sha(limited(prefix / 'manifest.json', 65536)) == manifest_hash:
        raise RuntimeError('guard rejected')
    from verifier.archive import verify_prefix
    verify_prefix(prefix, manifest_hash)
    evidence_path = prefix.parent / 'btc-evidence.json'
    evidence_bytes = limited(evidence_path, 65536)
    evidence = json.loads(evidence_bytes)
    if not (evidence['format'] == 'setl8-btc-burst-evidence-v1' and evidence['scope'] == 'recording_only_no_admission'):
        raise RuntimeError('guard rejected')
    output = {'format': 'setl8-backend-verifier-export-v1', 'phase': a.phase, 'immutable_context_sha256': context_hash, 'source_manifest_sha256': SOURCE_SHA, 'receipt_utf8_hex': result_bytes.hex(), 'receipt_sha256': sha(result_bytes), 'btc_evidence_utf8_hex': evidence_bytes.hex(), 'btc_evidence_sha256': sha(evidence_bytes), 'prefix': str(prefix), 'anchor': str(anchor), 'manifest_sha256': manifest_hash}
    encoded = canonical(output)
    if not len(encoded) <= 131072:
        raise RuntimeError('guard rejected')
    sys.stdout.buffer.write(encoded)
if __name__ == '__main__':
    try:
        main()
    except Exception as e:
        print('verifier stage blocked: ' + str(e), file=sys.stderr)
        sys.exit(1)
