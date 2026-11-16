//! Reviewable producer staging. No listener, DB handle, activation flag or gateway capability.
use crate::{decode_and_quote, SnapshotRequest};
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedProfile {
    pub evidence_max_age_ns: String,
    pub quote_lifetime_ns: String,
    pub schema_version: String,
    pub profile_id: String,
    pub activation: String,
    pub listen: String,
    pub audience: String,
    pub browser_origin: String,
    pub database_url: String,
    pub database_marker: String,
    pub login_cookie: String,
    pub session_cookie: String,
    pub sdk_archive_sha256: String,
    pub descriptor_sha256: String,
}
pub struct DisabledProducer {
    profile: StagedProfile,
}
impl DisabledProducer {
    pub fn new(profile: StagedProfile) -> Result<Self> {
        ensure!(
            profile.evidence_max_age_ns == crate::freshness::EVIDENCE_MAX_AGE_NS.to_string()
                && profile.quote_lifetime_ns == crate::freshness::QUOTE_LIFETIME_NS.to_string(),
            "reviewed_prototype_freshness_policy"
        );
        ensure!(
            profile.schema_version == "1"
                && profile.profile_id == "p30-devnet-2026-10-31-v1"
                && profile.activation == "disabled",
            "unreviewed_or_enabled_profile"
        );
        ensure!(
            profile.listen == "127.0.0.1:8791"
                && profile.audience == "http://127.0.0.1:8791"
                && profile.browser_origin == "http://127.0.0.1:5174",
            "isolated_numeric_loopback_identity"
        );
        ensure!(
            profile.database_url == "postgresql://127.0.0.1:55452/setl8_p30_isolated"
                && profile.database_marker == "p30-isolated-v1",
            "isolated_store_required"
        );
        ensure!(
            profile.login_cookie == "setl8_p30_login"
                && profile.session_cookie == "setl8_p30_session",
            "isolated_cookie_namespace"
        );
        ensure!(
            profile.sdk_archive_sha256
                == "b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f"
                && profile.descriptor_sha256
                    == "077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6",
            "immutable_profile_identity"
        );
        Ok(Self { profile })
    }
    pub fn candidate(&self, request: &SnapshotRequest) -> Result<Value> {
        ensure!(
            request.evidence_purpose == "unadmitted_rpc",
            "synthetic_not_isolated_rpc_profile"
        );
        let labels: std::collections::BTreeSet<_> =
            request.providers.iter().map(|s| s.label.as_str()).collect();
        ensure!(
            labels
                == std::collections::BTreeSet::from([
                    "solana_public_devnet",
                    "onfinality_public_devnet"
                ]),
            "reviewed_named_operator_labels_required_not_attestation"
        );
        let mut result = decode_and_quote(request)?;
        result["staged_serving_profile"] = json!(self.profile.profile_id);
        // decode_and_quote always emits non-authoritative, disabled output.
        Ok(result)
    }
    pub fn admit_quote(&self) -> Result<Value> {
        anyhow::bail!("pending_origin_activation_freshness_and_trust_review")
    }
    pub fn apply_receipt(&self) -> Result<Value> {
        anyhow::bail!("ownership_persistence_not_activated")
    }
    pub fn startup_contract(&self) -> Value {
        json!({"format":"setl8-p30-staged-serving-v1","activation":"disabled","evidence_max_age_ns":self.profile.evidence_max_age_ns,"quote_lifetime_ns":self.profile.quote_lifetime_ns,"on_chain_price_cap_bound":false,"listen":self.profile.listen,"audience":self.profile.audience,"browser_origin":self.profile.browser_origin,"database_url":self.profile.database_url,"database_marker":self.profile.database_marker,"login_cookie":self.profile.login_cookie,"session_cookie":self.profile.session_cookie,"frontend_origin_status":"approved_isolated_profile","required_schema":"14","listener_started":false,"database_opened":false,"gateway_capability_constructed":false,"quote_admitted":false,"ownership_sql_written":false,"required_before_activation":["preserve_exact_frontend_origin5174","verify_unused_ports_and_empty_dedicated_store","install_schema14_only_in_new_store","wire_existing_origin_host_session_csrf_limits_with_distinct_cookie_audience","review_current_profile_image_and_account_acquisition","review_quote_freshness_revalidation_policy","review_receipt_and_ownership_persistence","explicit_origin_serving_review"],"runtime_lifecycle":"operator-only","historical_configuration":"blocked","live_market_admission":"disabled","production_reorder_policy":"unset"})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> StagedProfile {
        serde_json::from_str(include_str!(
            "../../../config/p30-isolated-serving.staged.json"
        ))
        .unwrap()
    }
    #[test]
    fn disabled_constructor_cannot_activate_or_reuse_existing_identity() {
        let p = DisabledProducer::new(profile()).unwrap();
        assert!(p.admit_quote().is_err());
        assert!(p.apply_receipt().is_err());
        assert_eq!(p.startup_contract()["listener_started"], false);
        let mut bad = profile();
        bad.activation = "enabled".into();
        assert!(DisabledProducer::new(bad).is_err());
        for db in [
            "postgresql://127.0.0.1:55438/setl8_back_local",
            "postgresql://127.0.0.1:55450/setl8_back_prototype",
        ] {
            let mut bad = profile();
            bad.database_url = db.into();
            assert!(DisabledProducer::new(bad).is_err());
        }
        for address in [
            "localhost:8791",
            "0.0.0.0:8791",
            "127.0.0.1:8788",
            "127.0.0.1:8790",
        ] {
            let mut bad = profile();
            bad.listen = address.into();
            assert!(DisabledProducer::new(bad).is_err());
        }
    }
    #[test]
    fn cookies_origin_and_pins_are_exact() {
        let mut bad = profile();
        bad.session_cookie = "setl8_local_session".into();
        assert!(DisabledProducer::new(bad).is_err());
        let mut bad = profile();
        bad.audience = "http://127.0.0.1:8788".into();
        assert!(DisabledProducer::new(bad).is_err());
        let mut bad = profile();
        bad.browser_origin = "http://127.0.0.1:5173".into();
        assert!(DisabledProducer::new(bad).is_err());
        let mut bad = profile();
        bad.descriptor_sha256 = "0".repeat(64);
        assert!(DisabledProducer::new(bad).is_err());
    }
}
