//! Controlled operational failures and synthetic responses; no live provider calls.
use anyhow::Result;
use serde_json::{json, Value};
use setl8_ingestion::{normalize_batch, operations, recording_policy, report, supervisor};
use setl8_observation::{lease, now_ns, Archive, Capture};
use setl8_storage::Store;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
fn capture(time: u64, price: &str) -> (Capture, Vec<u8>) {
    let body = serde_json::to_vec(
        &json!({"channel":"activeAssetCtx","data":{"coin":"xyz:AAPL","ctx":{"oraclePx":price}}}),
    )
    .unwrap();
    (
        Capture {
            kind: "websocket".into(),
            endpoint: "wss://api.hyperliquid.xyz/ws".into(),
            request: json!({"synthetic_fixture":true}),
            started_ns: time,
            received_ns: time,
            status: None,
            headers: json!({}),
            body_sha256: setl8_common::digest(&body),
            transport_error: None,
        },
        body,
    )
}
async fn archive() -> Archive {
    let url = std::env::var("SETL8_TEST_DATABASE_URL").unwrap();
    assert_eq!(url, "postgresql://127.0.0.1:55438/setl8_back_local");
    let store = Store::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    Archive::new(store)
}
fn copy_files(source: &Path, target: &Path) -> Result<()> {
    std::fs::create_dir(target)?;
    for f in std::fs::read_dir(source)? {
        let f = f?;
        std::fs::copy(f.path(), target.join(f.file_name()))?;
    }
    Ok(())
}
#[test]
fn operational_bounds_are_explicit() {
    let mut c = supervisor::Config::default();
    assert!(c.validate().is_ok());
    c.max_backlog = 0;
    assert!(c.validate().is_err());
    c = supervisor::Config::default();
    c.heartbeat_ms = 30000;
    assert!(c.validate().is_err());
    assert!(operations::page_limit(0).is_err());
    assert!(operations::page_limit(101).is_err());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "dedicated PostgreSQL, synthetic capture and local archive corruption fixtures"]
async fn leases_backpressure_recovery_reports_and_archive_integrity() -> Result<()> {
    let base = archive().await;
    let id = now_ns()?.to_string();
    let stream = format!("m3-lease-{id}");
    let run = format!("m3-run-{id}");
    base.register(&stream, "market_data", &recording_policy("synthetic_test"))
        .await?;
    let config = json!({"fixture":"lease-and-backpressure"});
    let f = lease::acquire(&base.store, &run, &stream, &config, "holder-a", 1000, 8).await?;
    let a = base.managed(f.clone()).for_provider("hl_ws");
    assert!(
        lease::acquire(&base.store, &run, &stream, &config, "holder-b", 1000, 8)
            .await
            .is_err()
    );
    let now = now_ns()?;
    let (c, b) = capture(now, "100");
    assert!(base.record(&stream, "unfenced", &c, &b).await.is_err());
    let seq = a.record(&stream, "acknowledged", &c, &b).await?;
    assert_eq!(seq, 1);
    assert_eq!(a.record(&stream, "acknowledged", &c, &b).await?, 1);
    // Expiry/restart preserves the acknowledged raw prefix and rejects the old epoch.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let f2 = lease::acquire(&base.store, &run, &stream, &config, "holder-b", 30000, 8).await?;
    let a2 = base.managed(f2.clone()).for_provider("hl_ws");
    assert_eq!(f2.epoch, f.epoch + 1);
    assert!(a.record(&stream, "stale-writer", &c, &b).await.is_err());
    assert!(normalize_batch(&a, &stream, 1).await.is_err());
    assert!(lease::finish(&base.store, &stream, &f, "stopped", "stale")
        .await
        .is_err());
    assert_eq!(a2.get(&stream, 1).await?.body, b);
    assert_eq!(normalize_batch(&a2, &stream, 1).await?, (1, 1));
    // Same provider time is absent; receive-time samples remain explicit. Equal
    // receives with changed values let the measurement conflict counter be checked.
    for i in 0..8 {
        let (c, b) = capture(now + 1, "101");
        a2.record(&stream, &format!("queued-{i}"), &c, &b).await?;
    }
    let pending_a = a2.clone();
    let pending_s = stream.clone();
    let (c, b) = capture(now + 1, "102");
    let pending = tokio::spawn(async move {
        pending_a
            .record(&pending_s, "blocked-pending", &c, &b)
            .await
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!pending.is_finished());
    normalize_batch(&a2, &stream, 2).await?;
    pending.await??;
    while normalize_batch(&a2, &stream, 3).await?.1 > 0 {}
    let measurement = report::measurement(&base.store, &stream).await?;
    assert_eq!(measurement["purpose"], "synthetic_test");
    assert_eq!(measurement["capture_to_normalization_lag"]["count"], "10");
    let m = &measurement["markets"][0];
    assert!(m["provider_to_receive_lag"].is_null());
    assert_eq!(m["same_time_conflicts"], "1");
    assert_eq!(m["observations"], "10");
    let health = operations::health(&base.store, &run).await?;
    assert_eq!(health["owns_stream"], true);
    assert_eq!(health["backlog"], "0");
    assert_eq!(health["trading_ready"], false);
    let page = operations::events(&base.store, &run, 0, 1).await?;
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    let next = page["next_after"].as_i64().unwrap();
    let second = operations::events(&base.store, &run, next, 1).await?;
    assert!(second["rows"][0]["event_id"].as_i64().unwrap() > next);
    assert!(operations::runs(&base.store, "", 101).await.is_err());
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/m3-tests/{id}"));
    std::fs::create_dir_all(&path)?;
    let exported = path.join("archive");
    let result = a2.export_stream(&stream, &exported).await?;
    assert_eq!(result["through"], "10");
    let expected = result["manifest_sha256"].as_str().unwrap();
    assert!(setl8_observation::export::verify(&exported, Some(expected)).is_ok());
    assert!(setl8_observation::export::verify(&exported, Some(&"0".repeat(64))).is_err());
    let corrupt = path.join("corrupt");
    copy_files(&exported, &corrupt)?;
    let blob = std::fs::read_dir(&corrupt)?
        .map(|f| f.unwrap().path())
        .find(|p| p.extension().is_some_and(|s| s == "bin"))
        .unwrap();
    std::fs::write(blob, b"corrupt fixture")?;
    assert!(setl8_observation::export::verify(&corrupt, None).is_err());
    let incomplete = path.join("incomplete");
    std::fs::create_dir(&incomplete)?;
    std::fs::copy(
        exported.join("manifest.json"),
        incomplete.join("manifest.json"),
    )?;
    assert!(setl8_observation::export::verify(&incomplete, None).is_err());
    let envelope = path.join("bad-envelope");
    copy_files(&exported, &envelope)?;
    let lines = std::fs::read_to_string(envelope.join("captures.jsonl"))?;
    let mut first: Value = serde_json::from_str(lines.lines().next().unwrap())?;
    first["capture"]["received_ns"] = json!((now + 99).to_string());
    let replacement =
        serde_json::to_string(&first)? + "\n" + &lines[lines.find('\n').unwrap() + 1..];
    std::fs::write(envelope.join("captures.jsonl"), replacement)?;
    assert!(setl8_observation::export::verify(&envelope, None).is_err());
    lease::finish(&base.store, &stream, &f2, "stopped", "fixture_complete").await?;
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "dedicated PostgreSQL, bounded synthetic supervisor; no live endpoints"]
async fn supervised_stop_and_duplicate_owner_are_observable() -> Result<()> {
    let a = archive().await;
    let id = now_ns()?.to_string();
    let stream = format!("m3-supervised-{id}");
    let run = format!("m3-supervised-run-{id}");
    a.register(&stream, "market_data", &recording_policy("synthetic_test"))
        .await?;
    let c = supervisor::Config {
        duration_secs: 10,
        http_interval_ms: 1000,
        lease_ms: 10000,
        heartbeat_ms: 200,
        max_backlog: 8,
        normalization_batch: 2,
        normalization_interval_ms: 100,
        shutdown_grace_ms: 2000,
    };
    let aa = a.clone();
    let rr = run.clone();
    let ss = stream.clone();
    let cc = c.clone();
    let job = tokio::spawn(async move { supervisor::run_fixture(aa, &rr, &ss, cc).await });
    for _ in 0..50 {
        if operations::health(&a.store, &run).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(supervisor::run_fixture(a.clone(), &run, &stream, c)
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(350)).await;
    let health = operations::health(&a.store, &run).await?;
    assert_eq!(health["owns_stream"], true);
    assert_eq!(health["recorder_heartbeat_recent"], true);
    for command in ["status", "metrics"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_setl8-ingestion"))
            .args([command, &run])
            .env(
                "SETL8_DATABASE_URL",
                "postgresql://127.0.0.1:55438/setl8_back_local",
            )
            .output()?;
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(value["owns_stream"], true);
        assert!(value["ownership"]["epoch"].is_string());
    }

    sqlx::query("UPDATE recorder_runs SET stop_requested=true WHERE run_id=$1")
        .bind(&run)
        .execute(a.store.pool())
        .await?;
    let result = tokio::time::timeout(Duration::from_secs(5), job).await???;
    assert_eq!(result["state"], "stopped");
    assert_eq!(
        operations::health(&a.store, &run).await?["owns_stream"],
        false
    );
    let report = report::measurement(&a.store, &stream).await?;
    assert_eq!(report["live_admission"], "disabled");
    assert!(
        report["throttle_responses"]
            .as_str()
            .unwrap()
            .parse::<u64>()?
            > 0
    );
    Ok(())
}

#[test]
fn operator_metadata_keeps_wide_ids_and_canonical_payloads_exact() {
    let mut v = json!({"epoch":9007199254740993_u64,"decoded_effect":{"input":{"type":"phase_started","phase":2}},"config":{"heartbeat_ms":2000}});
    operations::exact_metadata(&mut v);
    assert_eq!(v["epoch"], "9007199254740993");
    assert_eq!(v["decoded_effect"]["input"]["phase"], 2);
    assert_eq!(v["config"]["heartbeat_ms"], 2000);
}
