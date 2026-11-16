#!/usr/bin/env python3
"""Seal the fixed sidecar bridge/35-source dependency. Never creates config, GO or source store."""
from pathlib import Path
import json,hashlib,sys,os
import devnet_verifier_driver as driver
ROOT=Path(__file__).resolve().parents[1]
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
files=driver.source_guard();python=Path(sys.executable).resolve();script=ROOT/'tools/devnet_verifier_driver.py'
v={'format':'setl8-devnet-verifier-driver-build-v1','driver':str(script),'driver_sha256':sha(script),'python':str(python),'python_sha256':sha(python),'verifier_root':str(driver.VERIFIER),'verifier_source_manifest_sha256':driver.SOURCE_SHA,'verifier_source_files':files,'acquisition_armed':False,'network_calls':0}
base=ROOT/'.local/devnet-bridge';base.mkdir(parents=True,exist_ok=True);tmp=base/'verifier-build.tmp';tmp.write_text(json.dumps(v,indent=2,sort_keys=True)+'\n');os.replace(tmp,base/'verifier-build.json');print(json.dumps({'record_sha256':sha(base/'verifier-build.json'),'files_verified':len(files),'acquisition_armed':False}))
