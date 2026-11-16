/** Backend LOCAL resolver wire v1 candidate. No HTTP proof upload or authority permission. */
import type {Decimal,Hex32,WalletBase58} from './frontend-v1';
import type {PreparedCompileContext,GenuineOriginEvidence,SourceProofReference} from './devnet-chain-evidence-v1';
export interface SigningWorkRef {
 format:'setl8-devnet-signing-work-ref-v1';run_id:Hex32;stage:'Market'|'Close';
 account:Hex32;work_id:Decimal;attempt_id:Decimal;holder:string;lease_epoch:Decimal;
 message_sha256:Hex32;work_evidence_id:Hex32;work_evidence_sha256:Hex32;
}
export interface TrustedSigningWork {
 format:'setl8-devnet-signing-work-v1';run_id:Hex32;stage:'Market'|'Close';
 run_created_unix_ns:Decimal;run_expires_unix_ns:Decimal;backend_instance:string;
 account:Hex32;account_address:WalletBase58;trader:WalletBase58;
 work_id:Decimal;attempt_id:Decimal;holder:string;lease_epoch:Decimal;fence_id:Hex32;
 lease_valid_until_unix_ns:Decimal;context_expires_unix_ns:Decimal;
 message_hex:string;message_sha256:Hex32;
 canonical_batch_hex:string;canonical_batch_sha256:Hex32;
 start_seq:Decimal;start_journal_hash:Hex32;end_seq:Decimal;end_journal_hash:Hex32;
 work_payload_sha256:Hex32;work_evidence_id:Hex32;work_evidence_sha256:Hex32;
 runtime_fingerprint:Hex32;wallet_signing_message_hex:string;wallet_signature_hex:string;
 wallet_intent_sha256:Hex32;ordered_input_json_utf8_hex:string;ordered_input_sha256:Hex32;
 verifier_evidence_sha256:Hex32;canonical_state_json_utf8_hex:string;canonical_state_sha256:Hex32;
 account_state_bytes_hex:string;account_state_sha256:Hex32;compute_units:Decimal;
 provenance:{source_id:string;operator:'backend';evidence_sha256:Hex32;observed_unix_ns:Decimal};
 source_proof_refs:SourceProofReference[];genuine_origin_evidence:GenuineOriginEvidence;genuine_origin_ref:Hex32;configuration_sha256:Hex32;
 origin_sha256:Hex32;source_profile_sha256:Hex32;database_marker_sha256:Hex32;
 source_policy_sha256:Hex32;prepared_compile_context:PreparedCompileContext;
 chain_profile:{genesis_hash:WalletBase58;lev_program:WalletBase58;vault_program:WalletBase58;
   configured_evaluator:WalletBase58;sdk_profile:string;sdk_artifact_sha256:Hex32;approved_npm_artifact_sha256:Hex32;descriptor_sha256:Hex32;review_sha256:Hex32};
 action:'post_journal';publication_state:'prepared';
}
/** Fixed-local transport, not a generic DB/URL/source selector:
 * `setl8-gateway dev3000 resolve-signing-work`: <=8KiB strict reference JSON stdin,
 * <=64KiB exact trusted JSON stdout or unavailable/nonzero. All added fields originate in
 * immutable backend work-context records; absent record never gets request/default values.
 * Backend checks marked database55456, live account lease, exact prepared attempt/fence,
 * canonical SDK journal rehash, original signed intent and immutable source/config proofs.
 *
 * Adapter maps backend SigningWorkRef -> signer PrepareJournalV1 strictly: run_id/stage,
 * trusted_work_id=work_evidence_id; SignRequest account/work/attempt/holder/epoch/message
 * must equal BOTH local reference and trusted record. No caller approval/context booleans.
 * PrepareJournalV1 remains the external request; this wire is only the trusted local source.
 *
 * Async protocol: resolve -> independent async evidence checks -> fixed-local re-resolve
 * immediately before finite local reservation -> re-resolve immediately before any future
 * authority release (currently disabled). Require full trusted body equality except live
 * lease remaining time; validate expiry at EVERY boundary. A stale read is not a held fence.
 * No claim of atomicity across signer reservation and backend DB; reservation persists on
 * ambiguous/recheck failure and blocks replacements until explicit reconciliation.
 * Unknown signature/submission never unlocks by lease, run or context timeout.
 *
 * Hash basis (SHA256, lower-case hex): message/batch/account_state = decoded raw bytes;
 * wallet_intent = exact SDK 93-byte signing message || exact64-byte Ed25519 signature;
 * ordered_input/canonical_state = persisted original UTF8 bytes supplied above, NOT JSONB
 * reserialization; work_payload = original stored JournalWork serialized UTF8 byte record;
 * verifier_evidence = exact immutable export manifest bytes (and raw files verified through
 * that manifest); runtime_fingerprint = exact accepted interfaces/runtime-pin.json bytes;
 * work_evidence = original stored evidence JSON UTF8 byte record, excluding its own digest;
 * provenance.evidence = work_evidence digest. source_policy = reviewed policy bytes.
 * origin_sha256 = genuine_origin_ref = digest of original trusted origin evidence bytes;
 * source_profile = digest of original reviewed fixed source-profile descriptor bytes;
 * database_marker = SHA256(UTF8("setl8-localhost3000-v1")), no newline.
 * Canonical state is the persisted processing-result view only; never a restore/checkpoint API.
 * fence_id = SHA256(UTF8("setl8-devnet-fence-v1\\0") || account32 || LE64(work_id) ||
 * LE64(attempt_id) || LE64(epoch) || LE32(holder_UTF8_length) || holder_UTF8 || messageSHA32).
 * Every supplied hex buffer is bounded and rehashed. Base58 account must decode to account32.
 * ns->signer ms conversion uses integer floor(ns/1000000), then rejects >MAX_SAFE_INTEGER;
 * expiry is conservatively floored. No Date/float parsing, timestamp rewrite or freshness claim.
 * This v1 candidate remains unavailable until durable producer + reviewed compiler exist.
 */
