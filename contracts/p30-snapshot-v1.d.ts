/** Backend-owned OFFLINE adapter. Not a gateway route, admission certificate or SDK wire codec. */
import type { Decimal, Hex32, WalletBase58 } from "./frontend-v1";
export type SnapshotRole = "sector_config" | "ruleset" | "registry" | "vault_state" |
  "wallet_profile" | "mint" | "trader_token" | "pool_token" | "vault_platform_token" | "fee_token" | "next_account";
export interface SuppliedAccountSnapshot {
  role: SnapshotRole; address: WalletBase58; owner: WalletBase58 | null;
  data_base64: string | null; executable: boolean;
}
export interface SuppliedProviderSnapshot {
  /** Public operator label only; no URL/credentials. Distinct labels do not prove independence. */
  label: string; genesis_hash: WalletBase58; commitment: "finalized";
  context_slot: Decimal; received_unix_ns: Decimal; raw_response_sha256: Hex32;
  accounts: SuppliedAccountSnapshot[];
}
export interface P30SnapshotRequest {
  schema_version: "1"; evidence_purpose: "synthetic_test" | "unadmitted_rpc";
  /** Exact reviewed SDK public descriptor tuple; validated by p30_devnet::Context. */
  descriptor: Record<string, string>; wallet: WalletBase58; mint: "usdc" | "usdt";
  tier_index: Decimal; minimum_context_slot: Decimal;
  providers: [SuppliedProviderSnapshot, SuppliedProviderSnapshot];
}
export interface P30TierCandidate {
  tier_index: Decimal; account_size_micro_usd: Decimal; tier_price_atoms: Decimal;
  purchase_fee_bps: Decimal; purchase_fee_atoms: Decimal; total_token_debit_atoms: Decimal;
}
export interface P30SnapshotCandidate {
  format: "setl8-p30-snapshot-candidate-v1"; schema_version: "1";
  evidence_purpose: "synthetic_test" | "unadmitted_rpc";
  sdk_version: "0.1.0-dev.5"; sdk_profile: "p30-devnet-2026-10-31-v1";
  source_archive_sha256: Hex32; candidate_manifest_sha256: Hex32; descriptor_sha256: Hex32;
  catalogue_price_basis: "supplied_decoded_account_snapshots";
  authoritative_quote: false; serving_capability: "disabled"; gates: string[];
  provenance: Array<{label: string; context_slot: Decimal; received_unix_ns: Decimal;
    claimed_raw_response_sha256: Hex32; snapshot_set_sha256: Hex32}>;
  account_evidence: Array<{role: SnapshotRole; address: WalletBase58; owner: WalletBase58 | null; data_sha256: Hex32 | null; presence: "present" | "absent"}>;
  wallet: WalletBase58; wallet_profile_state: "absent_at_supplied_snapshot" | "present_at_supplied_snapshot";
  next_challenge_id: Decimal; active_count: Decimal; expected_account_address: WalletBase58;
  mint_address: WalletBase58; mint_decimals: "6"; offers: P30TierCandidate[];
  quote_candidate: P30TierCandidate; source_token_balance_atoms: Decimal;
  source_balance_covers_candidate: boolean; reservation: false;
  actual_charge: null; verified_ownership: false;
  sol_costs: {network_fee_lamports: null; priority_fee_lamports: null; account_rent_lamports: null};
}
export interface P30OwnedPairCandidate {
  account_address: WalletBase58; trader: WalletBase58; challenge_id: Decimal;
  /** TradingAccount layout has no tier index; obtain from authenticated origin/ruleset later. */
  tier_index: null; account_size_micro_usd: Decimal; phase: Decimal;
  status_code: Decimal; ruleset_version: Decimal; verified_ownership: false;
  basis: "supplied_unadmitted_account_pair"; terminal_admission: false;
}
