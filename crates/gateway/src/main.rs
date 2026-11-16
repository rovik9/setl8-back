mod p30;
mod prototype;
use anyhow::{bail, ensure, Context, Result};
use setl8_common::{AccountConfig, Input};
use setl8_evaluator_service::{verify_intent, Runtime};
use setl8_storage::Store;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("dev3000") {
        return setl8_gateway::dev3000::command(&args[1..]).await;
    }
    if args.first().map(String::as_str) == Some("p30") {
        return p30::command(&args[1..]).await;
    }
    if args.first().map(String::as_str) == Some("prototype") {
        return prototype::command(&args[1..]).await;
    }
    let url = std::env::var("SETL8_DATABASE_URL")
        .context("set SETL8_DATABASE_URL to the dedicated local database")?;
    // This milestone is deliberately restricted to a dedicated local database.
    ensure!(
        url.starts_with("postgresql://127.0.0.1:") && url.ends_with("/setl8_back_local"),
        "use dedicated 127.0.0.1 database setl8_back_local"
    );
    let store = Store::connect(&url).await?;
    match args.first().map(String::as_str) {
        Some("migrate") => store.migrate().await?,
        Some("register") => {
            let config: AccountConfig = serde_json::from_slice(&std::fs::read(args.get(1).context("register CONFIG.json")?)?)?;
            Runtime::new(&config)?; store.register(&config).await?;
        }
        Some("append") => {
            let account = args.get(1).context("append ACCOUNT REQUEST_KEY INPUT.json")?;
            let key = args.get(2).context("missing request key")?;
            let input: Input = serde_json::from_slice(&std::fs::read(args.get(3).context("missing input file")?)?)?;
            if let Input::Intent { intent } = &input { verify_intent(&store.config(account).await?, intent)?; }
            println!("{}",serde_json::to_string(&store.append(account,key,&input).await?)?);
        }
        Some("work") => {
            let account = args.get(1).context("work ACCOUNT")?.clone();
            println!("{}",setl8_execution::run_once(store,account,format!("local-{}",std::process::id()),30_000).await?);
        }
        Some("recover") => {
            let account = args.get(1).context("recover ACCOUNT")?.clone();
            println!("{}",setl8_execution::verify_recovery(store,account).await?);
        }
        Some("reset-read-lineage") => {
            // Trusted local recovery operation, with the gateway stopped. Never
            // let restored sessions revive logout/revocation from a newer state.
            let mut tx=store.pool().begin().await?;
            let sessions=sqlx::query("UPDATE auth_sessions SET revoked_at=clock_timestamp() WHERE revoked_at IS NULL").execute(&mut *tx).await?.rows_affected();
            let challenges=sqlx::query("UPDATE auth_challenges SET consumed_at=clock_timestamp() WHERE consumed_at IS NULL").execute(&mut *tx).await?.rows_affected();
            let feed:String=sqlx::query_scalar("UPDATE read_revision_clock SET feed_id=gen_random_uuid()::text WHERE singleton RETURNING feed_id").fetch_one(&mut *tx).await?;
            tx.commit().await?;
            println!("{}",serde_json::json!({"feed_id":feed,"revoked_sessions":sessions.to_string(),"invalidated_challenges":challenges.to_string(),"action":"all prior read cursors require resynchronization and all browsers require fresh login"}));
        }
        Some("revoke-wallet") => {
            let wallet = args.get(1).context("revoke-wallet BASE58_PUBLIC_KEY")?;
            let bytes = setl8_gateway::auth::wallet_bytes(wallet).map_err(|_| anyhow::anyhow!("invalid wallet"))?;
            let n = sqlx::query("UPDATE auth_sessions SET revoked_at=clock_timestamp() WHERE wallet=$1 AND revoked_at IS NULL")
                .bind(hex::encode(bytes)).execute(store.pool()).await?.rows_affected();
            println!("{}",serde_json::json!({"revoked_sessions":n.to_string()}));
        }
        Some("serve") => {
            let config = if let Some(path) = args.get(1) {
                serde_json::from_slice(&std::fs::read(path)?)?
            } else { setl8_gateway::auth::Config::local() };
            ensure!(config.audience == "http://127.0.0.1:8788", "ordinary serve requires the local audience");
            setl8_gateway::serve(store,config).await?;
        }
        _ => bail!("commands: migrate | register CONFIG.json | append ACCOUNT KEY INPUT.json | work ACCOUNT | recover ACCOUNT | serve [CONFIG.json] | revoke-wallet BASE58_PUBLIC_KEY | reset-read-lineage"),
    }
    Ok(())
}
