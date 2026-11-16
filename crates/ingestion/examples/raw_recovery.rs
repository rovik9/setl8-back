//! Local synthetic raw-capture crash drill; never contacts a price provider.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_ingestion::{catalog, normalize, normalize_pending, recording_policy, Normalization};
use setl8_observation::{now_ns, Archive, Capture};
use setl8_storage::Store;

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::var("SETL8_TEST_DATABASE_URL")?;
    ensure!(
        url == "postgresql://127.0.0.1:55438/setl8_back_local",
        "dedicated database required"
    );
    let store = Store::connect(&url).await?;
    store.migrate().await?;
    let archive = Archive::new(store.clone());
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "seed" {
        let time = now_ns()?;
        let stream = format!("raw-crash-{time}");
        archive
            .register(&stream, "market_data", &recording_policy("synthetic_test"))
            .await?;
        let markets = catalog()?;
        let mut hashes = Vec::new();
        let bodies=[json!({"tokens":markets.iter().filter(|m|m.source==2).map(|m|json!({"symbol":m.symbol,"address":format!("0x{:040x}",m.market+1),"decimals":8})).collect::<Vec<_>>()}),
            json!(markets.iter().filter(|m|m.source==2).map(|m|json!({"tokenSymbol":m.symbol,"tokenAddress":format!("0x{:040x}",m.market+1),"minPrice":"11000000000000000000000","maxPrice":"11000000000000000000000","updatedAt":time/1_000_000})).collect::<Vec<_>>())];
        for (i, body) in bodies.iter().enumerate() {
            let bytes = serde_json::to_vec(body)?;
            let hash = digest(&bytes);
            hashes.push(hash.clone());
            let capture = Capture {
                kind: "http".into(),
                endpoint: format!(
                    "https://arbitrum-api.gmxinfra.io{}",
                    if i == 0 { "/tokens" } else { "/prices/tickers" }
                ),
                request: Value::Null,
                started_ns: time,
                received_ns: time,
                status: Some(200),
                headers: json!({"fixture":"synthetic_crash_drill"}),
                body_sha256: hash,
                transport_error: None,
            };
            archive
                .record(&stream, &format!("seed-{i}"), &capture, &bytes)
                .await?;
        }
        let state = json!({"stream":stream,"hashes":hashes,"scope":"synthetic raw capture, no live provider"});
        std::fs::write(
            ".local/m2-raw-drill-state.json",
            serde_json::to_vec_pretty(&state)?,
        )?;
        println!("{state}");
    } else {
        ensure!(mode == "verify", "seed|verify required");
        let state: Value =
            serde_json::from_slice(&std::fs::read(".local/m2-raw-drill-state.json")?)?;
        let stream = state["stream"].as_str().unwrap();
        let meta = archive.get(stream, 1).await?;
        let price = archive.get(stream, 2).await?;
        ensure!(
            meta.capture.body_sha256 == state["hashes"][0]
                && price.capture.body_sha256 == state["hashes"][1],
            "acknowledged raw data changed/lost"
        );
        let expected = normalize(&price, Some(&meta))?;
        normalize_pending(&archive, stream).await?;
        ensure!(
            normalize_pending(&archive, stream).await? == 2,
            "normalization retry changed cursor"
        );
        let result: Value = sqlx::query_scalar(
            "SELECT result FROM normalization_results WHERE stream=$1 AND capture_seq=2",
        )
        .bind(stream)
        .fetch_one(store.pool())
        .await?;
        ensure!(
            serde_json::from_value::<Normalization>(result.clone())? == expected,
            "normalization replay differs"
        );
        let out = json!({"stream":stream,"raw_acknowledgments_survived":true,"normalized_samples":expected.samples.len(),"normalization_replay_equal":true,"cursor":2,"result_sha256":digest(&serde_json::to_vec(&result)?),"scope":"synthetic raw capture and dedicated local PostgreSQL abrupt restart"});
        std::fs::write(".local/m2-raw-drill.json", serde_json::to_vec_pretty(&out)?)?;
        println!("{out}");
    }
    Ok(())
}
