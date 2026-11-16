use anyhow::{ensure, Context, Result};
use setl8_chain_indexer::{rpc::Session, Indexer, Policy};
use setl8_storage::Store;

#[tokio::main]
async fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("usage: setl8-chain-indexer POLICY.json (one read-only sync pass)")?;
    let policy: Policy = serde_json::from_slice(&std::fs::read(path)?)?;
    let url = std::env::var("SETL8_DATABASE_URL")?;
    ensure!(
        url == "postgresql://127.0.0.1:55438/setl8_back_local",
        "dedicated local database required"
    );
    let store = Store::connect(&url).await?;
    store.migrate().await?;
    let indexer = Indexer::new(store, policy).await?;
    let mut rpc = Session::open(indexer).await?;
    println!("{}", rpc.sync_once().await?);
    Ok(())
}
