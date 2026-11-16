//! Synthetic adapter envelopes and dedicated local database tests, not live-provider evidence.
#[path = "../../../tools/test_database.rs"]
mod test_database;
use ed25519_dalek::SigningKey;
use rand_core::OsRng;
use serde_json::{json, Value};
use setl8_common::*;
use setl8_ingestion::{delivery::*, *};
use setl8_observation::{Archive, Capture, Recorded};
use setl8_storage::Store;
const T: u64 = 1_791_813_600_000_000_000;
fn record(seq: i64, path: &str, body: Value, recv: u64) -> Recorded {
    let body = serde_json::to_vec(&body).unwrap();
    Recorded {
        seq,
        capture: Capture {
            kind: if path.starts_with("wss") {
                "websocket"
            } else {
                "http"
            }
            .into(),
            endpoint: path.into(),
            request: if path.ends_with("/info") {
                json!({"type":"metaAndAssetCtxs","dex":"xyz"})
            } else {
                Value::Null
            },
            started_ns: recv - 1,
            received_ns: recv,
            status: if path.starts_with("wss") {
                None
            } else {
                Some(200)
            },
            headers: json!({}),
            body_sha256: digest(&body),
            transport_error: None,
        },
        body,
    }
}
fn metadata() -> Recorded {
    record(
        1,
        "https://arbitrum-api.gmxinfra.io/tokens",
        json!({"tokens":catalog().unwrap().iter().filter(|m|m.source==2).map(|m|json!({"address":format!("0x{:040x}",m.market+1),"symbol":m.symbol,"decimals":8})).collect::<Vec<_>>()}),
        T,
    )
}
fn ticks(seq: i64, updated: u64) -> Recorded {
    record(seq,"https://arbitrum-api.gmxinfra.io/prices/tickers",json!(catalog().unwrap().iter().filter(|m|m.source==2).map(|m|json!({"tokenAddress":format!("0x{:040x}",m.market+1),"tokenSymbol":m.symbol,"minPrice":"11000000000000000000000","maxPrice":"11000000000000000000000","updatedAt":updated,"timestamp":1})).collect::<Vec<_>>()),T+1_000_000)
}
#[test]
fn source_catalog_and_exact_integer_normalization() {
    let markets = catalog().unwrap();
    assert_eq!(markets.len(), 21);
    assert_eq!(markets.iter().filter(|m| m.source == 2).count(), 9);
    let out = normalize(&ticks(2, T / 1_000_000), Some(&metadata())).unwrap();
    assert!(out.issues.is_empty());
    assert_eq!(out.samples.len(), 9);
    assert_eq!(out.samples[0].value_e18, 1_100_000_000_000_000_000);
    assert_eq!(out.samples[0].source_ns, T);
    assert_eq!(out.samples[0].provider_time_ns, Some(T.to_string()));
    assert_eq!(gmx_e18("1", "2", 12).unwrap(), 1);
    assert_eq!(gmx_e18("1", "2", 18).unwrap(), 1_500_000);
    for bad in ["-1", "1e3", "NaN", "1.", ".1", "1.0000000000000000001"] {
        assert!(decimal_e18(bad).is_err());
    }
    assert!(gmx_e18(&u128::MAX.to_string(), &u128::MAX.to_string(), 18).is_err());
    assert!(gmx_e18("2", "1", 8).is_err());
    assert_eq!(
        decimal_e18("100.123456789012345678").unwrap(),
        100_123_456_789_012_345_678
    );
    let mut hl = record(
        3,
        "wss://api.hyperliquid.xyz/ws",
        json!({"channel":"activeAssetCtx","data":{"coin":"xyz:AAPL","ctx":{"oraclePx":"100.123456789012345678","markPx":"999","midPx":"888"}}}),
        T + 999,
    );
    let s = normalize(&hl, None).unwrap().samples.remove(0);
    assert_eq!(s.value_e18, 100_123_456_789_012_345_678);
    assert_eq!(s.source_ns, T + 999);
    assert_eq!(s.provider_time_ns, None);
    hl.body = serde_json::to_vec(
        &json!({"channel":"activeAssetCtx","data":{"coin":"xyz:AAPL","ctx":{"oraclePx":100.5}}}),
    )
    .unwrap();
    assert!(normalize(&hl, None).is_err());
    let mut bad = metadata();
    bad.body=serde_json::to_vec(&json!({"tokens":[{"address":"0x0000000000000000000000000000000000000001","symbol":"ETH","decimals":8}]})).unwrap();
    assert!(!normalize(&ticks(2, T / 1_000_000), Some(&bad))
        .unwrap()
        .issues
        .is_empty());
    assert_eq!(backoff_ms(10, None), 256_000);
    assert_eq!(backoff_ms(1, Some("9999")), 300_000);
}
async fn db() -> Store {
    test_database::store().await
}
fn config() -> AccountConfig {
    let key = SigningKey::generate(&mut OsRng);
    let m = catalog().unwrap().remove(0);
    AccountConfig {
        version: 1,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account: key.verifying_key().to_bytes(),
            trader: key.verifying_key().to_bytes(),
            challenge_id: 0,
            size_micro: 100_000_000_000,
            phase: 2,
            tier_index: 8,
            opened_time: (T / 1_000_000_000) as i64,
        },
        rules: Rules {
            ruleset_version: 1,
            leverage_x: [50; 8],
            holding_fee_e6: [0; 8],
            commission_e6: [0; 8],
            markets: vec![Market {
                id: m.market,
                class: 6,
                source: 2,
                feed_id: hex::decode(m.feed_id).unwrap().try_into().unwrap(),
                max_age_secs: 15,
                status: 1,
                qty_step: 1,
                qty_min: 1,
                max_notional_micro: 1_000_000_000_000_000,
                sessions: vec![(0, 10080)],
                half_spread_e6: 30,
            }],
        },
    }
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL"]
async fn raw_archive_dedup_normalizer_recovery_and_atomic_test_delivery() {
    let store = db().await;
    let c = config();
    let account = hex::encode(c.params.account);
    let stream = format!("test-{account}");
    store.register(&c).await.unwrap();
    let archive = Archive::new(store.clone());
    archive
        .register(&stream, "market_data", &recording_policy("synthetic_test"))
        .await
        .unwrap();
    let records = [
        metadata(),
        ticks(2, T / 1_000_000),
        ticks(3, T / 1_000_000),
        ticks(4, T / 1_000_000 - 1),
    ];
    for (i, r) in records.iter().enumerate() {
        assert_eq!(
            archive
                .record(&stream, &format!("raw-{i}"), &r.capture, &r.body)
                .await
                .unwrap(),
            i as i64 + 1
        );
    }
    assert_eq!(
        archive
            .record(&stream, "raw-1", &records[1].capture, &records[1].body)
            .await
            .unwrap(),
        2
    );
    assert_eq!(normalize_pending(&archive, &stream).await.unwrap(), 4);
    assert_eq!(normalize_pending(&archive, &stream).await.unwrap(), 4);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM market_samples WHERE stream=$1")
        .bind(&stream)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 18);
    register_test_delivery(&store, &account, &stream)
        .await
        .unwrap();
    assert!(deliver_next(&store, &account).await.unwrap());
    // Force a failed delivery transaction after it allocated the account input.
    let key = format!("market:{stream}:2:0");
    sqlx::query(
        "INSERT INTO observation_deliveries(account,evidence_key,decision) VALUES($1,$2,'{}')",
    )
    .bind(&account)
    .bind(key)
    .execute(store.pool())
    .await
    .unwrap();
    assert!(deliver_next(&store, &account).await.is_err());
    assert!(store.inputs(&account).await.unwrap().is_empty());
    // Immutable evidence cannot be removed as a recovery shortcut; use a new origin
    // to exercise the successful path after demonstrating rollback.
    let c2 = config();
    let a2 = hex::encode(c2.params.account);
    store.register(&c2).await.unwrap();
    register_test_delivery(&store, &a2, &stream).await.unwrap();
    for _ in 0..4 {
        assert!(deliver_next(&store, &a2).await.unwrap());
    }
    assert!(deliver_next(&store, &a2).await.is_err());
    let inputs = store.inputs(&a2).await.unwrap();
    assert_eq!(inputs.len(), 2);
    assert!(matches!(inputs[0].event, Input::Sample { .. }));
    assert!(matches!(inputs[1].event, Input::Gap { .. }));
    let view = setl8_execution::run_once(store.clone(), a2.clone(), "market-test".into(), 30000)
        .await
        .unwrap();
    assert_eq!(
        view,
        setl8_execution::verify_recovery(store.clone(), a2)
            .await
            .unwrap()
    );
    assert!(
        sqlx::query("UPDATE raw_blobs SET body='bad' WHERE sha256=$1")
            .bind(&records[1].capture.body_sha256)
            .execute(store.pool())
            .await
            .is_err()
    );
    let live = format!("live-{account}");
    archive
        .register(&live, "market_data", &recording_policy("live_record_only"))
        .await
        .unwrap();
    assert!(register_test_delivery(&store, &account, &live)
        .await
        .is_err());
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL"]
async fn session_gaps_parse_failure_and_same_timestamp_conflict_are_preserved() {
    let store = db().await;
    let c = config();
    let account = hex::encode(c.params.account);
    let stream = format!("gaps-{account}");
    let archive = Archive::new(store.clone());
    archive
        .register(&stream, "market_data", &recording_policy("synthetic_test"))
        .await
        .unwrap();
    assert_eq!(archive.begin_session(&stream, T).await.unwrap(), 1);
    assert_eq!(archive.begin_session(&stream, T + 1).await.unwrap(), 2);
    let record = record(
        3,
        "https://arbitrum-api.gmxinfra.io/prices/tickers",
        json!({"malformed":true}),
        T + 2,
    );
    archive
        .record(&stream, "bad-json-shape", &record.capture, &record.body)
        .await
        .unwrap();
    normalize_pending(&archive, &stream).await.unwrap();
    let results: Vec<Value> = sqlx::query_scalar(
        "SELECT result FROM normalization_results WHERE stream=$1 ORDER BY capture_seq",
    )
    .bind(&stream)
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r["transport_gap"] == true));
    assert!(archive
        .register(
            &stream,
            "market_data",
            &recording_policy("different_policy")
        )
        .await
        .is_err());
}
