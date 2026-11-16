#!/usr/bin/env python3
"""Seal public fixed signer code/Node only. Never imports signer code or reads custody/store files."""
from pathlib import Path
import hashlib,json,os
ROOT=Path(__file__).resolve().parents[1]
SIGN=Path('/Users/rovik/Documents/setl8-sign');BRIDGE=SIGN/'p30-actions/bridge'
NODE=Path('/Users/rovik/.hermes/node/bin/node')
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
 paths=[*sorted((SIGN/'src').glob('*.mjs')),*sorted(BRIDGE.glob('*.mjs')),*sorted(BRIDGE.glob('*.json')),SIGN/'p30-actions/preflight.mjs',SIGN/'p30-actions/public-reference.json',SIGN/'p30/public-reference.json',SIGN/'package.json']
 for name in ['package-lock.json','npm-shrinkwrap.json']:
  if (SIGN/name).is_file():paths.append(SIGN/name)
 manifest=json.loads((BRIDGE/'dev6-manifest.json').read_text())
 vendor=BRIDGE/'vendor'/('dev6-'+manifest['archive_sha256'])
 for name,expected in manifest['files'].items():
  if not name.startswith('package/') or '..' in Path(name).parts:raise RuntimeError('vendor source name')
  p=vendor/name
  if sha(p)!=expected:raise RuntimeError('immutable vendor hash mismatch')
  paths.append(p)
 files={}
 for p in sorted(set(paths)):
  if not p.is_file() or p.is_symlink() or p.stat().st_size>6*1024*1024:raise RuntimeError('regular bounded public code only')
  files[str(p.relative_to(SIGN))]=sha(p)
 if len(files)>256:raise RuntimeError('source inventory bound')
 v={'format':'setl8-devnet-signer-transport-build-v1','signer_root':str(SIGN),'entrypoint':str(BRIDGE/'cli.mjs'),'node':str(NODE),'node_sha256':sha(NODE),'files':files,'authority_invoked':False,'acquisition_invoked':False,'submission_invoked':False}
 base=ROOT/'.local/devnet-bridge';base.mkdir(parents=True,exist_ok=True);tmp=base/'signer-transport-build.tmp';tmp.write_text(json.dumps(v,indent=2,sort_keys=True)+'\n');os.replace(tmp,base/'signer-transport-build.json');print(json.dumps({'sha256':sha(base/'signer-transport-build.json'),'public_code_files':len(files),'authority_invoked':False}))
if __name__=='__main__':main()
