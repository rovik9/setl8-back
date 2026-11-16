#!/usr/bin/env python3
"""Build and record the pure public vault reader. No service or provider calls."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
def main():
    source = ROOT / "tools/vault-status-reader"
    env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / "tools/p30-actions-adapter/target"))
    subprocess.run(["cargo", "build", "--manifest-path", str(source/"Cargo.toml"), "--locked", "--offline"],
                   cwd=ROOT, env=env, check=True)
    binary = Path(env["CARGO_TARGET_DIR"]) / "debug/setl8-vault-status-reader"
    digest = sha(binary)
    base = ROOT / ".local/vault-status"
    base.mkdir(parents=True, exist_ok=True)
    dest = base / ("reader-" + digest)
    if not dest.exists():
        shutil.copyfile(binary, dest)
        dest.chmod(0o555)
    assert sha(dest) == digest
    files = [source/"Cargo.toml", source/"Cargo.lock", source/"src/main.rs",
             ROOT/"tools/p30-actions-adapter/src/programs.rs"]
    record = {"format": "setl8-vault-status-reader-build-v1", "binary": str(dest.relative_to(ROOT)),
              "binary_sha256": digest, "inputs": {str(p.relative_to(ROOT)): sha(p) for p in files},
              "network": False, "signing": False}
    data = json.dumps(record, indent=2, sort_keys=True) + "\n"
    temp = base / "reader-build.tmp"
    temp.write_text(data)
    temp.replace(base/"reader-build.json")
    print(json.dumps(record))
if __name__ == "__main__":
    main()
