#!/usr/bin/env python3
"""Offline retained purchase: exact legacy packet/base64/JSON codec parity. No acquisition."""
import base64,copy,hashlib,json,subprocess
from pathlib import Path
import p30_receipt_validate as old
ROOT=Path(__file__).resolve().parents[1]
sha=lambda b:hashlib.sha256(b).hexdigest()
def main():
 build=json.loads((ROOT/'.local/devnet-bridge/adapter-build.json').read_text());exe=ROOT/build['binary']
 if sha(exe.read_bytes())!=build['binary_sha256']:raise RuntimeError('sealed adapter binary mismatch')
 original=old.prepare()
 def call(receipt,ok=True):
  p=subprocess.run([str(exe)],input=json.dumps({'format':'setl8-p30-actions-adapter-v1','operation':'verify_purchase_origin','receipt':receipt}).encode(),capture_output=True,timeout=10)
  if ok and p.returncode:raise RuntimeError(p.stderr.decode())
  if not ok and not p.returncode:raise RuntimeError('mutation unexpectedly accepted')
  return json.loads(p.stdout) if ok else None
 a=call(original)['receipt_observation'];variant=copy.deepcopy(original);wire=bytes.fromhex(a['wire_transaction_hex'])
 variant['expected']['mint']=a['token_mint']
 for source in variant['sources']:source['transaction']['transaction']=[base64.b64encode(wire).decode(),'base64']
 b=call(variant)['receipt_observation']
 if a!=b:raise RuntimeError('JSON and original base64 packet decode disagree')
 for code in ['trailing_packet','changed_signature','wrong_encoding','not_finalized','wrong_mint']:
  bad=copy.deepcopy(variant)
  if code=='trailing_packet':
   for s in bad['sources']:s['transaction']['transaction'][0]=base64.b64encode(wire+b'\0').decode()
  elif code=='changed_signature':
   w=bytearray(wire);w[1]^=1
   for s in bad['sources']:s['transaction']['transaction'][0]=base64.b64encode(w).decode()
  elif code=='wrong_encoding':bad['sources'][0]['transaction']['transaction'][1]='jsonParsed'
  elif code=='not_finalized':bad['sources'][1]['signature_status']['value'][0]['confirmationStatus']='confirmed'
  else:bad['expected']['mint']='11111111111111111111111111111111'
  call(bad,False)
 record={'classification':'offline_retained_historical_purchase_codec_not_current_genesis_GO','binary_sha256':build['binary_sha256'],'historical_input_sha256':sha(json.dumps(original,sort_keys=True,separators=(',',':')).encode()),'original_packet_sha256':sha(wire),'json_base64_same_verified_observation':True,'actual_mint_address_matches_immutable_sdk':True,'mutation_rejections':5,'RPC_calls':0,'authority_calls':0,'admission':False}
 p=ROOT/'.local/devnet-bridge/purchase-codec-check.json';p.write_text(json.dumps(record,indent=2,sort_keys=True)+'\n');print(json.dumps(record))
if __name__=='__main__':main()
