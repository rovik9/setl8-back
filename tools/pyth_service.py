#!/usr/bin/env python3
"""Own only the fixed local Pyth market-data sidecar. No credential values in output."""
import hashlib
import json
from pathlib import Path
import os
import signal
import subprocess
import sys
import time
import urllib.request

ROOT=Path(__file__).resolve().parents[1]
BASE=ROOT/".local/pyth-sidecar"
STATE=BASE/"service.json"
SCRIPT=ROOT/"tools/pyth_sidecar.py"
URL="http://127.0.0.1:8794"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def identity(pid):
    p=subprocess.run(["ps","-p",str(pid),"-o","lstart=","-o","command="],capture_output=True,text=True,timeout=3)
    return p.stdout.strip() if p.returncode==0 else None


def listeners():
    p=subprocess.run(["lsof","-nP","-t","-iTCP:8794","-sTCP:LISTEN"],capture_output=True,text=True,timeout=3)
    return {int(v) for v in p.stdout.split()}


def status():
    if not STATE.exists():
        if listeners():
            raise RuntimeError("8794 belongs to an unrecorded process")
        return {"running":False,"address":URL}
    record=json.loads(STATE.read_bytes())
    current=identity(record["pid"])
    if current is None:
        if listeners():
            raise RuntimeError("recorded process gone and port has another owner")
        return {"running":False,"address":URL}
    if current!=record["identity"] or listeners()!={record["pid"]}:
        raise RuntimeError("sidecar identity mismatch")
    with urllib.request.urlopen(URL+"/v1/pyth/status",timeout=2) as response:
        public=json.load(response)
    return {"running":True,"address":URL,"pid":record["pid"],"source_fresh":all(sha(ROOT/name)==digest for name,digest in record["inputs"].items()),"provider":public}


def main():
    command=sys.argv[1] if len(sys.argv)>1 else "status"
    current=status()
    if command=="start" and not current["running"]:
        BASE.mkdir(parents=True,exist_ok=True)
        with (BASE/"service.log").open("ab") as log:
            child=subprocess.Popen([sys.executable,str(SCRIPT)],cwd=ROOT,env=os.environ.copy(),
                stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
        for _ in range(40):
            ident=identity(child.pid)
            if ident and str(SCRIPT) in ident and listeners()=={child.pid}:
                break
            if child.poll() is not None:
                raise RuntimeError("sidecar exited, inspect local service log")
            time.sleep(.1)
        else:
            raise RuntimeError("sidecar startup incomplete, preserve process for review")
        record={"pid":child.pid,"identity":ident,"address":URL,
                "inputs":{str(p.relative_to(ROOT)):sha(p) for p in [SCRIPT,ROOT/"tools/pyth_feed.py"]}}
        STATE.write_text(json.dumps(record,indent=2)+"\n")
        current=status()
    elif command=="stop" and current["running"]:
        record=json.loads(STATE.read_bytes())
        if identity(record["pid"])!=record["identity"]:
            raise RuntimeError("owner changed before stop")
        os.kill(record["pid"],signal.SIGTERM)
        for _ in range(40):
            if not listeners():
                STATE.unlink()
                break
            time.sleep(.1)
        else:
            raise RuntimeError("owned process did not stop, no forced termination")
        current=status()
    elif command not in {"status","start","stop"}:
        raise RuntimeError("choose status, start or stop")
    print(json.dumps(current))


if __name__=="__main__":
    main()
