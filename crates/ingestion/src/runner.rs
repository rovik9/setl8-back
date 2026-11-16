//! Bounded live read-only collection. No account input delivery or trading clock is run here.
use crate::{backoff_ms, catalog, normalize_pending, recording_policy};
use anyhow::{ensure, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_observation::{http_capture, http_client, now_ns, Archive, Capture};
use setl8_storage::Store;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

pub const GMX_HOSTS: [&str; 3] = [
    "https://arbitrum-api.gmxinfra.io",
    "https://arbitrum-api-fallback.gmxinfra.io",
    "https://arbitrum-api-fallback.gmxinfra2.io",
];
pub const HL_INFO: &str = "https://api.hyperliquid.xyz/info";
pub const HL_WS: &str = "wss://api.hyperliquid.xyz/ws";

pub async fn collect_http_once(archive: &Archive, stream: &str, generation: i64) -> Result<Value> {
    let result = collect_http_cycle(archive, stream, generation, 0, true).await?;
    normalize_if_unmanaged(archive, stream).await?;
    Ok(result)
}
async fn collect_http_cycle(
    archive: &Archive,
    stream: &str,
    generation: i64,
    cycle: u64,
    include_metadata: bool,
) -> Result<Value> {
    let client = http_client()?;
    let mut receipts = Vec::new();
    let paths = if include_metadata {
        vec!["/tokens", "/prices/tickers"]
    } else {
        vec!["/prices/tickers"]
    };
    for path in paths {
        for (host_index, host) in GMX_HOSTS.iter().enumerate() {
            if archive.is_stopping() {
                return Ok(json!({"captures":receipts,"stopping":true}));
            }
            let gmx_archive = archive.for_provider("gmx_http");
            let (capture, body) = http_capture(&client, &format!("{host}{path}"), None).await?;
            let success = capture.status == Some(200) && capture.transport_error.is_none();
            let retry = capture.headers["retry-after"].as_str().map(str::to_owned);
            let seq = gmx_archive
                .record(
                    stream,
                    &format!("g{generation}:c{cycle}:{path}:{host_index}"),
                    &capture,
                    &body,
                )
                .await?;
            receipts.push(seq);
            if success {
                break;
            }
            // Do not evade a provider rate-limit by immediately switching hosts.
            if matches!(capture.status, Some(403 | 429)) {
                let delay = backoff_ms(1, retry.as_deref());
                archive
                    .for_provider("gmx_http")
                    .marker(
                        stream,
                        &format!("g{generation}:c{cycle}:backoff:{path}"),
                        "gap",
                        now_ns()?,
                        json!({"reason":"provider_throttle","retry_after_ms":delay.to_string()}),
                    )
                    .await?;
                return Ok(
                    json!({"captures":receipts,"throttled":true,"retry_after_ms":delay.to_string()}),
                );
            }
        }
    }
    if archive.is_stopping() {
        return Ok(json!({"captures":receipts,"stopping":true}));
    }
    // REST retains its transport identity; no account delivery is performed.
    let (capture, body) = http_capture(
        &client,
        HL_INFO,
        Some(json!({"type":"metaAndAssetCtxs","dex":"xyz"})),
    )
    .await?;
    receipts.push(
        archive
            .for_provider("hl_http")
            .record(
                stream,
                &format!("g{generation}:c{cycle}:hl-rest"),
                &capture,
                &body,
            )
            .await?,
    );
    normalize_if_unmanaged(archive, stream).await?;
    Ok(json!({"captures":receipts,"live_admission":"disabled"}))
}

/// Operator-selected capture cadence, with trading admission disabled. The
/// interval is recording configuration, not an evaluator timing/reorder policy.
pub async fn record_http_for(
    archive: &Archive,
    stream: &str,
    seconds: u64,
    interval_ms: u64,
) -> Result<Value> {
    ensure!(
        (1..=if archive.fence.is_some() { 86400 } else { 3600 }).contains(&seconds)
            && (1000..=300000).contains(&interval_ms),
        "bounded duration and explicit recording interval required"
    );
    let generation = archive.begin_session(stream, now_ns()?).await?;
    let started = Instant::now();
    let mut cycles = 0;
    while started.elapsed() < Duration::from_secs(seconds) && !archive.is_stopping() {
        let result = collect_http_cycle(archive, stream, generation, cycles, cycles == 0).await?;
        cycles += 1;
        normalize_if_unmanaged(archive, stream).await?;
        let wait = result["retry_after_ms"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(interval_ms)
            .max(interval_ms);
        operational_sleep(
            archive,
            Duration::from_millis(wait)
                .min(Duration::from_secs(seconds).saturating_sub(started.elapsed())),
        )
        .await;
    }
    Ok(
        json!({"cycles":cycles,"seconds":seconds,"interval_ms":interval_ms.to_string(),"live_admission":"disabled"}),
    )
}

pub async fn record_ws_for(archive: &Archive, stream: &str, seconds: u64) -> Result<Value> {
    record_ws_endpoint(archive, stream, seconds, HL_WS).await
}
async fn record_ws_endpoint(
    archive: &Archive,
    stream: &str,
    seconds: u64,
    endpoint: &str,
) -> Result<Value> {
    if endpoint != HL_WS {
        let policy: Value =
            sqlx::query_scalar("SELECT policy FROM observation_streams WHERE stream=$1")
                .bind(stream)
                .fetch_one(archive.store.pool())
                .await?;
        ensure!(
            policy["purpose"] == "synthetic_test" && endpoint.starts_with("ws://127.0.0.1:"),
            "non-provider WebSocket is restricted to synthetic loopback tests"
        );
    }
    ensure!(
        (1..=if archive.fence.is_some() { 86400 } else { 3600 }).contains(&seconds),
        "bounded capture duration required"
    );
    let start = Instant::now();
    let mut frames = 0_u64;
    let mut reconnects = 0_u32;
    let mut failures = 0_u32;
    let coins: Vec<_> = catalog()?
        .into_iter()
        .filter(|m| m.source == 4)
        .map(|m| m.symbol)
        .collect();
    while start.elapsed() < Duration::from_secs(seconds) && !archive.is_stopping() {
        let generation = archive.begin_session(stream, now_ns()?).await?;
        reconnects += 1;
        let connection = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async_with_config(
                endpoint,
                Some(
                    WebSocketConfig::default()
                        .max_message_size(Some(setl8_observation::MAX_BODY))
                        .max_frame_size(Some(setl8_observation::MAX_BODY)),
                ),
                false,
            ),
        )
        .await;
        let mut socket = match connection {
            Ok(Ok((socket, _))) => socket,
            _ => {
                failures += 1;
                archive
                    .marker(
                        stream,
                        &format!("g{generation}:connect-failed"),
                        "disconnect",
                        now_ns()?,
                        json!({"reason":"websocket_connect_failed"}),
                    )
                    .await?;
                operational_sleep(
                    archive,
                    Duration::from_millis(backoff_ms(failures, None))
                        .min(Duration::from_secs(seconds).saturating_sub(start.elapsed())),
                )
                .await;
                continue;
            }
        };
        let mut subscribed = true;
        for coin in &coins {
            if socket.send(Message::Text(json!({"method":"subscribe","subscription":{"type":"activeAssetCtx","coin":coin}}).to_string().into())).await.is_err() {subscribed=false;break;}
        }
        if !subscribed {
            failures += 1;
            archive
                .marker(
                    stream,
                    &format!("g{generation}:subscribe-disconnect"),
                    "disconnect",
                    now_ns()?,
                    json!({"reason":"subscription_send_failed","coverage":"not_guaranteed"}),
                )
                .await?;
            operational_sleep(
                archive,
                Duration::from_millis(backoff_ms(failures, None))
                    .min(Duration::from_secs(seconds).saturating_sub(start.elapsed())),
            )
            .await;
            continue;
        }
        let mut last_message = Instant::now();
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        let mut frame = 0_u64;
        let deadline =
            tokio::time::sleep(Duration::from_secs(seconds).saturating_sub(start.elapsed()));
        tokio::pin!(deadline);
        loop {
            if archive.is_stopping() {
                let _ = tokio::time::timeout(Duration::from_secs(2), socket.close(None)).await;
                break;
            }
            tokio::select! {
                _=&mut deadline=>{let _=tokio::time::timeout(Duration::from_secs(2),socket.close(None)).await;break;},
                _=tokio::time::sleep(Duration::from_millis(100))=>{if archive.is_stopping(){let _=tokio::time::timeout(Duration::from_secs(2),socket.close(None)).await;break;}},
                _=ping.tick()=>{
                    if last_message.elapsed()>Duration::from_secs(60){break;}
                    if socket.send(Message::Text("{\"method\":\"ping\"}".into())).await.is_err(){break;}
                },
                message=socket.next()=>{
                    let received=now_ns()?;
                    let Some(Ok(message))=message else {break};last_message=Instant::now();
                    match message {
                        Message::Text(text)=>{
                            let body=text.as_bytes();frame+=1;frames+=1;
                            let capture=Capture{kind:"websocket".into(),endpoint:endpoint.into(),request:json!({"subscriptions":coins,"generation":generation.to_string()}),started_ns:received,received_ns:received,status:None,headers:json!({}),body_sha256:digest(body),transport_error:None};
                            archive.record(stream,&format!("g{generation}:frame:{frame}"),&capture,body).await?;failures=0;
                        },
                        Message::Binary(body)=>{
                            frame+=1;
                            let capture=Capture{kind:"websocket_binary".into(),endpoint:endpoint.into(),request:Value::Null,started_ns:received,received_ns:received,status:None,headers:json!({}),body_sha256:digest(&body),transport_error:Some("unsupported binary frame; exact payload archived".into())};
                            archive.record(stream,&format!("g{generation}:binary:{frame}"),&capture,&body).await?;
                        },
                        Message::Close(_)=>break,
                        _=>{}
                    }
                }
            }
        }
        archive.marker(stream,&format!("g{generation}:disconnect"),"disconnect",now_ns()?,json!({"last_frame":frame.to_string(),"coverage":"unrecoverable_websocket_interval"})).await?;
        normalize_if_unmanaged(archive, stream).await?;
        if start.elapsed() < Duration::from_secs(seconds) {
            failures += 1;
            operational_sleep(
                archive,
                Duration::from_millis(backoff_ms(failures, None))
                    .min(Duration::from_secs(seconds).saturating_sub(start.elapsed())),
            )
            .await;
        }
    }
    normalize_if_unmanaged(archive, stream).await?;
    Ok(json!({"frames":frames,"sessions":reconnects,"seconds":seconds,"live_admission":"disabled"}))
}
async fn operational_sleep(archive: &Archive, duration: Duration) {
    let until = Instant::now() + duration;
    while Instant::now() < until && !archive.is_stopping() {
        tokio::time::sleep(
            Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())),
        )
        .await;
    }
}
async fn normalize_if_unmanaged(archive: &Archive, stream: &str) -> Result<()> {
    if archive.fence.is_none() {
        normalize_pending(archive, stream).await?;
    }
    Ok(())
}
pub async fn initialize(store: Store, stream: &str) -> Result<Archive> {
    let archive = Archive::new(store);
    archive
        .register(stream, "market_data", &recording_policy("live_record_only"))
        .await?;
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "dedicated PostgreSQL and synthetic local WebSocket server"]
    async fn websocket_disconnect_reconnect_archives_frames_and_gaps() {
        let url = std::env::var("SETL8_TEST_DATABASE_URL").unwrap();
        assert_eq!(url, "postgresql://127.0.0.1:55438/setl8_back_local");
        let store = Store::connect(&url).await.unwrap();
        store.migrate().await.unwrap();
        let archive = Archive::new(store);
        let stream = format!("ws-fixture-{}", now_ns().unwrap());
        archive
            .register(&stream, "market_data", &recording_policy("synthetic_test"))
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut early = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let _ = early.close(None).await;
            for _ in 0..2 {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
                for _ in 0..12 {
                    let _ = socket.next().await;
                }
                socket
                    .send(Message::Text(
                        "{\"channel\":\"fixture-only\",\"data\":\"retained\"}".into(),
                    ))
                    .await
                    .unwrap();
                let _ = socket.close(None).await;
            }
        });
        let result = record_ws_endpoint(&archive, &stream, 5, &endpoint)
            .await
            .unwrap();
        assert!(result["frames"].as_u64().unwrap() >= 2);
        let gaps:i64=sqlx::query_scalar("SELECT count(*) FROM raw_observations WHERE stream=$1 AND envelope->>'kind'='disconnect'").bind(&stream).fetch_one(archive.store.pool()).await.unwrap();
        assert!(gaps >= 2);
        let frames:i64=sqlx::query_scalar("SELECT count(*) FROM raw_observations WHERE stream=$1 AND envelope->>'kind'='websocket'").bind(&stream).fetch_one(archive.store.pool()).await.unwrap();
        assert!(frames >= 2);
        task.abort();
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    #[ignore = "dedicated PostgreSQL and continuous synthetic local WebSocket"]
    async fn continuous_messages_do_not_starve_graceful_stop() {
        let store = Store::connect(&std::env::var("SETL8_TEST_DATABASE_URL").unwrap())
            .await
            .unwrap();
        store.migrate().await.unwrap();
        let archive = Archive::new(store);
        let stream = format!("ws-stop-fixture-{}", now_ns().unwrap());
        archive
            .register(&stream, "market_data", &recording_policy("synthetic_test"))
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            for _ in 0..12 {
                let _ = socket.next().await;
            }
            loop {
                if socket
                    .send(Message::Text("{\"channel\":\"fixture-only\"}".into()))
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        let a = archive.clone();
        let name = stream.clone();
        let job = tokio::spawn(async move { record_ws_endpoint(&a, &name, 30, &endpoint).await });
        tokio::time::sleep(Duration::from_millis(150)).await;
        archive
            .stopping
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let result = tokio::time::timeout(Duration::from_secs(3), job)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(result["frames"].as_u64().unwrap() > 0);
        server.abort();
    }
}
