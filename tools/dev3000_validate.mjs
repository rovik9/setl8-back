/** One disposable in-memory Ed25519 LOGIN wallet; real localhost HTTP+owned-profile persistence. */
import {generateKeyPairSync,sign,createHash}from'node:crypto';
import{readFile,writeFile,mkdir}from'node:fs/promises';
import{execFile}from'node:child_process';import{promisify}from'node:util';import assert from'node:assert/strict';
const exec=promisify(execFile),ROOT='/Users/rovik/Documents/setl8-back',API='http://localhost:8792',ORIGIN='http://localhost:3000',OWNER='backend-dev3000-activation';
const directory=ROOT+'/.local/dev3000/validation-'+Date.now();await mkdir(directory);
const e={checks:[],http:[],provider_calls:0,transaction_signatures:0,owner_wallet_used:false,private_key_persisted:false},hash=b=>createHash('sha256').update(b).digest('hex');let cookie,csrf,loginCookie;
function base58(b){let n=BigInt('0x'+b.toString('hex')),s='',alphabet='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';while(n){s=alphabet[Number(n%58n)]+s;n/=58n;}let i=0;while(b[i]===0)i++;return'1'.repeat(i)+s;}
async function cli(command,owner){const{stdout}=await exec('python3',[ROOT+'/tools/dev3000.py',command,...(owner?['--owner',owner]:[])],{cwd:ROOT,timeout:30000,maxBuffer:1048576});const v=JSON.parse(stdout);await writeFile(directory+`/${command}-${owner??'none'}-${Date.now()}.json`,JSON.stringify(v,null,2));return v;}
async function request(method,path,body,expected=200,overrides={}){
 const headers={origin:ORIGIN,...(cookie?{cookie}:{}),...(csrf?{'x-setl8-csrf':csrf}:{}),...(body!==undefined?{'content-type':'application/json'}:{}),...(overrides.headers??{})};for(const k of overrides.omit??[])delete headers[k];
 const r=await fetch((overrides.api??API)+path,{method,headers,body:body===undefined?undefined:JSON.stringify(body),signal:AbortSignal.timeout(7000)});const text=await r.text(),v=text?JSON.parse(text):null;e.http.push({method,path,status:r.status,expected});assert.equal(r.status,expected,method+' '+path);return{r,v};
}
async function database(){const q="BEGIN READ ONLY; SELECT json_build_object('feed',(SELECT feed_id FROM read_revision_clock),'revision',(SELECT revision FROM read_revision_clock),'purchase_lineage',(SELECT lineage FROM purchase_clock),'accounts',(SELECT count(*) FROM accounts),'inputs',(SELECT count(*) FROM ordered_inputs),'market_samples',(SELECT count(*) FROM market_samples),'schema',(SELECT max(version) FROM _sqlx_migrations)); COMMIT;";const{stdout}=await exec('/opt/homebrew/opt/postgresql@15/bin/psql',['postgresql://127.0.0.1:55456/setl8_back_dev3000','-X','-qAt','-v','ON_ERROR_STOP=1','-c',q],{timeout:5000});return JSON.parse(stdout);}
let failure;
try{
 e.before=await cli('status');assert(e.before.ready);e.database_before=await database();assert.equal(e.database_before.accounts,0);assert.equal(e.database_before.inputs,0);assert.equal(e.database_before.market_samples,0);
 const ready=await request('GET','/dev3000/ready');assert(ready.v.database_ready);assert.equal(ready.v.accounts_seeded,false);
 await request('GET','/healthz',undefined,403,{api:'http://127.0.0.1:8792'});
 await request('GET','/healthz',undefined,403,{api:'http://127.0.0.1:8792',headers:{'x-forwarded-host':'localhost:8792'}});
 for(const origin of['http://127.0.0.1:3000','http://localhost:5173','http://example.com:3000'])await request('GET','/healthz',undefined,403,{headers:{origin}});
 const pre=await request('OPTIONS','/v1/auth/login',undefined,204,{headers:{'access-control-request-method':'POST','access-control-request-headers':'content-type,x-setl8-csrf'}});
 assert.equal(pre.r.headers.get('access-control-allow-origin'),ORIGIN);assert.equal(pre.r.headers.get('access-control-allow-credentials'),'true');
 await request('GET','/v1/auth/session',undefined,401);
 e.checks.push('DB+API readiness; strict localhost Host/Origin, no forwarded host inference; credentialed exact-origin preflight');
 const{publicKey,privateKey}=generateKeyPairSync('ed25519'),wallet=base58(publicKey.export({format:'der',type:'spki'}).subarray(-32));e.wallet=wallet;
 const c=await request('POST','/v1/auth/challenge',{wallet});assert.equal(c.v.audience,API);assert.equal(c.v.browser_origin,ORIGIN);assert.equal(Number(c.v.expires_unix_s)-Number(c.v.issued_unix_s),120);
 const setLogin=c.r.headers.getSetCookie().find(x=>x.startsWith('setl8_dev3000_login='));for(const s of['HttpOnly','SameSite=Strict','Path=/','Max-Age=120'])assert(setLogin.includes(s));loginCookie=setLogin.split(';')[0];
 assert.equal(c.r.headers.get('access-control-allow-origin'),ORIGIN);assert.equal(c.r.headers.get('access-control-allow-credentials'),'true');
 const loginBody={wallet,challenge_id:c.v.challenge_id,message:c.v.message,signature_hex:sign(null,Buffer.from(c.v.message,'utf8'),privateKey).toString('hex')};
 const login=await request('POST','/v1/auth/login',loginBody,200,{headers:{cookie:loginCookie}});
 const setSession=login.r.headers.getSetCookie().find(x=>x.startsWith('setl8_dev3000_session='));for(const s of['HttpOnly','SameSite=Strict','Path=/','Max-Age=3600'])assert(setSession.includes(s));cookie=setSession.split(';')[0];csrf=login.v.csrf_token;assert(csrf);e.cookie_attributes={login:'setl8_dev3000_login; HttpOnly; SameSite=Strict; Path=/; Max-Age=120',session:'setl8_dev3000_session; HttpOnly; SameSite=Strict; Path=/; Max-Age=3600'};e.login_message_sha256=hash(c.v.message);
 const session=await request('GET','/v1/auth/session');assert.equal(session.v.wallet,wallet);
 await request('POST','/v1/auth/login',loginBody,401,{headers:{cookie:loginCookie}});
 await request('GET','/v1/auth/session',undefined,401,{headers:{cookie:cookie.replace('setl8_dev3000_session=','setl8_local_session=')}});
 await request('GET','/v1/auth/session',undefined,401,{api:'http://127.0.0.1:8788',headers:{origin:'http://127.0.0.1:5173',cookie:cookie.replace('setl8_dev3000_session=','setl8_local_session=')}});
 const accounts=await request('GET','/v1/accounts');assert.deepEqual(accounts.v.rows,[]);
 const markets=await request('GET','/v1/markets');e.market_catalog=markets.v;
 const recordings=await request('GET','/v1/market-recordings');assert.deepEqual(recordings.v.rows,[]);
 const status=await request('GET','/v1/status');assert.equal(status.v.live_admission,'disabled');assert.equal(status.v.lifecycle_application,'operator_only');
 await request('GET','/readyz',undefined,403);
 await request('GET','/v1/purchase-catalog?deployment_id=p30-devnet-rehearsal-v1',undefined,503);
 await request('POST','/v2/purchase-contexts',{request_id:'01'.repeat(32),mint:'usdc'},503);
 await request('POST','/v1/auth/logout',{},403,{omit:['x-setl8-csrf']});await request('POST','/v1/auth/logout',{},403,{headers:{'x-setl8-csrf':'00'.repeat(32)}});
 e.checks.push('actual exact-message signature LOGIN, single-use challenge, isolated cookie/audience, owner-bound empty real API reads, CSRF, disabled purchase/runtime gates');
 const borrowed=await cli('start','disposable-borrower');assert.equal(borrowed.ownership.gateway,'borrowed');assert.equal(borrowed.ownership.postgres,'borrowed');
 const untouched=await cli('stop','disposable-borrower');assert(untouched.ready);assert.equal(untouched.gateway.pid,e.before.gateway.pid);
 const stopped=await cli('stop',OWNER);assert.equal(stopped.ready,false);assert.equal(stopped.gateway,null);assert.equal(stopped.postgres,null);
 const restarted=await cli('start',OWNER);assert(restarted.ready);assert.equal(restarted.gateway.sha256,e.before.gateway.sha256);
 e.database_after_restart=await database();assert.deepEqual(e.database_after_restart,e.database_before);const recovered=await request('GET','/v1/auth/session');assert.equal(recovered.v.wallet,wallet);e.after_restart=restarted;
 e.checks.push('borrower start/stop leaves owned services; graceful new-profile stop/start preserves same build/database and existing authenticated session');
 await request('POST','/v1/auth/logout',{});await request('GET','/v1/auth/session',undefined,401);e.session_revoked=true;cookie=null;csrf=null;
 e.final_ready=await cli('status');assert(e.final_ready.ready);e.final=await cli('stop',OWNER);assert.equal(e.final.ready,false);assert.equal(e.final.gateway,null);assert.equal(e.final.postgres,null);e.stopped_for_frontend_ownership=true;e.passed=true;
}catch(err){e.passed=false;e.error={type:err.name,message:String(err.message).slice(0,500)};failure=err;}
finally{if(cookie&&csrf){try{await request('POST','/v1/auth/logout',{});e.session_revoked=true;}catch{e.session_revoked=false;}}await writeFile(directory+'/evidence.json',JSON.stringify(e,null,2)+'\n');console.log(JSON.stringify({passed:e.passed,evidence:directory+'/evidence.json',session_revoked:e.session_revoked,error:e.error}));}
if(failure)process.exitCode=1;
