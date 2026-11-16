/** One finite synthetic-only backend HTTP/CLI journey. No listener, real key or chain RPC. */
import { generateKeyPairSync, sign, createHash } from 'node:crypto';
import { readFile, writeFile, mkdir } from 'node:fs/promises';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { stripTypeScriptTypes } from 'node:module';
import { pathToFileURL, fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
const exec=promisify(execFile), ROOT=fileURLToPath(new URL('../',import.meta.url)).replace(/\/$/,''),
  API='http://127.0.0.1:8790', ORIGIN='http://127.0.0.1:5173',
  SHA='53a3c64e017e41e593a19a487b4f91f6ee080e688730b47586fffface7836f8b';
const directory=process.argv[2];
assert(directory?.startsWith(ROOT+'/.local/b1-runtime/'),'dedicated evidence directory required');
const hash=b=>createHash('sha256').update(b).digest('hex');
const record={purpose:'synthetic_test',real_funds:false,deployed_account:false,provider_calls:0,gateway_restarted:false,checks:[],responses:{},operator:[]};
let cookie=null, csrf=null, fixture=null, failure=null, operations=0;
const output=async()=>writeFile(directory+'/journey.json',JSON.stringify(record,null,2)+'\n');
function base58(b){const alphabet='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';let n=BigInt('0x'+b.toString('hex')),s='';while(n){s=alphabet[Number(n%58n)]+s;n/=58n;}let zeros=0;while(zeros<b.length&&b[zeros]===0)zeros++;return '1'.repeat(zeros)+s;}
async function cli(name,args=[]){
  assert(['init','advance','tick','drain','work','recover'].includes(name));assert(++operations<=14);
  const {stdout,stderr}=await exec('python3',[ROOT+'/tools/prototype.py',name,...args],{cwd:ROOT,timeout:110000,maxBuffer:1048576});
  await writeFile(`${directory}/operator-${operations}-${name}.json`,stdout);
  if(stderr)await writeFile(`${directory}/operator-${operations}-${name}.stderr`,stderr);
  const value=JSON.parse(stdout);record.operator.push({command:name,public_args:args,evidence:`operator-${operations}-${name}.json`});return value;
}
async function call(method,path,body,expected=200,options={}){
  const headers={origin:options.origin??ORIGIN};if(cookie&&!options.anonymous)headers.cookie=cookie;
  if(csrf&&!options.noCsrf)headers['x-setl8-csrf']=csrf;
  if(body!==undefined)headers['content-type']='application/json';
  const response=await fetch((options.api??API)+path,{method,headers,body:body===undefined?undefined:JSON.stringify(body),signal:AbortSignal.timeout(5000)});
  const value=await response.json();assert.equal(response.status,expected,`${method} ${path} expected${expected}`);return {response,value};
}
try {
  await mkdir(directory+'/codec',{recursive:true});
  const status=JSON.parse((await exec('python3',[ROOT+'/tools/prototype.py','status'],{cwd:ROOT,timeout:10000})).stdout);
  assert.equal(status.gateway.sha256,SHA);assert.equal(status.config.browser_origin,ORIGIN);assert(status.postgres.pid>0);
  assert.equal(hash(await readFile(ROOT+'/.local/prototype/bin/setl8-gateway')),SHA);
  const health=await call('GET','/healthz');assert.deepEqual(health.value,{status:'alive'});
  record.handles={gateway:status.gateway,postgres:status.postgres,config:status.config};
  const pin=JSON.parse(await readFile(ROOT+'/interfaces/sdk-pin.json'));
  const sdkRoot=ROOT+'/.deps/setl8-sdk-0.1.0-dev.4/';record.sdk={version:'0.1.0-dev.4',profile:'setl8-sdk-dev-v1',codec_sha256:{}};
  for(const name of ['order','generated']){
    const path=`packages/typescript/src/${name}.ts`,source=await readFile(sdkRoot+path);
    assert.equal(hash(source),pin.files[path]);record.sdk.codec_sha256[path]=hash(source);
    await writeFile(`${directory}/codec/${name}.mjs`,stripTypeScriptTypes(source.toString(),{mode:'transform'}).replace('"./generated.js"','"./generated.mjs"'));
  }
  const sdk=await import(pathToFileURL(directory+'/codec/order.mjs'));
  const {publicKey,privateKey}=generateKeyPairSync('ed25519');
  const raw=publicKey.export({format:'der',type:'spki'}).subarray(-32),wallet=base58(raw);
  fixture=await cli('init',['--trader',wallet]);assert.equal(fixture.purpose,'synthetic_test');assert.equal(fixture.deployed_account,false);
  record.fixture=fixture;const account=fixture.account,path=`/v1/accounts/${account}/intents`;
  const challenge=await call('POST','/v1/auth/challenge',{wallet});
  assert.equal(challenge.value.audience,API);assert.equal(challenge.value.browser_origin,ORIGIN);
  cookie=challenge.response.headers.getSetCookie().find(x=>x.startsWith('setl8_prototype_login=')).split(';')[0];
  const login=await call('POST','/v1/auth/login',{wallet,challenge_id:challenge.value.challenge_id,message:challenge.value.message,signature_hex:sign(null,Buffer.from(challenge.value.message),privateKey).toString('hex')});
  cookie=login.response.headers.getSetCookie().find(x=>x.startsWith('setl8_prototype_session=')).split(';')[0];csrf=login.value.csrf_token;
  assert(csrf);record.checks.push('disposable in-memory synthetic wallet login; dedicated cookie and session');
  await call('GET',`/v1/accounts/${account}`,undefined,401,{anonymous:true});
  await call('GET',`/v1/accounts/${account}`,undefined,403,{origin:'http://127.0.0.1:5174'});
  await call('GET','/v1/auth/session',undefined,401,{api:'http://127.0.0.1:8788'});
  await call('GET','/v1/auth/session',undefined,401,{api:'http://127.0.0.1:8791',origin:'http://127.0.0.1:5174'});
  record.checks.push('unauthenticated401; wrong frontend Origin403; prototype cookie cannot authenticate source or P30 profile');
  const make=(nonce,kind,t,qty)=>{const fields={kind,market:0,side:0,qty,priceE12:0n,slE12:0n,tpE12:0n,targetNonce:0,clientTime:BigInt(t)},order=sdk.encodeOrder(fields),message=sdk.signingMessage(Buffer.from(account,'hex'),nonce,order);assert.equal(order.length,48);assert.equal(message.length,93);return {body:{nonce,order:Buffer.from(order).toString('hex'),signature:sign(null,message,privateKey).toString('hex')},public:{nonce,order_hex:Buffer.from(order).toString('hex'),message_sha256:hash(message),profile:'setl8-sdk-dev-v1',sdk_version:'0.1.0-dev.4'}};};
  await cli('advance',[account,'1791813600','60000']);
  const open=make(1,sdk.IntentKind.Market,1791813600,1000000n);
  await call('POST',path,open.body,403,{noCsrf:true});
  const receipt=(await call('POST',path,open.body)).value;assert.equal(receipt.duplicate,false);
  const received=(await call('GET',path+'/1')).value;assert.equal(received.state,'received');
  const retry=(await call('POST',path,open.body)).value;assert.equal(retry.duplicate,true);assert.equal(retry.input_seq,receipt.input_seq);
  const conflict=(await call('POST',path,make(1,sdk.IntentKind.Close,1791813600,0n).body,409)).value;assert.equal(conflict.error.code,'nonce_conflict');
  record.responses.received={receipt,received,retry,conflict};record.orders=[open.public];record.checks.push('sample staged; durable Market received before evaluation; exact retry same input; valid conflicting payload same nonce409; CSRF enforced');
  await cli('tick',[account,'1791813601']);await cli('drain',[account,'b1-open-'+account.slice(0,12)]);const opened=await cli('work',[account]);
  assert.equal(opened.positions.length,1);assert.equal(String(opened.positions[0].qty),'1000000');
  const openView=(await call('GET',`/v1/accounts/${account}`)).value,openStatus=(await call('GET',path+'/1')).value,openPositions=(await call('GET',`/v1/accounts/${account}/positions`)).value;
  assert.equal(openStatus.state,'executed');assert.equal(openPositions.rows.length,1);assert.equal(openStatus.complete_outcomes_available,false);
  record.responses.opened={view:openView,status:openStatus,positions:openPositions};record.checks.push('actual historical canonical evaluator creates one persisted BTC position, authenticated HTTP confirms it');await output();
  await cli('advance',[account,'1791813610','60100']);const close=make(2,sdk.IntentKind.Close,1791813610,0n);record.orders.push(close.public);
  record.responses.close_receipt=(await call('POST',path,close.body)).value;
  await cli('tick',[account,'1791813611']);await cli('drain',[account,'b1-close-'+account.slice(0,12)]);const closed=await cli('work',[account]);assert.deepEqual(closed.positions,[]);
  const closeView=(await call('GET',`/v1/accounts/${account}`)).value,closeStatus=(await call('GET',path+'/2')).value,closePositions=(await call('GET',`/v1/accounts/${account}/positions`)).value,journals=(await call('GET',`/v1/accounts/${account}/journals`)).value;
  assert.equal(closeStatus.state,'executed');assert.deepEqual(closePositions.rows,[]);assert.equal(closeStatus.complete_outcomes_available,false);
  assert.equal(closeView.features.live_market_admission,false);assert.equal(closeView.features.lifecycle_application,'operator_only');
  const recovered=await cli('recover',[account]);assert.deepEqual(recovered,closed);
  const retryAfter=(await call('POST',path,open.body)).value;assert.equal(retryAfter.input_seq,receipt.input_seq);assert.equal(retryAfter.duplicate,true);
  record.responses.closed={view:closeView,status:closeStatus,positions:closePositions,journals,retry_after_close:retryAfter};
  assert.equal(journals.rows.length,2);
  record.checks.push('whole-position Close qty0, positions empty, two persisted journal batches; fresh worker recovery equals state; old exact retry still duplicates without gateway restart');
  record.passed=true;
} catch(e) {failure=e;record.passed=false;record.failure={type:e.name,message:String(e.message).slice(0,400)};}
finally {
  if(cookie&&csrf){try{await call('POST','/v1/auth/logout',{});await call('GET','/v1/auth/session',undefined,401);record.disposable_session_revoked=true;}catch{record.disposable_session_revoked=false;}}
  record.private_key_persisted=false;await output();console.log(JSON.stringify({passed:record.passed,account:fixture?.account,evidence:directory+'/journey.json',session_revoked:record.disposable_session_revoked}));
}
if(failure)process.exitCode=1;
