#!/usr/bin/env python3
"""Build/seal the reviewed pure dev6 adapter; never starts services or chain I/O."""
from pathlib import Path
import hashlib,json,subprocess,os,shutil
import provision_p30_actions_sdk as sdk
ROOT=Path(__file__).resolve().parents[1]
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
 sdk.provision(check=True)
 source=ROOT/'tools/p30-actions-adapter'
 subprocess.run(['cargo','build','--manifest-path',str(source/'Cargo.toml'),'--locked','--offline'],cwd=ROOT,check=True)
 binary=source/'target/debug/setl8-p30-actions-adapter';digest=sha(binary)
 base=ROOT/'.local/devnet-bridge';dest=base/'bin'/('p30-actions-adapter-'+digest);dest.parent.mkdir(parents=True,exist_ok=True)
 if dest.exists():assert sha(dest)==digest,'existing binary mismatch'
 else:shutil.copyfile(binary,dest);dest.chmod(0o555)
 paths=[source/'Cargo.toml',source/'Cargo.lock',*sorted((source/'src').rglob('*.rs'))]
 record={'format':'setl8-devnet-adapter-build-v1','sdk_source_sha256':sdk.ARCHIVE_SHA,'descriptor_sha256':sdk.DESCRIPTOR_SHA,'origin_review_sha256':'2a505c8c54ff93ffb2710804b0a7c1a770c186de2a7238906804c45a98827ad0','binary':str(dest.relative_to(ROOT)),'binary_sha256':digest,'inputs':{str(p.relative_to(ROOT)):sha(p)for p in paths},'capabilities':['read_configuration','read_origin','compile_post_journal','verify_programs','verify_purchase_origin','verify_post_journal_receipt'],'network':False,'signing':False,'submission':False}
 temp=base/'adapter-build.tmp';temp.write_text(json.dumps(record,indent=2,sort_keys=True)+'\n');os.replace(temp,base/'adapter-build.json');print(json.dumps({'binary':str(dest),'sha256':digest,'record_sha256':sha(base/'adapter-build.json')}))
if __name__=='__main__':main()
