#!/usr/bin/env python3
"""Offline archived readiness through our exact sealed SDK adapter, no acquisition/admission."""
from pathlib import Path
import json,hashlib,base64,subprocess
ROOT=Path(__file__).resolve().parents[1]
def sha(b):return hashlib.sha256(b).hexdigest()
p=ROOT/'fixtures/devnet-readiness/256634fd9fafaa6bb84b663d485fa901f475d1742e714234a1cac20ef41c93b1/result.json';assert sha(p.read_bytes())==p.parent.name
v=json.loads(p.read_text());build=json.loads((ROOT/'.local/devnet-bridge/adapter-build.json').read_text());exe=ROOT/build['binary'];assert sha(exe.read_bytes())==build['binary_sha256'];out={}
for operator in ['solana','onfinality']:
 source=v['providers'][operator];values=source['snapshot']['value'];names=['market','ruleset','config'];keys=['btc_market','ruleset','sector_config'];records={}
 for i,(name,key)in enumerate(zip(names,keys)):
  row=values[i];assert row['executable'] is False and row['data'][1]=='base64';b=base64.b64decode(row['data'][0],validate=True);records[name]={'address':v['keys'][key],'owner':row['owner'],'data_hex':b.hex()}
 request={'format':'setl8-p30-actions-adapter-v1','operation':'read_configuration','trader':'7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF','challenge_id':'0','size_micro':'2500000000','records':records}
 result=subprocess.run([str(exe)],input=json.dumps(request).encode(),stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True);decoded=json.loads(result.stdout);assert decoded['action_authority']=='none' and decoded['evidence_authentication']=='consumer_required'
 market=decoded['rules']['markets'][0];assert market['qty_step']=='200' and market['qty_min']=='200' and market['max_notional_micro']=='1000000000000' and market['source']==2 and market['class']==6 and market['status']==1 and market['sessions']==[[0,10080]] and market['max_age_secs']==15
 out[operator]={'archived_slot':str(source['snapshot']['context']['slot']),'decoded':decoded}
assert out['solana']['decoded']==out['onfinality']['decoded']
record={'classification':'offline_archived_readiness_not_execution_GO','input_sha256':p.parent.name,'adapter_binary_sha256':build['binary_sha256'],'results':out,'RPC_calls':0,'admission':False}
d=ROOT/'.local/devnet-bridge';(d/'readiness-check.json').write_text(json.dumps(record,indent=2,sort_keys=True)+'\n');print(json.dumps({'both_archived_readers_agree':True,'RPC_calls':0,'result_sha256':sha((d/'readiness-check.json').read_bytes())}))
