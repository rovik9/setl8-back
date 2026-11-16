//! Frozen public ownership projection. Internal evidence is hash-checked before reaching this layer.
use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, Serialize)]
struct AccountEvidence {
    address: String,
    availability: String,
    owner_program: Option<String>,
    role: String,
    data_sha256: Option<String>,
}
#[derive(Deserialize, Serialize)]
struct Snapshot {
    observation_id: String,
    context_slots: [String; 2],
    minimum_context_slot: String,
    rpc_response_sha256: [String; 2],
    commitment: String,
    received_unix_ns: String,
    timestamp_basis: String,
    trust_policy_sha256: String,
    evidence: Vec<AccountEvidence>,
    corroboration: String,
}
#[derive(Deserialize, Serialize)]
struct ChainState {
    phase: String,
    status_code: String,
    ruleset_version: String,
    snapshot: Snapshot,
    basis: String,
}
#[derive(Deserialize, Serialize)]
struct Origin {
    commitment: String,
    slot: String,
    transaction_signature: String,
    evidence_ref: String,
    kind: String,
    history: String,
}
#[derive(Deserialize, Serialize)]
struct Evaluator {
    registration: String,
    phase: Option<String>,
    status_code: Option<String>,
    processed_through: Option<String>,
    blocked_reasons: Vec<String>,
    phase_matches_chain: Option<bool>,
    lifecycle_application: String,
}
#[derive(Deserialize, Serialize)]
struct Terminal {
    enabled: bool,
    reasons: Vec<String>,
}
#[derive(Deserialize, Serialize)]
struct Owned {
    account: String,
    account_address: String,
    trader: String,
    challenge_id: String,
    tier_index: String,
    account_size_micro_usd: String,
    opened_phase: String,
    opened_time_unix_s: String,
    origin: Origin,
    current_chain_state: Option<ChainState>,
    evaluator: Evaluator,
    terminal_admission: Terminal,
}

/// Deliberately ignores internal-only input fields and serializes only the frozen public DTO.
pub fn owned(value: Value) -> ApiResult<Value> {
    owned_checked(value).map_err(|_| {
        ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "purchase_evidence_unavailable",
            "Recorded ownership does not match the public contract",
        )
    })
}
fn owned_checked(value: Value) -> ApiResult<Value> {
    let row: Owned = serde_json::from_value(value).map_err(|_| ApiError::invalid())?;
    super::model::hex_id(&row.account)?;
    super::model::base58(&row.account_address, 32)?;
    super::model::base58(&row.trader, 32)?;
    for s in [
        &row.challenge_id,
        &row.tier_index,
        &row.account_size_micro_usd,
        &row.opened_phase,
        &row.opened_time_unix_s,
        &row.origin.slot,
    ] {
        super::model::decimal(s)?;
    }
    if row.origin.commitment != "finalized"
        || !matches!(row.origin.kind.as_str(), "purchase" | "reset")
        || !matches!(
            row.origin.history.as_str(),
            "verified_origin_only" | "complete_authenticated_prefix"
        )
        || row.terminal_admission.enabled
        || row.evaluator.lifecycle_application != "operator_only"
        || !matches!(
            row.evaluator.registration.as_str(),
            "blocked" | "absent" | "registered"
        )
    {
        return Err(ApiError::invalid());
    }
    super::model::base58(&row.origin.transaction_signature, 64)?;
    if let Some(c) = &row.current_chain_state {
        for s in [
            &c.phase,
            &c.ruleset_version,
            &c.snapshot.context_slots[0],
            &c.snapshot.context_slots[1],
            &c.snapshot.minimum_context_slot,
            &c.snapshot.received_unix_ns,
        ] {
            super::model::decimal(s)?;
        }
        for h in [
            &c.snapshot.observation_id,
            &c.snapshot.rpc_response_sha256[0],
            &c.snapshot.rpc_response_sha256[1],
            &c.snapshot.trust_policy_sha256,
        ] {
            super::model::hex_id(h)?;
        }
        if c.basis != "finalized_account_data"
            || c.snapshot.commitment != "finalized"
            || c.snapshot.timestamp_basis != "server_receive_time"
            || !matches!(
                c.snapshot.corroboration.as_str(),
                "two_approved_rpc_sources" | "synthetic_fixture"
            )
            || c.snapshot.evidence.len() > 32
        {
            return Err(ApiError::invalid());
        }
        for a in &c.snapshot.evidence {
            super::model::base58(&a.address, 32)?;
            if let Some(o) = &a.owner_program {
                super::model::base58(o, 32)?;
            }
            if let Some(h) = &a.data_sha256 {
                super::model::hex_id(h)?;
            }
            if !matches!(a.availability.as_str(), "present" | "absent") {
                return Err(ApiError::invalid());
            }
        }
    }
    serde_json::to_value(row).map_err(|_| ApiError::invalid())
}
