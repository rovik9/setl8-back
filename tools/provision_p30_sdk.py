#!/usr/bin/env python3
"""Additive, immutable P30-only SDK source. Does not edit original SDK/runtime pins or dev.4 tree."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import tarfile
import tempfile
ROOT=Path(__file__).resolve().parents[1]
ARCHIVE_SHA='b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f'
MANIFEST_SHA='012c1d9bc861d89b3898b3fc1597d2cfa3c6aae4f18b524fa906ed1fc7f70b0b'
DESCRIPTOR_SHA='077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6'
ARCHIVE=ROOT/'dependencies/p30'/ARCHIVE_SHA/'setl8-sdk-0.1.0-dev.5.tar.gz'
DEST=ROOT/'.deps/p30'/ARCHIVE_SHA

def sha(data):return hashlib.sha256(data).hexdigest()
def verify(root):
    manifest=root/'compatibility/p30-candidate.json'
    if sha(manifest.read_bytes())!=MANIFEST_SHA:raise ValueError('P30 manifest hash mismatch')
    data=json.loads(manifest.read_text());files=data['source_sha256']
    if len(files)!=311:raise ValueError('unexpected P30 source inventory')
    expected=set(files)|{'compatibility/p30-candidate.json'}
    actual={str(p.relative_to(root)) for p in root.rglob('*') if p.is_file()}
    if actual!=expected or any(p.is_symlink() for p in root.rglob('*')):raise ValueError('unexpected P30 source entries')
    for name,h in files.items():
        if sha((root/name).read_bytes())!=h:raise ValueError('P30 member hash mismatch: '+name)
    if sha((root/'compatibility/p30-descriptor.json').read_bytes())!=DESCRIPTOR_SHA:raise ValueError('P30 descriptor mismatch')

def provision(import_archive=None,check=False):
    if import_archive:
        data=Path(import_archive).read_bytes()
        if sha(data)!=ARCHIVE_SHA:raise ValueError('unapproved P30 source archive')
        ARCHIVE.parent.mkdir(parents=True,exist_ok=True)
        if ARCHIVE.exists() and ARCHIVE.read_bytes()!=data:raise ValueError('refuse archive replacement')
        if not ARCHIVE.exists():ARCHIVE.write_bytes(data)
    if sha(ARCHIVE.read_bytes())!=ARCHIVE_SHA:raise ValueError('P30 archive mismatch')
    if DEST.is_symlink() or DEST.parent.is_symlink():raise ValueError('P30 symlink destination refused')
    if DEST.exists():verify(DEST);return DEST
    if check:raise ValueError('P30 source absent; provision explicitly')
    DEST.parent.mkdir(parents=True,exist_ok=True);stage=Path(tempfile.mkdtemp(prefix='p30-stage-',dir=DEST.parent))
    try:
        seen=set()
        with tarfile.open(ARCHIVE,'r:gz') as source:
            for member in source:
                path=PurePosixPath(member.name)
                if not member.isfile() or path.is_absolute() or '..' in path.parts or path.parts[0]!='setl8-sdk-0.1.0-dev.5' or member.size>8*1024*1024:raise ValueError('unsafe P30 archive member')
                name=str(PurePosixPath(*path.parts[1:]))
                if name in seen:raise ValueError('duplicate P30 member')
                seen.add(name);target=stage/name;target.parent.mkdir(parents=True,exist_ok=True)
                target.write_bytes(source.extractfile(member).read());target.chmod(0o444)
        verify(stage);os.rename(stage,DEST)
    finally:
        if stage.exists():shutil.rmtree(stage)
    return DEST

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--import-archive');p.add_argument('--check',action='store_true');a=p.parse_args();print(provision(a.import_archive,a.check))
