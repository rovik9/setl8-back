#!/usr/bin/env python3
"""Provision only the accepted immutable source artifact; never read the laptop SDK."""
import argparse
import hashlib
import json
import os
import shutil
import tarfile
import tempfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
PREFIX = 'setl8-sdk-0.1.0-dev.4'
SHA = '5acde8df3fc4be31dbcb80106b7a7d491a5e60bd8d37d67da62dda0d19e33fbd'

def digest(data):
    return hashlib.sha256(data).hexdigest()

def verify_tree(destination, pin):
    actual = set()
    for file in destination.rglob('*'):
        if file.is_symlink():
            raise ValueError('SDK tree contains symlink')
        if file.is_file():
            name = file.relative_to(destination).as_posix()
            actual.add(name)
            if pin['files'].get(name) != digest(file.read_bytes()):
                raise ValueError(f'SDK source hash mismatch: {name}')
    if actual != set(pin['files']):
        raise ValueError('SDK source file list mismatch')

def provision(root=ROOT, archive=None, destination=None, check=False):
    root = Path(root)
    archive = Path(archive) if archive else root / 'dependencies' / (PREFIX + '.tar.gz')
    destination = Path(destination) if destination else root / '.deps' / PREFIX
    pin = json.loads((root / 'interfaces/sdk-pin.json').read_text())
    if pin['archive_sha256'] != SHA or digest(archive.read_bytes()) != SHA:
        raise ValueError('accepted SDK archive hash mismatch')
    aggregate = digest(''.join(f'{p}\0{h}\n' for p,h in sorted(pin['files'].items())).encode())
    if aggregate != pin['content_fingerprint_sha256']:
        raise ValueError('SDK manifest fingerprint mismatch')
    if destination.is_symlink() or destination.parent.is_symlink():
        raise ValueError('SDK destination must not be a symlink')
    if destination.exists():
        verify_tree(destination, pin)
        return destination
    if check:
        raise ValueError('SDK is not provisioned; run python3 tools/provision_sdk.py')
    destination.parent.mkdir(parents=True, exist_ok=True)
    staging = Path(tempfile.mkdtemp(prefix='sdk-stage-', dir=destination.parent))
    try:
        seen = set()
        with tarfile.open(archive, 'r:gz') as tar:
            for member in tar:
                path = PurePosixPath(member.name)
                if not member.isfile() or path.is_absolute() or '..' in path.parts or path.parts[0] != PREFIX:
                    raise ValueError('unsafe SDK archive member')
                name = PurePosixPath(*path.parts[1:]).as_posix()
                if name in seen or name not in pin['files'] or member.size > 8 * 1024 * 1024:
                    raise ValueError('unexpected SDK archive member')
                seen.add(name)
                data = tar.extractfile(member).read()
                if digest(data) != pin['files'][name]:
                    raise ValueError(f'SDK archive file hash mismatch: {name}')
                target = staging / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
                target.chmod(0o444)
        verify_tree(staging, pin)
        # Never merge/repair an existing tree or overwrite an SDK checkout.
        os.rename(staging, destination)
    finally:
        if staging.exists(): shutil.rmtree(staging)
    return destination

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--check', action='store_true')
    args=p.parse_args()
    print(provision(check=args.check))

if __name__=='__main__': main()
