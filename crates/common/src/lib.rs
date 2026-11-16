//! Versioned application envelopes. Trading types and arithmetic remain upstream.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt::Display, str::FromStr};

pub const ENVELOPE_VERSION: u16 = 1;
pub const RUNTIME_FINGERPRINT: &str =
    "08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5";
pub const SDK_FINGERPRINT: &str =
    "4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1";

/// Decimal strings keep every 64/128-bit value exact in browser JSON consumers.
pub mod decimal {
    use super::*;
    pub fn serialize<T: Display, S: serde::Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }
    pub fn deserialize<'de, T: FromStr, D: serde::Deserializer<'de>>(d: D) -> Result<T, D::Error>
    where
        T::Err: Display,
    {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
pub mod fixed_hex {
    use super::*;
    pub fn serialize<const N: usize, S: serde::Serializer>(
        v: &[u8; N],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }
    pub fn deserialize<'de, const N: usize, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<[u8; N], D::Error> {
        let text = String::deserialize(d)?;
        let bytes = hex::decode(text).map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map_err(|_| serde::de::Error::custom("wrong hex length"))
    }
}

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccountConfig {
    pub version: u16,
    pub runtime_fingerprint: String,
    pub sdk_fingerprint: String,
    pub params: AccountParams,
    pub rules: Rules,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccountParams {
    #[serde(with = "fixed_hex")]
    pub account: [u8; 32],
    #[serde(with = "fixed_hex")]
    pub trader: [u8; 32],
    #[serde(with = "decimal")]
    pub challenge_id: u64,
    #[serde(with = "decimal")]
    pub size_micro: i64,
    pub phase: u8,
    pub tier_index: u8,
    #[serde(with = "decimal")]
    pub opened_time: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub ruleset_version: u16,
    pub leverage_x: [u16; 8],
    pub holding_fee_e6: [u32; 8],
    pub commission_e6: [u32; 8],
    pub markets: Vec<Market>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Market {
    pub id: u16,
    pub class: u8,
    pub source: u8,
    #[serde(with = "fixed_hex")]
    pub feed_id: [u8; 32],
    pub max_age_secs: u16,
    pub status: u8,
    #[serde(with = "decimal")]
    pub qty_step: u64,
    #[serde(with = "decimal")]
    pub qty_min: u64,
    #[serde(with = "decimal")]
    pub max_notional_micro: u64,
    pub sessions: Vec<(u16, u16)>,
    pub half_spread_e6: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignedIntent {
    pub nonce: u32,
    #[serde(with = "fixed_hex")]
    pub order: [u8; 48],
    #[serde(with = "fixed_hex")]
    pub signature: [u8; 64],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DrainPolicy {
    pub max_events: usize,
    pub max_proofs: usize,
    pub max_tx_bytes: usize,
    #[serde(with = "decimal")]
    pub max_cu: u64,
    pub compute_budget_ix: bool,
    pub heartbeat: bool,
    pub allow_lookup_table: bool,
}
impl Default for DrainPolicy {
    fn default() -> Self {
        Self {
            max_events: 8,
            max_proofs: 3,
            max_tx_bytes: 1232,
            max_cu: 1_400_000,
            compute_budget_ix: true,
            heartbeat: false,
            allow_lookup_table: true,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ChainView {
    #[serde(with = "decimal")]
    pub seq: u64,
    #[serde(with = "fixed_hex")]
    pub journal_hash: [u8; 32],
    #[serde(with = "decimal")]
    pub b: i64,
    pub flat: bool,
    pub phase: u8,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplayVerdict {
    Skipped,
    Valid,
    Mismatch,
}

/// Only Intent is accepted on the gateway. All other inputs require the trusted
/// ingestion/indexer/worker path. Lifecycle application is explicit local
/// operator-only; the chain indexer parks observations without appending them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    ObservationBarrier {
        kind: String,
        evidence: String,
    },
    Intent {
        intent: SignedIntent,
    },
    Sample {
        market: u16,
        #[serde(with = "decimal")]
        ts_ns: u64,
        #[serde(with = "decimal")]
        value: i128,
        #[serde(with = "decimal")]
        recv_ns: u64,
        #[serde(with = "fixed_hex")]
        digest: [u8; 32],
    },
    Tick {
        #[serde(with = "decimal")]
        now: i64,
    },
    Drain {
        policy: DrainPolicy,
    },
    Held {
        held: bool,
        evidence: String,
    },
    PassRequested {
        #[serde(with = "decimal")]
        now: i64,
        chain: ChainView,
        replay: ReplayVerdict,
        evidence: String,
    },
    PassResolved {
        evidence: String,
    },
    PhaseStarted {
        phase: u8,
        evidence: String,
    },
    Ended {
        evidence: String,
    },
    Gap {
        market: u16,
        #[serde(with = "decimal")]
        from_ns: u64,
        #[serde(with = "decimal")]
        to_ns: u64,
        evidence: String,
    },
    /// Recorded for audit; cannot be applied by the current canonical public API.
    MarketConfigurationChanged {
        market: Market,
        evidence: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    Applied,
    EvaluatorAccepted,
    Refused { reason: String },
    PassDecision { decision: String },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BatchKind {
    PostJournal,
    ReportFailStaticFloor,
    ReportFailPhaseQuick,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TxFormat {
    Legacy,
    V0Lookup,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JournalWork {
    pub kind: BatchKind,
    pub encoded_hex: String,
    pub markets: Vec<u16>,
    #[serde(with = "decimal")]
    pub cu_limit: u64,
    pub tx_format: TxFormat,
    #[serde(with = "decimal")]
    pub seq: u64,
    pub journal_hash: String,
    pub account_after: serde_json::Value,
    pub samples_committed: usize,
    pub intents_committed_bytes: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Refusal {
    pub nonce: u32,
    pub reason: String,
    #[serde(with = "decimal")]
    pub time: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessingResult {
    pub outcome: Outcome,
    pub view: serde_json::Value,
    pub journals: Vec<JournalWork>,
    pub refusals: Vec<Refusal>,
    pub archive_append_hex: String,
    pub intents_append_hex: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    #[serde(with = "decimal")]
    pub input_seq: i64,
    pub duplicate: bool,
    pub state: String,
}
#[derive(Clone, Debug)]
pub struct StoredInput {
    pub seq: i64,
    pub event: Input,
    pub result: Option<ProcessingResult>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lease {
    pub account: String,
    pub holder: String,
    #[serde(with = "decimal")]
    pub epoch: i64,
}
