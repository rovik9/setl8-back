//! Dedicated read/report-only profile. Trusted capture import is a local fixed driver, never an HTTP upload.
use super::{model::DEPLOYMENT, storage::Foundation, Capability};
use crate::{auth, error::ApiError};
use anyhow::{ensure, Result};
use axum::http::StatusCode;
use serde_json::{json, Value};
use setl8_storage::Store;
use std::{path::PathBuf, sync::Arc};
pub const DATABASE: &str = "postgresql://127.0.0.1:55452/setl8_p30_isolated";
pub const AUDIENCE: &str = "http://127.0.0.1:8791";
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
pub fn config() -> auth::Config {
    auth::Config {
        audience: AUDIENCE.into(),
        browser_origin: "http://127.0.0.1:5174".into(),
        admin_wallets: vec![],
    }
}
pub fn preparation_disabled() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "purchase_preparation_disabled",
        "Isolated observer profile: quote admission and wallet preparation are disabled",
    )
}
pub fn deployment_ref() -> Value {
    json!({"deployment_id":DEPLOYMENT,"environment":"devnet_rehearsal","genesis_hash":"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG","lev_program":"HmkvQfgCMnihGzdZE1FTKVacZN76JS9bfEu2QBJBAdvY","vault_program":"qmeDsSeK7eFSU8aNoqLFJxZstoMA3EgMrcsuMFjsF2Z","owner_manifest_sha256":"ccce15b4f0d25b5e6a93c43813f0d553cae4c02ea6cd702de54c3ea5aa4ecf54","sdk_release":"0.1.0-dev.5","sdk_profile":"p30-devnet-2026-10-31-v1","sdk_artifact_sha256":"b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f","compatibility":"approved_for_purchase_reads","production":false})
}
pub async fn guard(store: &Store) -> Result<()> {
    let (database,address,port,marker,data):(String,String,i32,Option<String>,String)=sqlx::query_as("SELECT current_database(),host(inet_server_addr()),inet_server_port(),current_setting('setl8.profile',true),current_setting('data_directory')").fetch_one(store.pool()).await?;
    ensure!(
        database == "setl8_p30_isolated"
            && address == "127.0.0.1"
            && port == 55452
            && marker.as_deref() == Some("p30-isolated-v1"),
        "dedicated marked P30 store required"
    );
    ensure!(
        std::fs::canonicalize(data)?
            == std::fs::canonicalize(root().join(".local/p30-isolated/postgres"))?,
        "P30 data directory identity"
    );
    Ok(())
}
pub async fn capability(store: Store, config: &auth::Config) -> Result<Capability> {
    guard(&store).await?;
    ensure!(
        config.audience == AUDIENCE
            && config.browser_origin == "http://127.0.0.1:5174"
            && config.admin_wallets.is_empty(),
        "fixed P30 auth identity"
    );
    let version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(store.pool())
        .await?;
    ensure!(version == 14, "P30 schema14 required");
    Ok(Capability::Observed(Arc::new(Foundation {
        store,
        cap: 100_000,
        observed: true,
        evidence_purpose: "chain_observation",
    })))
}
#[cfg(feature = "purchase-fixture")]
pub async fn fixture_capability(store: Store) -> Result<Capability> {
    super::fixture::guard(&store).await?;
    Ok(Capability::Observed(Arc::new(Foundation {
        store,
        cap: 100_000,
        observed: true,
        evidence_purpose: "synthetic_test",
    })))
}
