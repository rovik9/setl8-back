//! Controlled local supervision/recovery fixture. Never contacts a provider.
use anyhow::{ensure, Context, Result};
use setl8_observation::Archive;
use setl8_storage::Store;
#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = args.first().context("RUN STREAM CONFIG.json")?;
    let stream = args.get(1).context("STREAM")?;
    let config: setl8_ingestion::supervisor::Config =
        serde_json::from_slice(&std::fs::read(args.get(2).context("CONFIG.json")?)?)?;
    let url = std::env::var("SETL8_DATABASE_URL")?;
    ensure!(
        url == "postgresql://127.0.0.1:55438/setl8_back_local",
        "dedicated test DB"
    );
    let store = Store::connect(&url).await?;
    store.migrate().await?;
    let archive = Archive::new(store);
    archive
        .register(
            stream,
            "market_data",
            &setl8_ingestion::recording_policy("synthetic_test"),
        )
        .await?;
    println!(
        "{}",
        setl8_ingestion::supervisor::run_fixture(archive, run, stream, config).await?
    );
    Ok(())
}
