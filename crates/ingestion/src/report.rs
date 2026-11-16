//! Streaming, repeatable-read measurements. These never admit a trading sample.
use crate::{catalog, normalize, Issue, Normalization, Normalized};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_observation::{Archive, Capture};
use setl8_storage::Store;
use sqlx::Row;
use std::collections::BTreeMap;

#[derive(Default)]
struct Lag {
    count: u64,
    sum: i128,
    min: Option<i128>,
    max: Option<i128>,
    buckets: [u64; 9],
}
impl Lag {
    fn add(&mut self, n: i128) {
        self.count += 1;
        self.sum += n;
        self.min = Some(self.min.map_or(n, |m| m.min(n)));
        self.max = Some(self.max.map_or(n, |m| m.max(n)));
        let limits = [
            -1,
            0,
            1_000_000,
            10_000_000,
            100_000_000,
            1_000_000_000,
            5_000_000_000,
            30_000_000_000,
        ];
        self.buckets[limits.iter().position(|limit| n <= *limit).unwrap_or(8)] += 1;
    }
    fn value(&self) -> Value {
        json!({"unit":"ns","count":self.count.to_string(),"min":self.min.map(|v|v.to_string()),"max":self.max.map(|v|v.to_string()),"mean_floor":if self.count>0{Some(self.sum.div_euclid(i128::from(self.count)).to_string())}else{None},"bucket_upper_bounds_ns":["-1","0","1000000","10000000","100000000","1000000000","5000000000","30000000000",null],"bucket_counts":self.buckets,"negative_values":"retained; clock skew/future source timestamps are not clamped"})
    }
}
#[derive(Default)]
struct Seen {
    count: u64,
    provider_times: u64,
    first: Option<u64>,
    last: Option<u64>,
    max_gap: u64,
    last_price: Option<(u64, i128)>,
    regressions: u64,
    repeats: u64,
    conflicts: u64,
    lag: Lag,
    basis: String,
    symbol: String,
}
impl Seen {
    fn add(&mut self, s: &Normalized) {
        self.count += 1;
        self.first.get_or_insert(s.receive_ns);
        if let Some(last) = self.last {
            self.max_gap = self.max_gap.max(s.receive_ns.saturating_sub(last));
        }
        self.last = Some(s.receive_ns);
        self.basis = s.timestamp_basis.clone();
        self.symbol = s.identity.symbol.clone();
        if let Some((t, p)) = self.last_price {
            if s.source_ns < t {
                self.regressions += 1;
            }
            if s.source_ns == t {
                if s.value_e18 == p {
                    self.repeats += 1;
                } else {
                    self.conflicts += 1;
                }
            }
        }
        self.last_price = Some((s.source_ns, s.value_e18));
        if let Some(t) = &s.provider_time_ns {
            if let Ok(t) = t.parse::<u64>() {
                self.provider_times += 1;
                self.lag.add(i128::from(s.receive_ns) - i128::from(t));
            }
        }
    }
    fn value(&self, market: u16, transport: &str) -> Value {
        json!({"market":market,"symbol":self.symbol,"transport":transport,"observations":self.count.to_string(),"first_receive_ns":self.first.map(|v|v.to_string()),"last_receive_ns":self.last.map(|v|v.to_string()),"max_observed_receive_gap_ns":self.max_gap.to_string(),"provider_timestamp_count":self.provider_times.to_string(),"provider_timestamp_absent_count":(self.count-self.provider_times).to_string(),"timestamp_basis":self.basis,"provider_to_receive_lag":if self.provider_times>0{self.lag.value()}else{Value::Null},"regressions":self.regressions.to_string(),"same_time_repeats":self.repeats.to_string(),"same_time_conflicts":self.conflicts.to_string()})
    }
}
fn transport(c: &Capture) -> &'static str {
    if c.kind.starts_with("websocket") {
        "hl_ws"
    } else if c.endpoint.contains("gmxinfra") {
        "gmx_http"
    } else if c.endpoint == "https://api.hyperliquid.xyz/info" {
        "hl_http"
    } else {
        "internal_or_synthetic"
    }
}
pub async fn measurement(store: &Store, stream: &str) -> Result<Value> {
    let mut tx = store.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let state=sqlx::query("SELECT next_seq-1 AS through,normalized_through,policy FROM observation_streams WHERE stream=$1").bind(stream).fetch_one(&mut *tx).await?;
    let through: i64 = state.get("through");
    let normalized: i64 = state.get("normalized_through");
    let policy: Value = state.get("policy");
    let mut at = 0_i64;
    let mut stats: BTreeMap<(u16, String), Seen> = BTreeMap::new();
    let mut raw_counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut lag = Lag::default();
    let mut timing_absent = 0_u64;
    let mut bytes = 0_u64;
    let mut first = None;
    let mut last = None;
    let mut previous_receive = None;
    let mut last_by_transport: BTreeMap<String, u64> = BTreeMap::new();
    let mut receive_regressions = 0_u64;
    let mut throttles = 0_u64;
    let mut gaps = 0_u64;
    let mut parse_failures = 0_u64;
    let mut missing = 0_u64;
    let mut normalization_issues = 0_u64;
    let mut sessions = 0_u64;
    let mut sessions_by_transport: BTreeMap<String, u64> = BTreeMap::new();
    let mut disconnects = 0_u64;
    let mut connection_failures = 0_u64;
    let mut open: BTreeMap<String, u64> = BTreeMap::new();
    let mut intervals = Vec::new();
    let mut interval_count = 0_u64;
    let mut cross: BTreeMap<String, u64> = BTreeMap::new();
    let mut cross_regressions = 0_u64;
    loop {
        let rows=sqlx::query("SELECT r.capture_seq,r.envelope,octet_length(b.body) AS bytes,CASE WHEN r.envelope->>'kind' IN ('session_start','disconnect','gap','clock_regression') THEN b.body END AS marker,n.result,t.recorded_ns::text AS normalized_ns FROM raw_observations r JOIN raw_blobs b ON b.sha256=r.body_sha256 LEFT JOIN normalization_results n USING(stream,capture_seq) LEFT JOIN observation_timings t ON t.stream=r.stream AND t.capture_seq=r.capture_seq AND t.stage='normalization_recorded' WHERE r.stream=$1 AND r.capture_seq>$2 AND r.capture_seq<=$3 ORDER BY r.capture_seq LIMIT 128").bind(stream).bind(at).bind(through).fetch_all(&mut *tx).await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            at = row.get("capture_seq");
            let c: Capture = serde_json::from_value(row.get("envelope"))?;
            let mut mode = transport(&c).to_string();
            let marker: Option<Vec<u8>> = row.get("marker");
            if let Some(body) = &marker {
                if let Ok(v) = serde_json::from_slice::<Value>(body) {
                    if v["reason"] == "websocket_connect_failed"
                        || v["reason"] == "subscription_send_failed"
                    {
                        connection_failures += 1;
                    }
                    if let Some(p) = v["recorder"]["provider"].as_str() {
                        mode = p.to_owned();
                    }
                }
            }
            *raw_counts.entry(mode.clone()).or_default() += 1;
            bytes += u64::try_from(row.get::<i32, _>("bytes"))?;
            first = Some(first.map_or(c.received_ns, |n: u64| n.min(c.received_ns)));
            last = Some(last.map_or(c.received_ns, |n: u64| n.max(c.received_ns)));
            if previous_receive.is_some_and(|n| n > c.received_ns) {
                receive_regressions += 1;
            }
            previous_receive = Some(c.received_ns);
            if matches!(c.status, Some(403 | 429)) {
                throttles += 1;
            }
            if c.kind == "session_start" {
                sessions += 1;
                *sessions_by_transport.entry(mode.clone()).or_default() += 1;
            }
            if c.kind == "disconnect" {
                disconnects += 1;
            }
            if marker.is_some()
                || c.transport_error.is_some()
                || matches!(c.status,Some(n) if n!=200)
            {
                gaps += 1;
                let from = if c.kind == "session_start" {
                    last_by_transport
                        .get(&mode)
                        .copied()
                        .unwrap_or(c.received_ns)
                } else {
                    c.received_ns
                };
                open.entry(mode.clone()).or_insert(from);
            }
            last_by_transport.insert(mode.clone(), c.received_ns);
            if let Some(value) = row.get::<Option<Value>, _>("result") {
                let n: Normalization = serde_json::from_value(value)?;
                normalization_issues += n.issues.len() as u64;
                if marker.is_none() {
                    parse_failures += u64::from(!n.issues.is_empty());
                }
                for issue in &n.issues {
                    if issue.reason.contains("missing") || issue.reason.contains("ambiguous") {
                        missing += 1;
                    }
                }
                if let Some(t) = row.get::<Option<String>, _>("normalized_ns") {
                    lag.add(t.parse::<i128>()? - i128::from(c.received_ns));
                } else {
                    timing_absent += 1;
                }
                if !n.samples.is_empty() {
                    if let Some(start) = open.remove(&mode) {
                        interval_count += 1;
                        if intervals.len() < 256 {
                            intervals.push(json!({"transport":mode,"from_ns":start.to_string(),"to_ns":c.received_ns.to_string(),"duration_ns":c.received_ns.checked_sub(start).map(|v|v.to_string()),"coverage":"unknown; first subsequent valid observation does not reconstruct lost data","right_censored":false}));
                        }
                    }
                }
                for s in &n.samples {
                    let second = s.source_ns / 1_000_000_000;
                    let global = cross.entry(mode.clone()).or_default();
                    if second < *global {
                        cross_regressions += 1;
                    }
                    *global = (*global).max(second);
                    stats
                        .entry((s.identity.market, mode.clone()))
                        .or_default()
                        .add(s);
                }
            }
        }
    }
    for (mode, start) in open {
        interval_count += 1;
        if intervals.len() < 256 {
            intervals.push(json!({"transport":mode,"from_ns":start.to_string(),"to_ns":last.map(|v|v.to_string()),"duration_ns":last.and_then(|v|v.checked_sub(start)).map(|v|v.to_string()),"coverage":"unknown; interval remains open","right_censored":true}));
        }
    }
    let markets: Vec<Value> = stats
        .iter()
        .map(|((id, mode), s)| s.value(*id, mode))
        .collect();
    let missing_markets: Vec<_> = catalog()?
        .into_iter()
        .filter(|m| !stats.keys().any(|(id, _)| *id == m.market))
        .map(|m| json!({"market":m.market,"symbol":m.symbol}))
        .collect();
    let runs:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(r) FROM recorder_runs r WHERE stream=$1 ORDER BY created_at,run_id LIMIT 100").bind(stream).fetch_all(&mut *tx).await?;
    let episodes: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(e) FROM recorder_episodes e WHERE stream=$1 ORDER BY epoch LIMIT 100",
    )
    .bind(stream)
    .fetch_all(&mut *tx)
    .await?;
    let episode_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recorder_episodes WHERE stream=$1")
            .bind(stream)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    let duration = first.zip(last).and_then(|(a, b)| b.checked_sub(a));
    Ok(
        json!({"format":"setl8-recording-report-v1","stream":stream,"purpose":policy["purpose"],"policy":policy,"through":through.to_string(),"normalized_through":normalized.to_string(),"backlog":(through-normalized).to_string(),"recording_interval":{"first_receive_ns":first.map(|v|v.to_string()),"last_receive_ns":last.map(|v|v.to_string()),"observed_span_ns":duration.map(|v|v.to_string()),"basis":"min/max receive times of this complete durable prefix; not a claim of continuous market coverage"},"runs_first_100":runs,"episodes_first_100":episodes,"episodes_omitted":episode_count.saturating_sub(100).to_string(),"episode_time_basis":"expired episode ended_at is takeover detection, not a measured transport disconnect time","capture_counts_by_transport":raw_counts,"captured_bytes":bytes.to_string(),"captured_bytes_per_hour_floor":duration.filter(|v|*v>0).map(|v|(u128::from(bytes)*3_600_000_000_000/u128::from(v)).to_string()),"byte_rate_scope":"referenced raw bytes per observed span; not physical database growth or capacity","markets":markets,"markets_never_seen":missing_markets,"normalization_issue_count":normalization_issues.to_string(),"captures_with_parse_or_normalization_issues":parse_failures.to_string(),"missing_or_ambiguous_market_issues":missing.to_string(),"throttle_responses":throttles.to_string(),"transport_gap_evidence":gaps.to_string(),"session_starts":sessions.to_string(),"session_starts_by_transport":sessions_by_transport,"websocket_session_restarts":sessions_by_transport.get("hl_ws").copied().unwrap_or(0).saturating_sub(1).to_string(),"disconnect_records":disconnects.to_string(),"connection_or_subscription_failures":connection_failures.to_string(),"receive_timestamp_regressions":receive_regressions.to_string(),"within_transport_cross_market_second_regressions":cross_regressions.to_string(),"capture_to_normalization_lag":lag.value(),"normalization_timing_absent":timing_absent.to_string(),"normalization_time_basis":"database result-row insertion time within its committed transaction; not commit-acknowledgement roundtrip; historical timing is not backfilled","unknown_coverage_intervals_first_256":intervals,"unknown_coverage_interval_count":interval_count.to_string(),"intervals_omitted":interval_count.saturating_sub(256).to_string(),"http_scope":"discrete snapshots; intermediate prices/coverage unavailable","websocket_scope":"received messages; no provider sequence/timestamp or guaranteed complete coverage","live_admission":"disabled","production_reorder_window_ns":null,"quality_claim":"recorded prefix only; no full-session quality, reorder policy or launch-capacity certification"}),
    )
}

pub async fn verify_database(store: &Store) -> Result<Value> {
    let mut tx = store.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut stream_after = String::new();
    let mut raw_count = 0_u64;
    let mut result_count = 0_u64;
    let mut stream_count = 0_u64;
    loop {
        let states=sqlx::query("SELECT stream,next_seq-1 AS through,normalized_through,policy FROM observation_streams WHERE stream>$1 ORDER BY stream LIMIT 64").bind(&stream_after).fetch_all(&mut *tx).await?;
        if states.is_empty() {
            break;
        }
        for state in states {
            let stream: String = state.get("stream");
            stream_after = stream.clone();
            stream_count += 1;
            let through: i64 = state.get("through");
            let cursor: i64 = state.get("normalized_through");
            let policy: Value = state.get("policy");
            let mut metadata = None;
            for seq in 1..=through {
                let record = Archive::get_in(&mut tx, &stream, seq).await?;
                raw_count += 1;
                let stored: Option<Value> = sqlx::query_scalar(
                    "SELECT result FROM normalization_results WHERE stream=$1 AND capture_seq=$2",
                )
                .bind(&stream)
                .bind(seq)
                .fetch_optional(&mut *tx)
                .await?;
                ensure!(
                    stored.is_some() == (seq <= cursor),
                    "normalization cursor/result prefix mismatch"
                );
                if let Some(stored) = stored {
                    ensure!(
                        policy["version"] == crate::ADAPTER_VERSION,
                        "unsupported normalization policy"
                    );
                    let expected =
                        normalize(&record, metadata.as_ref()).unwrap_or_else(|e| Normalization {
                            adapter: crate::ADAPTER_VERSION.into(),
                            samples: vec![],
                            issues: vec![Issue {
                                market: None,
                                reason: format!("{e:#}"),
                            }],
                            transport_gap: true,
                        });
                    ensure!(
                        stored == serde_json::to_value(expected)?,
                        "deterministic normalization mismatch at {stream}:{seq}"
                    );
                    result_count += 1;
                }
                if record.capture.endpoint.ends_with("/tokens")
                    && record.capture.status == Some(200)
                {
                    metadata = Some(record);
                }
            }
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM raw_observations WHERE stream=$1")
                    .bind(&stream)
                    .fetch_one(&mut *tx)
                    .await?;
            ensure!(count == through, "raw prefix mismatch");
        }
    }
    let review:Value=sqlx::query_scalar("SELECT jsonb_build_object('parked',count(*) FILTER(WHERE review_state='parked_operator_review')::text,'already_delivered',count(*) FILTER(WHERE review_state='already_delivered')::text) FROM chain_lifecycle_review").fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(
        json!({"streams":stream_count.to_string(),"raw_hashes_verified":raw_count.to_string(),"deterministic_normalizations_verified":result_count.to_string(),"lifecycle_review":review,"scope":"read-only full raw/cursor/normalization integrity; chain provenance/history also retained in full backup fingerprints"}),
    )
}
