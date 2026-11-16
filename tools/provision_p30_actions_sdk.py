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
ARCHIVE_SHA='7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2'
MANIFEST_SHA='2dcac92529b7ef1418d89e23cd239e95ce3bdefbed974e41ea4a0e290192729b'
DESCRIPTOR_SHA='00d100163f8d246156d4419cae7ba972ae2b005828069aa359693a543c9a517e'
ARCHIVE=ROOT/'dependencies/p30-actions'/ARCHIVE_SHA/'setl8-sdk-0.1.0-dev.6.tar.gz'
DEST=ROOT/'.deps/p30-actions'/ARCHIVE_SHA

def sha(data):return hashlib.sha256(data).hexdigest()
def verify(root):
    manifest=root/'compatibility/p30-actions-candidate.json'
    if sha(manifest.read_bytes())!=MANIFEST_SHA:raise ValueError('P30 manifest hash mismatch')
    data=json.loads(manifest.read_text());files=data['source_sha256']
    if len(files)!=352:raise ValueError('unexpected P30 source inventory')
    expected=set(files)|{'compatibility/p30-actions-candidate.json'}
    actual={str(p.relative_to(root)) for p in root.rglob('*') if p.is_file()}
    if actual!=expected or any(p.is_symlink() for p in root.rglob('*')):raise ValueError('unexpected P30 source entries')
    for name,h in files.items():
        if sha((root/name).read_bytes())!=h:raise ValueError('P30 member hash mismatch: '+name)
    if sha((root/'compatibility/p30-actions-descriptor.json').read_bytes())!=DESCRIPTOR_SHA:raise ValueError('P30 descriptor mismatch')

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
                if not member.isfile() or path.is_absolute() or '..' in path.parts or path.parts[0]!='setl8-sdk-0.1.0-dev.6' or member.size>8*1024*1024:raise ValueError('unsafe P30 archive member')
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
