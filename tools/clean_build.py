#!/usr/bin/env python3
"""Verify the full local source tree builds without any adjacent SDK checkout."""
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]

def main():
    files=subprocess.check_output(['git','ls-files','--cached','--others','--exclude-standard'],cwd=ROOT,text=True).splitlines()
    with tempfile.TemporaryDirectory(prefix='setl8-clean-build-') as temp:
        target=(Path(temp)/'backend').resolve();target.mkdir()
        copied=0
        for name in files:
            source=ROOT/name
            if not source.is_file(): continue
            if source.is_symlink(): raise ValueError('source symlinks are unsupported')
            destination=target/name;destination.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(source,destination);copied+=1
        subprocess.run(['python3','tools/provision_sdk.py'],cwd=target,check=True)
        subprocess.run(['python3','tools/evidence.py','check'],cwd=target,check=True)
        env={**os.environ,'CARGO_TARGET_DIR':str(ROOT/'.local/clean-build-target')}
        metadata=json.loads(subprocess.check_output(['cargo','metadata','--locked','--format-version','1'],cwd=target,env=env,text=True))
        for package in metadata['packages']:
            if package['source'] is None:
                assert Path(package['manifest_path']).is_relative_to(target),package['manifest_path']
        subprocess.run(['cargo','test','--workspace','--locked','--offline'],cwd=target,env=env,check=True)
        result={'copied_files':copied,'adjacent_sdk_present':False,'all_path_dependencies_inside_clean_tree':True,'sdk_archive_sha256':hashlib.sha256((ROOT/'dependencies/setl8-sdk-0.1.0-dev.4.tar.gz').read_bytes()).hexdigest(),'locked_workspace_tests':'passed','registry_dependencies':'Cargo.lock checksums; locked registry provisioning; not an air-gapped build'}
        (ROOT/'.local/clean-build.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))

if __name__=='__main__':main()
