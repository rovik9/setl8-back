//! Explicit isolated localhost development profile. No account seeding or chain capability.
use crate::{
    auth,
    error::{ApiError, ApiResult},
    App,
};
use anyhow::{ensure, Result};
use axum::{extract::State, Json};
use serde_json::{json, Value};
use setl8_storage::Store;
use sqlx::Row;
use std::path::PathBuf;
pub const AUDIENCE: &str = "http://localhost:8792";
pub const ORIGIN: &str = "http://localhost:3000";
pub const BIND: &str = "127.0.0.1:8792";
pub const DATABASE: &str = "postgresql://127.0.0.1:55456/setl8_back_dev3000";
pub const PROFILE: &str = "setl8-localhost3000-v1";
pub fn config() -> auth::Config {
    auth::Config {
        audience: AUDIENCE.into(),
        browser_origin: ORIGIN.into(),
        admin_wallets: vec![],
    }
}
pub async fn guard(store: &Store) -> Result<()> {
    let r=sqlx::query("SELECT current_database() AS db,host(inet_server_addr()) AS address,inet_server_port() AS port,current_setting('setl8.profile',true) AS marker,current_setting('data_directory') AS directory").fetch_one(store.pool()).await?;
    let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/dev3000/postgres")
        .canonicalize()?;
    ensure!(
        r.get::<String, _>("db") == "setl8_back_dev3000"
            && r.get::<String, _>("address") == "127.0.0.1"
            && r.get::<i32, _>("port") == 55456
            && r.get::<Option<String>, _>("marker").as_deref() == Some(PROFILE)
            && PathBuf::from(r.get::<String, _>("directory")).canonicalize()? == expected,
        "dedicated dev3000 database/marker/directory required"
    );
    Ok(())
}
pub async fn command(args: &[String]) -> Result<()> {
    let ordinary = args.len() == 1
        && [
            "migrate",
            "serve",
            "devnet-migrate",
            "resolve-signing-work",
            "record-publication",
            "resolve-chain-evidence",
        ]
        .contains(&args[0].as_str());
    #[cfg(feature = "practice-presentation")]
    let practice = (args.len() == 1 && args[0] == "practice-migrate")
        || (args.len() == 2 && args[0] == "practice-recover");
    #[cfg(not(feature = "practice-presentation"))]
    let practice = false;
    ensure!(
        ordinary || practice,
        "dev3000 migrate | serve | devnet-migrate | resolve-signing-work | record-publication (practice disabled by default)"
    );
    let store = Store::connect(DATABASE).await?;
    guard(&store).await?;
    if args[0] == "devnet-migrate" {
        crate::devnet_execution::migrate(&store).await?;
        return Ok(());
    }
    if args[0] == "resolve-chain-evidence" {
        return crate::devnet_execution::evidence::command(&store).await;
    }
    if args[0] == "record-publication" {
        return crate::devnet_execution::publication::command(&store).await;
    }
    if args[0] == "resolve-signing-work" {
        return crate::devnet_execution::signing_work::command(&store).await;
    }
    if args[0] == "migrate" {
        store.migrate().await?;
        return Ok(());
    }
    #[cfg(feature = "practice-presentation")]
    if args[0] == "practice-migrate" {
        crate::practice::migrate(&store).await?;
        return Ok(());
    }
    #[cfg(feature = "practice-presentation")]
    crate::practice::guard(&store).await?;
    #[cfg(feature = "practice-presentation")]
    if args[0] == "practice-recover" {
        crate::auth::hex_id(&args[1]).map_err(|_| anyhow::anyhow!("account hex"))?;
        ensure!(
            crate::practice::is_registered(&store, &args[1])
                .await
                .map_err(|_| anyhow::anyhow!("practice registry"))?,
            "only practice registry recovery"
        );
        println!(
            "{}",
            setl8_execution::verify_recovery(store, args[1].clone()).await?
        );
        return Ok(());
    }
    let version: Option<i64> =
        sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
            .fetch_one(store.pool())
            .await?;
    ensure!(
        version == Some(14),
        "dev3000 requires accepted schema14; candidate schema excluded"
    );
    let (router, stopping) = crate::router_with_control(store.clone(), config())?;
    #[cfg(feature = "practice-presentation")]
    let worker = crate::practice::worker(store.clone(), stopping.clone());
    let genuine_worker = crate::devnet_execution::worker(store.clone(), stopping.clone());
    let result = crate::serve_router(BIND, router, stopping.clone()).await;
    stopping.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), genuine_worker).await;
    #[cfg(feature = "practice-presentation")]
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), worker).await;
    result
}
pub async fn ready(State(app): State<App>) -> ApiResult<Json<Value>> {
    if app.config.audience != AUDIENCE {
        return Err(ApiError::missing());
    }
    guard(&app.store).await.map_err(|_| {
        ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "development_database_unavailable",
            "Dedicated development database is unavailable",
        )
    })?;
    let version: Option<i64> =
        sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
            .fetch_one(app.store.pool())
            .await?;
    if version != Some(14) {
        return Err(ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "development_schema_unavailable",
            "Accepted development schema required",
        ));
    }
    Ok(Json(
        json!({"ready":true,"api_ready":true,"database_ready":true,"profile":PROFILE,"api_url":AUDIENCE,"browser_origin":ORIGIN,"schema_version":"14","practice_enabled":cfg!(feature="practice-presentation"),"accounts_seeded":false,"live_admission":false,"purchase_activation":false,"lifecycle":"operator_only"}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_configuration_and_cookie_namespace() {
        let c = config();
        assert!(c.validate().is_ok());
        assert_eq!(c.authority(), "localhost:8792");
        assert_eq!(c.session_cookie(), "setl8_dev3000_session");
        assert_eq!(c.login_cookie(), "setl8_dev3000_login");
        for origin in [
            "http://127.0.0.1:3000",
            "http://localhost:5173",
            "http://example.com:3000",
        ] {
            let mut bad = c.clone();
            bad.browser_origin = origin.into();
            assert!(bad.validate().is_err());
        }
        for audience in [
            "http://localhost:8788",
            "http://localhost:8793",
            "http://example.com:8792",
        ] {
            let mut bad = c.clone();
            bad.audience = audience.into();
            assert!(bad.validate().is_err());
        }
        assert_eq!(
            auth::Config::local().session_cookie(),
            "setl8_local_session"
        );
    }
}
