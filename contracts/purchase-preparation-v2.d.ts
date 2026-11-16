/** STAGED CANDIDATE ONLY. Not registered by the running 9e30e9 read profile.
 * Frozen purchase-draft-v1.d.ts is unchanged. No response grants wallet/send authorization. */
import type { Decimal, Hex32, WalletBase58 } from "./frontend-v1";
import type { DeploymentRef, TierOffer, PurchaseStatus } from "./purchase-draft-v1";

export interface PreparationVersion {
  api_version: "1"; preparation_version: "2";
  format: "setl8-purchase-preparation-v2";
  evidence_purpose: "unadmitted_rpc" | "synthetic_test";
}
export interface PreparationGate {
  capability: "candidate_only";
  wallet_action_authorized: false;
  transaction_submission: "absent";
  next_action: "await_code_flow_review_and_separate_user_authorization";
}
export type PreparationState = "acquiring" | "ready" | "unavailable" | "blocked";
export interface PreparationEvidence {
  evidence_ref: Hex32; wallet: WalletBase58;
  operators: ["solana_public_devnet", "onfinality_public_devnet"];
  context_slots: [Decimal, Decimal]; received_unix_ns: [Decimal, Decimal];
  oldest_received_unix_ns: Decimal; expires_unix_ns: Decimal;
  timestamp_basis: "server_receive_time";
  commitment: "finalized";
  request_response_manifest_sha256: Hex32;
  sdk_source_archive_sha256: Hex32; sdk_descriptor_sha256: Hex32;
  exact_bank_pin: false; infrastructure_independence: "not_established";
}
export interface PreparationJob extends PreparationVersion {
  job_id: Hex32; request_id: Hex32; wallet: WalletBase58;
  operation: "context" | "quote" | "attempt";
  state: PreparationState; reasons: string[];
  resource_id: Hex32 | null; poll_after_ms: Decimal;
  action_gate: PreparationGate;
}
export interface ContextRequest { request_id: Hex32; mint: "usdc" }
export interface PreparationContext extends PreparationVersion {
  context_id: Hex32; wallet: WalletBase58; deployment: DeploymentRef;
  state: PreparationState; reasons: string[];
  /** Only USDC, at most ten real decoded tiers here; hard bound20 offers. No USDT fallback. */
  offers: TierOffer[];
  next_challenge_id: Decimal | null;
  expected_account: Hex32 | null; expected_account_address: WalletBase58 | null;
  evidence: PreparationEvidence | null;
  action_gate: PreparationGate;
}
export interface PreparationQuoteRequest {
  request_id: Hex32; context_id: Hex32; tier_index: Decimal;
  priority_fee_micro_lamports: Decimal | null;
}
export interface BoundBlockContext {
  selected_operator: "solana_public_devnet";
  blockhash: WalletBase58; last_valid_block_height: Decimal;
  selected_context_slot: Decimal;
  /** The selected hash is checked, rather than requiring providers' latest hashes to match. */
  corroborating_validity: { operator: "onfinality_public_devnet"; context_slot: Decimal; valid: true };
  block_heights: [Decimal, Decimal]; exact_bank_pin: false;
}
export interface PreparationCosts {
  /** getFeeForMessage for this exact message; includes any configured priority fee. */
  fee_for_exact_message_lamports_total: Decimal;
  fee_message_sha256: Hex32; fee_includes_priority: true;
  rent_lamports_total: Decimal;
  rent_accounts: Array<{ role: "wallet_profile" | "next_account" | "next_vault_record";
    address: WalletBase58; data_size_bytes: Decimal; creation_required: boolean;
    rent_lamports: Decimal; rpc_context_slot: null }>;
  payer_balance_lamports: Decimal;
  token_balance_atoms: Decimal;
  balances_cover_estimated_costs: boolean;
  rent_basis: "corroborated_size_specific_rpc_estimate";
  reservation: false;
}
export interface UnsignedSimulation {
  state: "passed" | "failed" | "unavailable" | "not_requested";
  exact_message_sha256: Hex32;
  context_slots: [Decimal, Decimal] | null;
  sig_verify: false; replace_recent_blockhash: false;
  broadcasts: false; is_execution_or_payment_proof: false;
  reasons: string[];
}
export interface PreparationQuote extends PreparationVersion {
  quote_id: Hex32; context_id: Hex32; request_id: Hex32;
  wallet: WalletBase58; deployment: DeploymentRef;
  state: PreparationState; reasons: string[];
  offer: TierOffer | null;
  created_unix_ns: Decimal; expires_unix_ns: Decimal;
  values_sha256: Hex32 | null;
  next_challenge_id: Decimal | null;
  expected_account: Hex32 | null; expected_account_address: WalletBase58 | null;
  block_context: BoundBlockContext | null;
  transaction: {
    format: "legacy"; unsigned_message_base64: string; message_sha256: Hex32;
    unsigned_transaction_base64: string; required_signers: [WalletBase58];
    compute_unit_limit: "400000"; priority_fee_micro_lamports: Decimal | null;
    browser_key_order: "may_differ_but_exact_browser_message_requires_server_revalidation";
  } | null;
  costs: PreparationCosts | null; simulation: UnsignedSimulation | null;
  evidence: PreparationEvidence | null;
  guarantees: { on_chain_debit_cap: false; on_chain_quote_expiry: false;
    reserves_funds_or_counter: false; simulation_is_execution_proof: false };
  action_gate: PreparationGate;
}
export interface PreparationAttemptRequest {
  request_id: Hex32; quote_id: Hex32;
  reviewed_values_sha256: Hex32;
  /** Exact browser-generated UNSIGNED legacy MESSAGE, not signed transaction or a claimed hash. */
  message_base64: string;
  /** No caller-supplied height, blockhash, amount, wallet or expected account is accepted. */
}
export interface PreparationAttempt extends PreparationVersion {
  attempt_id: Hex32; quote_id: Hex32; request_id: Hex32;
  wallet: WalletBase58; expected_account: Hex32; expected_account_address: WalletBase58;
  exact_message_base64: string; exact_message_sha256: Hex32;
  recent_blockhash: WalletBase58; last_valid_block_height: Decimal;
  reviewed_values_sha256: Hex32;
  created_unix_ns: Decimal; context_valid_until_unix_ns: Decimal;
  durability: { committed: true; append_only: true; commit_revision: Decimal };
  /** Maps to the existing V1 tracking/reporting ID after durable commit. */
  v1_purchase_id: Hex32;
  submission: "not_observed";
  recovery: { action: "reconcile_before_repayment"; unreported_signature_known: false };
  purchase_status: PurchaseStatus;
  action_gate: PreparationGate;
}
/** POST starts at most one durable idempotent job:202 while acquiring.
 * GET of completed resources is200; an atomically acknowledged attempt is201 (200 on exact retry).
 * Unknown outcome, clock/expiry or changed values/counter blocks; it never authorizes repayment. */
export interface PreparationV2Routes {
  "POST /v2/purchase-contexts": { request: ContextRequest; response: PreparationJob };
  "GET /v2/purchase-contexts/{context_id}": { response: PreparationContext };
  "POST /v2/purchase-quotes": { request: PreparationQuoteRequest; response: PreparationJob };
  "GET /v2/purchase-quotes/{quote_id}": { response: PreparationQuote };
  "POST /v2/purchase-attempts": { request: PreparationAttemptRequest; response: PreparationJob | PreparationAttempt };
  "GET /v2/purchase-attempts/{attempt_id}": { response: PreparationAttempt };
  "GET /v2/purchase-jobs/{job_id}": { response: PreparationJob };
}
