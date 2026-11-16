/** Offline historical origin evidence only. No gateway route or payment/ownership verdict. */
import type { Decimal, Hex32, WalletBase58 } from "./frontend-v1";
export interface P30HistoricalOriginObservation {
  format: "setl8-p30-historical-origin-observation-v1";
  evidence_purpose: "chain_observation" | "synthetic_test";
  transaction_signature: string;
  transaction_slot: Decimal;
  open_instruction_index: Decimal;
  compute_unit_limit: "400000" | null;
  priority_fee_micro_lamports: Decimal | null;
  message_sha256: Hex32;
  wire_transaction_sha256: Hex32;
  wire_transaction_size: Decimal;
  transaction_signatures_verified: true;
  execution_finality_basis: "two_named_operator_finalized_rpc_reports" | "synthetic_fixture";
  metadata_cryptographic_proof: false;
  raw_capture_binding: "offline_driver_manifest_validation_required";
  operator_infrastructure_independence: "not_established";
  opened_cpi_correlated: true;
  account: WalletBase58;
  wallet: WalletBase58;
  challenge_id: Decimal;
  tier_index: Decimal;
  account_size_micro_usd: Decimal;
  opened_time_unix_s: Decimal;
  /** Canonical journal genesis for the account, distinct from the network genesis. */
  journal_genesis_hash_hex: Hex32;
  network_genesis_hash: WalletBase58;
  token_mint: WalletBase58;
  token_decimals: "6";
  reported_token_debit_atoms: Decimal;
  reported_fee_atoms: Decimal;
  reported_pool_credit_atoms: Decimal;
  reported_platform_credit_atoms: Decimal;
  origin_observed: true;
  current_owned_account_verified: false;
  ownership_sql_written: false;
  quote_match: "not_attempted_historical_origin_only";
  payment_match: null;
  serving_capability: "disabled";
  evaluator_registration: false;
  lifecycle_application: false;
  /** signature:account:event-index; future durable delivery must enforce uniqueness. */
  deduplication_key: string;
  source_evidence: Array<{
    label: "solana_public_devnet" | "onfinality_public_devnet";
    raw_transaction_sha256: Hex32;
    raw_status_sha256: Hex32;
    raw_program_capture_sha256: Hex32;
    program_context_slot: Decimal;
  }>;
}
