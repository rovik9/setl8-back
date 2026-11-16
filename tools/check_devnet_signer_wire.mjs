// Offline test entry point. Imports sealed pure signer validators, never its operational CLI.
import { createHash, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import assert from 'node:assert/strict';
const root = '/Users/rovik/Documents/setl8-sign';
const bridge = root + '/p30-actions/bridge';
const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const manifest = JSON.parse(readFileSync(bridge + '/evidence/source-manifest.json'));
assert.equal(manifest.source_digest, process.argv[2] ?? 'aa44f1e9265bafa0889491a72f058b2e0b9976fb850de3ade9d6559c8c7b144f');
for (const [name, hash] of Object.entries(manifest.source_files)) {
  const path = resolve(root, name);
  assert(path.startsWith(root + '/'));
  assert.equal(sha(readFileSync(path)), hash, name);
}
const chunks = [];
let size = 0;
for await (const chunk of process.stdin) {
  size += chunk.length;
  assert(size <= 65536);
  chunks.push(chunk);
}
const frames = JSON.parse(Buffer.concat(chunks));
assert.deepEqual(frames.map(f => f.reference.stage), ['Market', 'Close']);
const { PROFILE, validateEnvelope } = await import(bridge + '/policy.mjs');
const { backendReference } = await import(bridge + '/backend-map.mjs');
const { createDev6Decoder, sdkAccountBinding, sdkIntentFacts } = await import(bridge + '/dev6-decoder.mjs');
const { semanticHash, semanticWork, verifySemanticGrant, verifyCloseGrantPredecessor } = await import(bridge + '/semantic.mjs');
const { sample, bindings, NOW } = await import(bridge + '/fixture-adapters.mjs');
const decoder = createDev6Decoder();
const fixtureBindings = {...bindings, candidate_sha256: decoder.candidate_sha256};
const fixtures = [];
for (const f of frames) {
  assert.equal(f.classification, 'disposable_canonical_fixture');
const validated = validateEnvelope(f.envelope);
assert.equal(validated.identity, f.identity);
assert.deepEqual(backendReference(f.envelope), f.reference);
const signature = Buffer.from(f.wallet_signature_hex, 'hex');
const wallet = createPublicKey({
  key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), Buffer.from(f.wallet_hex, 'hex')]),
  format: 'der', type: 'spki',
});
assert(verify(null, Buffer.from(f.wallet_message_hex, 'hex'), wallet, signature));
const order = sdkIntentFacts(f.reference.account, f.wallet_message_hex, f.reference.stage);
assert.equal(order.nonce, f.reference.stage === 'Market' ? 1 : 2);
assert.equal(order.qty, f.reference.stage === 'Market' ? '10000' : '0');
assert.deepEqual(f.semantic.intent, order);
assert.deepEqual(f.semantic.account_binding, sdkAccountBinding(f.reference.account, f.snapshot.trading.data));
assert.deepEqual(f.semantic.journal, f.work.journal);
assert.equal(f.semantic.wallet_intent_sha256, sha(Buffer.concat([Buffer.from(f.wallet_message_hex, 'hex'), signature])));
assert.equal(semanticHash(f.semantic), f.semantic_sha256);
let semanticAdmission = 'accepted';
try {
  semanticWork({
    stage: f.reference.stage,
    intent: order,
    journal: f.work.journal,
    canonical_job_sha256: sha(Buffer.from(f.work.journal.raw_batch_hex, 'hex')),
    source_policy_sha256: sha(Buffer.from('disposable source policy')),
  });
} catch (error) {
  semanticAdmission = error.code ?? error.message;
}
const message = f.envelope.sign_request.message_base64;
const observations = [{ sdk_snapshots: f.snapshot }, { sdk_snapshots: f.snapshot }];
const decoded = await decoder.decodePostJournal(message, f.work, observations);
assert.deepEqual(decoded.journal, f.work.journal);
assert.equal(decoded.application_data_hex, f.instruction_data_hex);
const stale = structuredClone(observations);
stale[0].sdk_snapshots.chainTime = '0';
await assert.rejects(() => decoder.decodePostJournal(message, f.work, stale), /WAITING_FOR_FINALIZED_CLOCK/);
const changed = structuredClone(f.work);
changed.journal.end.hash = 'ff'.repeat(32);
await assert.rejects(() => decoder.decodePostJournal(message, changed, observations), /CANONICAL_REHASH_MISMATCH/);
process.stdout.write(JSON.stringify({
  classification: f.classification,
  stage: f.reference.stage,
  nonce: order.nonce,
  qty: order.qty,
  message_sha256: validated.messageHash,
  batch_sha256: sha(Buffer.from(f.work.journal.raw_batch_hex, 'hex')),
  start: decoded.journal.start,
  end: decoded.journal.end,
  signer_identity: validated.identity,
  signer_source_digest: manifest.source_digest,
  malformed_head_and_clock_rejected: true,
  target_nonce: order.target_nonce,
  semantic_admission: semanticAdmission,
  backend_precompile_semantic_sha256: f.semantic_sha256,
  provider_calls: 0,
  signer_cli_calls: 0,
  submissions: 0,
}) + '\n');
assert.equal(semanticAdmission, 'accepted');
  assert.equal(order.target_nonce, 0);
  const fixture = sample(f.reference.stage, f.reference.account);
  fixture.input = f.envelope;
  const r = f.envelope.sign_request;
  const blockhash = '07'.repeat(32);
  Object.assign(fixture.work, {
    trusted_work_id: f.reference.work_evidence_id,
    run_id: f.reference.run_id,
    backend_instance: r.backend_instance,
    work_id: r.work_id,
    attempt_id: r.attempt_id,
    holder: r.holder,
    lease_epoch: r.lease_epoch,
    account: r.account,
    journal: decoded.journal,
    compute_units: f.work.compute_units,
    intent: order,
    account_binding: sdkAccountBinding(r.account, f.snapshot.trading.data),
    account_state_sha256: sha(Buffer.from(f.snapshot.trading.data, 'hex')),
    wallet_intent_sha256: sha(Buffer.concat([Buffer.from(f.wallet_message_hex, 'hex'), signature])),
  });
  fixture.work.provenance.evidence_sha256 = f.reference.work_evidence_sha256;
  fixture.observations = fixture.observations.map(observation => ({
    ...observation,
    sdk_snapshots: f.snapshot,
    head: decoded.journal.start,
    message_sha256: r.message_sha256,
    last_valid_block_height: r.last_valid_block_height,
    valid_blockhash_hex: blockhash,
    blockhash_hex: blockhash,
    account_state_sha256: fixture.work.account_state_sha256,
  }));
  fixtures.push(fixture);
}
const [market, close] = fixtures;
assert.deepEqual(close.work.journal.start, market.work.journal.end);
const { verifyHumanApproval } = await import(bridge + '/custody.mjs');
const human = generateKeyPairSync('ed25519');
const humanPubkey = human.publicKey.export({type: 'spki', format: 'der'}).subarray(-32).toString('hex');
function signedGrant(frame, predecessor) {
  const work = frame.semantic;
  const plan = {
    version: 'p30-stage-journal-semantic-grant-v1', key_alias: 'disposable-fixture',
    evaluator_hex: '11'.repeat(32), candidate_sha256: decoder.candidate_sha256,
    policy_sha256: work.policy_sha256, reference_sha256: PROFILE.reference_sha256,
    run_id: work.run_id, account: work.account, trader: work.account_binding.trader,
    max_market_qty: '10000', run_deadline_ms: work.run_expires_at_ms,
    expires_at_ms: work.stage === 'Market' ? 1400 : 1900,
    approval_evidence_sha256: sha('disposable approval evidence'),
    job: {stage: work.stage, work_id: work.work_id, wallet_intent_sha256: work.wallet_intent_sha256,
      semantic_sha256: frame.semantic_sha256},
    predecessor,
  };
  const bytes = Buffer.from(JSON.stringify(plan) + '\n');
  const message = Buffer.concat([Buffer.from('setl8-p30-stage-grant-approval-v1\0'), Buffer.from(sha(bytes), 'hex')]);
  const signature = Buffer.from(sign(null, message, human.privateKey).toString('hex') + '\n');
  assert.throws(() => verifyHumanApproval(Buffer.concat([bytes, Buffer.from(' ')]), signature, humanPubkey),
    /AUTHORITY_APPROVAL_INVALID/);
  const digest = verifyHumanApproval(bytes, signature, humanPubkey);
  assert.deepEqual(verifySemanticGrant(plan, {work}, plan.expires_at_ms - 1, decoder.candidate_sha256), work);
  assert.throws(() => verifySemanticGrant(plan, {work}, plan.expires_at_ms, decoder.candidate_sha256),
    /SEMANTIC_GRANT_EXPIRED/);
  return {plan, digest};
}
const marketGrant = signedGrant(frames[0], null);
const predecessor = {identity: frames[0].identity, authority_plan_sha256: marketGrant.digest};
const closeGrant = signedGrant(frames[1], predecessor);
assert.throws(() => verifyCloseGrantPredecessor(closeGrant.plan, marketGrant.plan, marketGrant.digest, null),
  /SEMANTIC_GRANT_PREDECESSOR/);
verifyCloseGrantPredecessor(closeGrant.plan, marketGrant.plan, marketGrant.digest, predecessor);
process.stdout.write(JSON.stringify({classification: 'disposable_stage_grant_fixture',
  rust_signer_semantic_parity: true, detached_approval_verified: true, tampered_bytes_rejected: true,
  expired_stage_rejected: true, missing_market_predecessor_rejected: true,
  close_expiry_after_market_expiry: true, evaluator_signatures: 0, submissions: 0}) + '\n');
const directory = realpathSync(mkdtempSync(resolve(tmpdir(), 'setl8-signer-wire-')));
try {
  // Store enforces that its SQLite directory lives beneath its own source root.
  // Copy the exact public modules to a disposable tree so the signer repo stays read-only.
  for (const name of [
    'src/core.mjs', 'src/message.mjs', 'src/store.mjs',
    'p30-actions/preflight.mjs', 'p30-actions/public-reference.json',
    ...['store.mjs','reconcile.mjs','policy.mjs','semantic.mjs','provider-state.mjs',
        'bridge.mjs','reviewed-adapters.json','first-run-policy.json'].map(n => 'p30-actions/bridge/' + n),
  ]) {
    const path = resolve(directory, name);
    mkdirSync(dirname(path), {recursive: true});
    copyFileSync(resolve(root, name), path);
    assert.equal(sha(readFileSync(path)), sha(readFileSync(resolve(root, name))));
  }
  const local = resolve(directory, 'p30-actions/bridge');
  const { JournalStore } = await import(local + '/store.mjs');
  const { createJournalBridge } = await import(local + '/bridge.mjs');
  const { createReceiptReconciler } = await import(local + '/reconcile.mjs');
  const store = new JournalStore(resolve(directory, 'signer'), {create: true});
  try {
    const prepare = fixture => createJournalBridge({
      store, bindings: fixtureBindings, decoder, clock: () => NOW,
      workSource: {
        source_id: fixtureBindings.backend_source_id,
        async withPreparedWork(_reference, callback) {
          return callback(structuredClone(fixture.work), {
            mode: 'fresh-recheck', async revalidate() { return structuredClone(fixture.work); },
          });
        },
      },
      observers: ['solana','onfinality'].map((operator, index) => ({
        operator, source_id: fixtureBindings[operator + '_source_id'],
        async observe() { return structuredClone(fixture.observations[index]); },
      })),
    }).prepare(fixture.input);
    const early = await prepare(close);
    assert.deepEqual(early.reasons, ['PRIOR_JOURNAL_RECONCILIATION_REQUIRED']);
    const opened = await prepare(market);
    assert.equal(opened.status, 'prepared_unsigned', JSON.stringify(opened.reasons));
    assert.equal((await prepare(close)).reasons[0], 'PRIOR_JOURNAL_RECONCILIATION_REQUIRED');
    let simulatedReports = 0;
    const observers = ['solana','onfinality'].map(operator => ({
      operator, source_id: fixtureBindings[operator + '_source_id'],
      async observeFinalized() {
        simulatedReports++;
        return {operator, source_id: fixtureBindings[operator + '_source_id'], commitment: 'finalized',
          account: market.work.account, message_sha256: market.input.sign_request.message_sha256,
          observed_at_ms: NOW, evidence_sha256: sha(Buffer.from('disposable receipt ' + operator)),
          evidence_mode: 'offline-fixture', packet_base64: null, end: market.work.journal.end,
          fee_lamports: '5000', rent_lamports: '0'};
      },
    }));
    const observer = createReceiptReconciler({store, observers, bindings: fixtureBindings, clock: () => NOW});
    assert.equal((await observer.reconcile(opened.identity)).state, 'FINALIZED');
    assert.equal((await observer.reconcile(opened.identity)).duplicate, true);
    assert.equal(simulatedReports, 2);
    const closed = await prepare(close);
    assert.equal(closed.status, 'prepared_unsigned', JSON.stringify(closed.reasons));
    assert.equal(store.verify().transactions_reserved, 2);
    assert.equal(store.verify().real_signatures, 0);
    process.stdout.write(JSON.stringify({classification: 'disposable_signer_reservation_and_finality_fixture',
      exact_market_predecessor: market.work.journal.end, close_blocked_before_market_ack: true,
      close_prepared_after_modeled_ack: true, duplicate_ack_uses_saved_evidence: true,
      simulated_reports: simulatedReports, provider_calls: 0, signer_cli_calls: 0,
      evaluator_signatures: 0, submissions: 0}) + '\n');
  } finally {
    store.close();
  }
} finally {
  rmSync(directory, {recursive: true, force: true});
}
