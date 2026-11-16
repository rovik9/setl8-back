#!/usr/bin/env python3
"""Verify archived genuine public program captures offline through sealed dev6; never acquire."""
from pathlib import Path
import json,hashlib,subprocess,copy
ROOT=Path(__file__).resolve().parents[1]
def sha(b):return hashlib.sha256(b).hexdigest()
archive=ROOT/'.local/p30-acquisition/run-1793503578075041000'
build=json.loads((ROOT/'.local/devnet-bridge/adapter-build.json').read_text());exe=ROOT/build['binary'];assert sha(exe.read_bytes())==build['binary_sha256'];previous=json.loads((archive/'program-observations.json').read_text());results={}
for operator,stem in [('solana_public_devnet','05-solana_public_devnet-getMultipleAccounts'),('onfinality_public_devnet','06-onfinality_public_devnet-getMultipleAccounts')]:
 meta=json.loads((archive/(stem+'.capture.json')).read_text());body=(archive/(stem+'.response.bin')).read_bytes();assert sha(body)==meta['response_sha256'];response=json.loads(body)['result'];mapping=dict(zip(meta['params'][0],response['value']));records=[]
 for prefix,p in zip(['lev','vault'],previous[operator]['programs']):
  for role,address in [(prefix+'_program',p['program']),(prefix+'_program_data',p['program_data'])]:
   a=mapping[address];assert a['data'][1]=='base64';records.append({'role':role,'address':address,'owner':a['owner'],'data_base64':a['data'][0],'executable':a['executable']})
 request={'format':'setl8-p30-actions-adapter-v1','operation':'verify_programs','accounts':records,'context_slot':str(response['context']['slot'])}
 out=subprocess.run([str(exe)],input=json.dumps(request).encode(),capture_output=True,check=True);value=json.loads(out.stdout);assert value['programs']==previous[operator]['programs'];assert value['action_authority']=='none';results[operator]={'response_sha256':sha(body),'verified':value}
 bad=copy.deepcopy(request);bad['accounts'][0]['owner']='11111111111111111111111111111111';assert subprocess.run([str(exe)],input=json.dumps(bad).encode(),capture_output=True).returncode!=0
 bad=copy.deepcopy(request);bad['accounts'][1]['data_base64']='AA==';assert subprocess.run([str(exe)],input=json.dumps(bad).encode(),capture_output=True).returncode!=0
record={'mode':'offline_archived_program_authentication_not_current_attestation','adapter_binary_sha256':build['binary_sha256'],'new_RPC_calls':0,'results':results,'wrong_owner_and_truncated_programdata_rejected':True};p=ROOT/'.local/devnet-bridge/program-check.json';p.write_text(json.dumps(record,indent=2,sort_keys=True)+'\n');print(json.dumps({'two_operator_archived_programs_match':True,'mutation_rejections':4,'evidence_sha256':sha(p.read_bytes()),'new_RPC_calls':0}))
