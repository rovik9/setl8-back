//! Optional test-only synthetic injection. No HTTP/CLI activation, RPC, SDK matcher or real-profile constructor.
use super::{model::*, storage::Foundation, Capability};
use crate::auth::{self, Identity};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_storage::Store;
use sqlx::Row;
use std::{path::PathBuf, sync::Arc};

pub async fn guard(store: &Store) -> Result<()> {
    let r=sqlx::query("SELECT current_database() AS db,host(inet_server_addr()) AS address,inet_server_port() AS port,current_setting('setl8.validation_fixture',true) AS marker,current_setting('data_directory') AS directory").fetch_one(store.pool()).await?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/purchase-foundation")
        .canonicalize()?;
    let directory = PathBuf::from(r.get::<String, _>("directory")).canonicalize()?;
    ensure!(
        r.get::<String, _>("db") == "setl8_purchase_fixture"
            && r.get::<String, _>("address") == "127.0.0.1"
            && r.get::<i32, _>("port") == 55451
            && r.get::<Option<String>, _>("marker").as_deref() == Some("purchase-foundation-v1")
            && directory.starts_with(&root)
            && directory.file_name().is_some_and(|x| x == "postgres"),
        "synthetic purchase fixture requires dedicated test cluster/identity/directory"
    );
    Ok(())
}
#[derive(Clone)]
pub struct Fixtures {
    foundation: Arc<Foundation>,
}
impl Fixtures {
    pub async fn install(store: Store, capacity: i64) -> Result<Self> {
        guard(&store).await?;
        ensure!((8..=500_000).contains(&capacity), "fixture evidence budget");
        store.migrate().await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS purchase_fixture_catalog(wallet text PRIMARY KEY,payload jsonb NOT NULL CHECK(octet_length(payload::text)<=32768),sha256 text NOT NULL)").execute(store.pool()).await?;
        Ok(Self {
            foundation: Arc::new(Foundation {
                store,
                cap: capacity,
                observed: false,
                evidence_purpose: "synthetic_test",
            }),
        })
    }
    pub fn capability(&self) -> Capability {
        Capability::Synthetic(self.foundation.clone())
    }
    pub async fn catalog(
        &self,
        wallet: [u8; 32],
        expected_account: [u8; 32],
        price: u64,
    ) -> Result<()> {
        let address = |b: &[u8]| bs58::encode(b).into_string();
        let mint = address(&[20; 32]);
        let (fee, total) =
            charge(price, 40).map_err(|_| anyhow::anyhow!("fixture price overflow"))?;
        let evidence = json!({"address":address(&[21;32]),"availability":"present","owner_program":address(&[22;32]),"role":"synthetic_fixture","data_sha256":digest(b"synthetic account bytes")});
        let snapshot = json!({"observation_id":digest(&wallet),"context_slots":["1","1"],"minimum_context_slot":"1","rpc_response_sha256":[digest(b"fixture a"),digest(b"fixture b")],"commitment":"finalized","received_unix_ns":"1","timestamp_basis":"server_receive_time","trust_policy_sha256":digest(b"fixture-only not RPC trust"),"evidence":[evidence],"corroboration":"synthetic_fixture"});
        let v = json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":"synthetic_test","deployment":{"deployment_id":DEPLOYMENT,"environment":"devnet_rehearsal","genesis_hash":address(&[1;32]),"lev_program":address(&[2;32]),"vault_program":address(&[3;32]),"owner_manifest_sha256":digest(b"synthetic manifest not P30 deployment"),"sdk_release":null,"sdk_profile":null,"sdk_artifact_sha256":null,"compatibility":"awaiting_review","production":false},"snapshot":snapshot,"offers":[{"tier_index":"0","account_size_micro_usd":"2500000000","ruleset_address":address(&[21;32]),"ruleset_version":"1","charge":{"mint":{"address":mint,"decimals":"6","display_symbol":"SYNTHETIC_TEST","test_token":true},"tier_price_atoms":price.to_string(),"purchase_fee_bps":"40","purchase_fee_atoms":fee.to_string(),"total_token_debit_atoms":total.to_string(),"formula":"tier_price_atoms + ceil(tier_price_atoms * purchase_fee_bps / 10000)"}}],"fetched_unix_ns":"1","refresh_after_ms":"10000","purchase_preparation":"requires_reviewed_sdk_and_fresh_quote","fixture_context":{"wallet_profile_address":address(&wallet),"wallet_profile_state":"absent_at_snapshot","next_challenge_id":"0","expected_account":hex::encode(expected_account),"expected_account_address":address(&expected_account),"payment_accounts":{"sector_config":address(&[21;32]),"product_registry":address(&[23;32]),"vault_state":address(&[24;32]),"pool_token_account":address(&[25;32]),"vault_platform_token_account":address(&[26;32]),"fee_token_account":address(&[27;32]),"token_program":address(&[28;32])}}});
        sqlx::query("INSERT INTO purchase_fixture_catalog(wallet,payload,sha256) VALUES($1,$2,$3)")
            .bind(hex::encode(wallet))
            .bind(&v)
            .bind(digest(&serde_json::to_vec(&v)?))
            .execute(self.foundation.store.pool())
            .await?;
        Ok(())
    }
    pub async fn ownership(&self, wallet: [u8; 32], account: [u8; 32], phase: u8) -> Result<()> {
        self.ownership_with_key(
            wallet,
            account,
            phase,
            &format!("synthetic-owner:{}:{phase}", hex::encode(account)),
        )
        .await
    }
    pub async fn ownership_with_key(
        &self,
        wallet: [u8; 32],
        account: [u8; 32],
        phase: u8,
        observation_key: &str,
    ) -> Result<()> {
        ensure!((1..=5).contains(&phase), "fixture phase");
        let wallet_hex = hex::encode(wallet);
        let catalog: Value =
            sqlx::query_scalar("SELECT payload FROM purchase_fixture_catalog WHERE wallet=$1")
                .bind(&wallet_hex)
                .fetch_one(self.foundation.store.pool())
                .await?;
        let v = json!({"account":hex::encode(account),"account_address":bs58::encode(account).into_string(),"trader":bs58::encode(wallet).into_string(),"challenge_id":"0","tier_index":"0","account_size_micro_usd":"2500000000","opened_phase":"1","opened_time_unix_s":"1","origin":{"commitment":"finalized","slot":"1","transaction_signature":bs58::encode([1;64]).into_string(),"evidence_ref":"synthetic_test:origin","kind":"purchase","history":"verified_origin_only"},"current_chain_state":{"phase":phase.to_string(),"status_code":"synthetic_active","ruleset_version":"1","snapshot":catalog["snapshot"],"basis":"finalized_account_data"},"evaluator":{"registration":"blocked","phase":null,"status_code":null,"processed_through":null,"blocked_reasons":["runtime_profile_unavailable"],"phase_matches_chain":null,"lifecycle_application":"operator_only"},"terminal_admission":{"enabled":false,"reasons":["live_admission_disabled","runtime_profile_unavailable"]}});
        self.foundation
            .fixture_version(
                &wallet_hex,
                "ownership",
                &hex::encode(account),
                observation_key,
                &v,
            )
            .await
            .map_err(|_| anyhow::anyhow!("fixture ownership capacity/storage error"))?;
        Ok(())
    }
    pub async fn block_attempt(&self, id: &Identity, attempt: &str) -> Result<()> {
        auth::hex_id(attempt).map_err(|_| anyhow::anyhow!("fixture id"))?;
        let mut v = self
            .foundation
            .purchase(id, attempt)
            .await
            .map_err(|_| anyhow::anyhow!("fixture attempt unavailable"))?;
        v["verification"]["state"] = json!("blocked");
        v["verification"]["reasons"] = json!(["unsupported_transaction_shape"]);
        // No method marks actual charge/ownership from a quote or browser report.
        self.foundation
            .fixture_version(
                &id.wallet_hex,
                "purchase",
                attempt,
                &format!("synthetic-blocked:{attempt}"),
                &v,
            )
            .await
            .map_err(|_| anyhow::anyhow!("fixture version error"))?;
        Ok(())
    }
}
