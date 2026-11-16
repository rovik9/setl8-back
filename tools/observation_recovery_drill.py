#!/usr/bin/env python3
"""Abrupt restart of this repository's dedicated cluster after raw-capture acknowledgment."""
import os
import subprocess
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
PG=Path('/opt/homebrew/opt/postgresql@15/bin')
URL='postgresql://127.0.0.1:55438/setl8_back_local'

def run(*args):subprocess.run(args,cwd=ROOT,env={**os.environ,'SETL8_TEST_DATABASE_URL':URL},check=True)

def main():
    data=ROOT/'.local/postgres/data'
    assert data.is_dir() and (data/'PG_VERSION').read_text().strip()=='15'
    run('cargo','build','-p','setl8-ingestion','--example','raw_recovery','--locked')
    run('target/debug/examples/raw_recovery','seed')
    run(str(PG/'pg_ctl'),'-D',str(data),'stop','-m','immediate','-w')
    run(str(PG/'pg_ctl'),'-D',str(data),'-l',str(ROOT/'.local/postgres/server.log'),'start','-w')
    run('target/debug/examples/raw_recovery','verify')

if __name__=='__main__':main()
