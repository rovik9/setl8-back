//! Foreground local supervisor. SQL is both the durable queue and lease authority.
use crate::{normalize_batch, runner};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_observation::{lease, now_ns, Archive};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub duration_secs: u64,
    pub http_interval_ms: u64,
    pub lease_ms: i64,
    pub heartbeat_ms: u64,
    pub max_backlog: i64,
    pub normalization_batch: usize,
    pub normalization_interval_ms: u64,
    pub shutdown_grace_ms: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            duration_secs: 3600,
            http_interval_ms: 5000,
            lease_ms: 30000,
            heartbeat_ms: 2000,
            max_backlog: 1024,
            normalization_batch: 32,
            normalization_interval_ms: 200,
            shutdown_grace_ms: 20000,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=86400).contains(&self.duration_secs)
                && (1000..=300000).contains(&self.http_interval_ms),
            "invalid operational duration/cadence"
        );
        ensure!(
            (10000..=120000).contains(&self.lease_ms)
                && self.heartbeat_ms >= 100
                && self.heartbeat_ms < i64::try_into(self.lease_ms / 3)?,
            "invalid lease/heartbeat"
        );
        ensure!(
            (8..=100000).contains(&self.max_backlog)
                && (1..=256).contains(&self.normalization_batch)
                && (20..=5000).contains(&self.normalization_interval_ms),
            "invalid bounded backlog/batch"
        );
        ensure!(
            (1000..=30000).contains(&self.shutdown_grace_ms),
            "invalid shutdown grace"
        );
        Ok(())
    }
}
pub async fn run(archive: Archive, run_id: &str, stream: &str, config: Config) -> Result<Value> {
    run_inner(archive, run_id, stream, config, false).await
}
pub async fn run_fixture(
    archive: Archive,
    run_id: &str,
    stream: &str,
    config: Config,
) -> Result<Value> {
    run_inner(archive, run_id, stream, config, true).await
}
async fn run_inner(
    archive: Archive,
    run_id: &str,
    stream: &str,
    config: Config,
    fixture: bool,
) -> Result<Value> {
    config.validate()?;
    let policy: Value =
        sqlx::query_scalar("SELECT policy FROM observation_streams WHERE stream=$1")
            .bind(stream)
            .fetch_one(archive.store.pool())
            .await?;
    ensure!(
        policy["purpose"]
            == if fixture {
                "synthetic_test"
            } else {
                "live_record_only"
            },
        "supervisor source-purpose mismatch"
    );
    let holder = format!("pid:{}:{}", std::process::id(), now_ns()?);
    let fence = lease::acquire(
        &archive.store,
        run_id,
        stream,
        &serde_json::to_value(&config)?,
        &holder,
        config.lease_ms,
        config.max_backlog,
    )
    .await?;
    let archive = archive.managed(fence.clone());
    eprintln!(
        "{}",
        json!({"event":"ownership_acquired","run_id":run_id,"stream":stream,"epoch":fence.epoch.to_string(),"application_queue_capacity":0,"max_pending_capture_slots":2})
    );
    let mut jobs = JoinSet::new();
    for ws in [false, true] {
        let a = archive.clone();
        let s = stream.to_owned();
        let c = config.clone();
        jobs.spawn(async move {
            if fixture {
                return fixture_producer(&a, &s, c.duration_secs, ws).await;
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(c.duration_secs) && !a.is_stopping() {
                let seconds = remaining_seconds(c.duration_secs, start.elapsed());
                if seconds == 0 {
                    break;
                }
                if ws {
                    runner::record_ws_for(&a.for_provider("hl_ws"), &s, seconds).await?;
                } else {
                    runner::record_http_for(
                        &a.for_provider("gmx_http"),
                        &s,
                        seconds,
                        c.http_interval_ms,
                    )
                    .await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
    }
    // Acknowledged backlog is resumed from SQL regardless of which earlier process captured it.
    let a = archive.clone();
    let s = stream.to_owned();
    let c = config.clone();
    jobs.spawn(async move {
        while !a.is_stopping(){
            let (cursor,count)=normalize_batch(&a,&s,c.normalization_batch).await?;
            if count>0 {eprintln!("{}",json!({"event":"normalization_progress","run_id":a.fence.as_ref().unwrap().run_id,"epoch":a.fence.as_ref().unwrap().epoch,"stream":s,"through":cursor.to_string(),"count":count}));}
            tokio::time::sleep(Duration::from_millis(c.normalization_interval_ms)).await;
        }
        Ok::<_,anyhow::Error>(())
    });
    let started = Instant::now();
    let mut heartbeat = tokio::time::interval(Duration::from_millis(config.heartbeat_ms));
    let mut reason = "duration_complete";
    let mut blocked = false;
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            _=&mut signal=>{reason="operator_signal";break;},
            _=heartbeat.tick()=>{
                crate::operations::heartbeat(run_id,fence.epoch,"running")?;
                match lease::renew(&archive.store,stream,&fence,config.lease_ms).await {
                    Ok(true)=>{reason="operator_stop";break;},
                    Ok(false)=>{},
                    Err(_)=>{reason="ownership_or_storage_unavailable";blocked=true;break;}
                }
                if started.elapsed()>=Duration::from_secs(config.duration_secs){break;}
            },
            result=jobs.join_next(),if !jobs.is_empty()=>{
                if !matches!(result,Some(Ok(Ok(())))) {reason="provider_task_storage_or_transport_failure";blocked=true;break;}
                if jobs.is_empty(){break;}
            }
        }
    }
    archive.stopping.store(true, Ordering::SeqCst);
    let _ = lease::local_event(
        run_id,
        fence.epoch,
        "shutdown_started",
        json!({"reason":reason,"blocked":blocked}),
    );
    eprintln!(
        "{}",
        json!({"event":"shutdown_started","run_id":run_id,"epoch":fence.epoch,"reason":reason,"uncommitted_data_durable":false})
    );
    // Keep renewing during graceful transport completion; never renew an expired/stolen lease.
    let deadline = Instant::now() + Duration::from_millis(config.shutdown_grace_ms);
    while !jobs.is_empty() && Instant::now() < deadline {
        tokio::select! {
            _=heartbeat.tick()=>{if lease::renew(&archive.store,stream,&fence,config.lease_ms).await.is_err(){blocked=true;reason="ownership_or_storage_unavailable";break;}},
            result=jobs.join_next()=>{if !matches!(result,Some(Ok(Ok(())))){blocked=true;reason="shutdown_transport_or_storage_failure";}},
            _=tokio::time::sleep(deadline.saturating_duration_since(Instant::now()))=>break,
        }
    }
    let forced = !jobs.is_empty();
    jobs.abort_all();
    while jobs.join_next().await.is_some() {}
    if forced {
        reason = "shutdown_cancelled_inflight_unknown_coverage";
    }
    let final_result=async {
        archive.marker(stream,&format!("run:{}:{}:stop",run_id,fence.epoch),"gap",now_ns()?,json!({"reason":reason,"forced":forced,"coverage":"unknown_for_unacknowledged_transport_data"})).await?;
        // A bounded drain leaves any excess backlog recoverable for the next process.
        // A time budget also bounds a graceful drain under slow storage. An
        // interrupted transaction leaves its actual committed cursor authoritative.
        match tokio::time::timeout(Duration::from_millis(config.heartbeat_ms.min(2000)),normalize_batch(&archive,stream,256)).await {
            Ok(result)=>{result?;},
            Err(_)=>{let _=lease::local_event(run_id,fence.epoch,"normalization_drain_budget_exhausted",json!({"acknowledged_backlog":"resume_from_SQL"}));}
        }
        lease::finish(&archive.store,stream,&fence,if blocked{"blocked"}else{"stopped"},reason).await?;
        Ok::<_,anyhow::Error>(())
    }.await;
    if final_result.is_err() {
        eprintln!(
            "{}",
            json!({"event":"storage_or_ownership_failure","run_id":run_id,"epoch":fence.epoch,"durable_shutdown_recorded":false,"acknowledged_prefix":"query_database_after_recovery"})
        );
    }
    crate::operations::heartbeat(
        run_id,
        fence.epoch,
        if final_result.is_ok() {
            "stopped"
        } else {
            "unknown_storage_or_ownership"
        },
    )?;
    let _ = lease::local_event(
        run_id,
        fence.epoch,
        "shutdown_result",
        json!({"durable_shutdown_recorded":final_result.is_ok(),"reason":reason,"forced":forced}),
    );
    final_result?;
    ensure!(!blocked, "recorder stopped blocked: {reason}");
    Ok(
        json!({"run_id":run_id,"epoch":fence.epoch.to_string(),"state":"stopped","reason":reason,"forced_transport_cancellation":forced,"live_admission":"disabled"}),
    )
}

// Controlled failure fixture entry point, never selected by the live CLI. Its
// immutable stream purpose and each synthetic request label retain that scope.
async fn fixture_producer(
    archive: &Archive,
    stream: &str,
    seconds: u64,
    prices: bool,
) -> Result<()> {
    use setl8_common::digest;
    use setl8_observation::Capture;
    let a = archive.for_provider(if prices { "hl_ws" } else { "gmx_http" });
    let generation = a.begin_session(stream, now_ns()?).await?;
    let start = Instant::now();
    let mut count = 0_u64;
    while start.elapsed() < Duration::from_secs(seconds) && !a.is_stopping() {
        count += 1;
        let received = now_ns()?;
        let body = if prices {
            serde_json::to_vec(
                &json!({"channel":"activeAssetCtx","data":{"coin":"xyz:AAPL","ctx":{"oraclePx":if count.is_multiple_of(2){"100"}else{"101"}}}}),
            )?
        } else {
            b"synthetic transport-error fixture; not a provider response".to_vec()
        };
        let capture = Capture {
            kind: if prices { "websocket" } else { "http" }.into(),
            endpoint: if prices {
                runner::HL_WS
            } else {
                "synthetic:controlled-http"
            }
            .into(),
            request: json!({"synthetic_fixture":true}),
            started_ns: received,
            received_ns: received,
            status: if prices { None } else { Some(429) },
            headers: json!({}),
            body_sha256: digest(&body),
            transport_error: None,
        };
        a.record(
            stream,
            &format!("fixture:{generation}:{count}"),
            &capture,
            &body,
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    a.marker(
        stream,
        &format!("fixture:{generation}:disconnect"),
        "disconnect",
        now_ns()?,
        json!({"fixture":true,"coverage":"unknown"}),
    )
    .await?;
    Ok(())
}

fn remaining_seconds(total: u64, elapsed: Duration) -> u64 {
    let remaining = Duration::from_secs(total).saturating_sub(elapsed);
    remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_rounding_does_not_create_a_tail_session() {
        assert_eq!(remaining_seconds(60, Duration::from_nanos(1)), 60);
        assert_eq!(remaining_seconds(60, Duration::from_millis(59100)), 1);
        assert_eq!(remaining_seconds(60, Duration::from_secs(60)), 0);
        assert_eq!(remaining_seconds(86400, Duration::ZERO), 86400);
    }
}
