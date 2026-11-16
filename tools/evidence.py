#!/usr/bin/env python3
"""Owner-authorized initial export. Check mode never rewrites accepted evidence."""
import argparse
import hashlib
import json
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LEV_REV = '2c70883ac805f02844530cab5989a98f769ef73e'
ARCHIVE_SHA = '5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd'
DOCS = ['docs/DESIGN.md', 'handover/design-decisions.md', 'handover/module-10.md',
        'handover/verifier-formats.md', 'handover/backend-compute-contract.md',
        'handover/cu-runtime.json', 'config/launch.json']
CRATES = ['engine', 'journal-types', 'evaluator', 'verifier']

def sha(data):
    return hashlib.sha256(data).hexdigest()

def fingerprint(files):
    return sha(''.join(f'{name}\0{digest}\n' for name, digest in sorted(files.items())).encode())

def git(source, *args):
    return subprocess.check_output(['git', '-C', str(source), *args])

def main():
    p = argparse.ArgumentParser()
    p.add_argument('mode', choices=['export', 'check'])
    p.add_argument('--lev', type=Path)
    p.add_argument('--sdk', type=Path, default=ROOT / '.deps/setl8-sdk-0.1.0-dev.4')
    p.add_argument('--archive', type=Path)
    args = p.parse_args()
    manifest_path = ROOT / 'interfaces/runtime-pin.json'
    sdk_path = ROOT / 'interfaces/sdk-pin.json'
    if args.mode == 'export':
        assert args.lev and args.archive
        assert not manifest_path.exists() and not sdk_path.exists(), 'refusing to replace accepted export'
        assert git(args.lev, 'rev-parse', 'HEAD').decode().strip() == LEV_REV
        paths = git(args.lev, 'ls-tree', '-r', '--name-only', LEV_REV).decode().splitlines()
        selected = [name for name in paths if name in DOCS or any(
            name == f'crates/{c}/Cargo.toml' or name.startswith(f'crates/{c}/src/') for c in CRATES)]
        files = {}
        for name in selected:
            data = git(args.lev, 'show', f'{LEV_REV}:{name}')
            assert (args.lev / name).read_bytes() == data, f'tracked source drift: {name}'
            dest = ROOT / 'vendor/lev' / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
            files[name] = sha(data)
        measurement = ROOT / 'handover/cu-runtime.json'
        measurement.parent.mkdir(parents=True, exist_ok=True)
        measurement.write_bytes((ROOT / 'vendor/lev/handover/cu-runtime.json').read_bytes())
        manifest_path.write_text(json.dumps({'source_revision': LEV_REV, 'files': files,
            'fingerprint_sha256': fingerprint(files), 'procedure': 'python3 tools/evidence.py export --lev SOURCE --sdk SDK --archive ACCEPTED_ARCHIVE',
            'transformations': 'None in vendor/. Application Cargo manifests in runtime/ bind unchanged source; journal-types is unified with the SDK byte-identical copy.'}, indent=2, sort_keys=True) + '\n')
        assert sha(args.archive.read_bytes()) == ARCHIVE_SHA, 'archive hash mismatch'
        sdk_files = {}
        with tarfile.open(args.archive, 'r:gz') as archive:
            for item in archive.getmembers():
                assert item.isfile() and not item.issym()
                name = str(Path(item.name).relative_to('setl8-sdk-0.1.0-dev.4'))
                assert '..' not in Path(name).parts
                data = archive.extractfile(item).read()
                assert (args.sdk / name).read_bytes() == data, f'SDK differs: {name}'
                sdk_files[name] = sha(data)
        sdk_path.write_text(json.dumps({'sdk_version': '0.1.0-dev.4', 'profile': 'setl8-sdk-dev-v1',
            'archive_sha256': ARCHIVE_SHA, 'content_fingerprint_sha256': fingerprint(sdk_files),
            'files': sdk_files, 'dependency': '../setl8-sdk/crates/setl8-sdk',
            'deployment_verified': False}, indent=2, sort_keys=True) + '\n')
    runtime = json.loads(manifest_path.read_text())
    sdk = json.loads(sdk_path.read_text())
    assert fingerprint(runtime['files']) == runtime['fingerprint_sha256']
    assert fingerprint(sdk['files']) == sdk['content_fingerprint_sha256']
    common = (ROOT / 'crates/common/src/lib.rs').read_text()
    assert runtime['fingerprint_sha256'] in common and sdk['content_fingerprint_sha256'] in common
    assert (ROOT / 'handover/cu-runtime.json').read_bytes() == (ROOT / 'vendor/lev/handover/cu-runtime.json').read_bytes()
    for name, digest in runtime['files'].items():
        assert sha((ROOT / 'vendor/lev' / name).read_bytes()) == digest, f'export modified: {name}'
        if args.lev:
            assert sha((args.lev / name).read_bytes()) == digest, f'upstream changed: {name}'
    actual_exports = {str(p.relative_to(ROOT / 'vendor/lev')) for p in (ROOT / 'vendor/lev').rglob('*') if p.is_file()}
    assert actual_exports == set(runtime['files']), 'unexpected or missing export file'
    if args.lev:
        assert git(args.lev, 'rev-parse', 'HEAD').decode().strip() == runtime['source_revision'], 'upstream revision advanced; review, do not rebaseline'
    for name, digest in sdk['files'].items():
        assert sha((args.sdk / name).read_bytes()) == digest, f'SDK changed: {name}'
    # This byte equality allows the two consumers to use one Cargo package identity.
    for p in (ROOT / 'vendor/lev/crates/journal-types').rglob('*'):
        if p.is_file():
            other = args.sdk / 'crates/setl8-sdk/vendor/journal-types' / p.relative_to(ROOT / 'vendor/lev/crates/journal-types')
            assert p.read_bytes() == other.read_bytes(), f'journal-types mismatch: {p.name}'
    print(json.dumps({'runtime_files': len(runtime['files']), 'runtime_fingerprint': runtime['fingerprint_sha256'],
        'sdk_files': len(sdk['files']), 'sdk_fingerprint': sdk['content_fingerprint_sha256'], 'source_revision': runtime['source_revision']}, indent=2))

if __name__ == '__main__':
    main()
