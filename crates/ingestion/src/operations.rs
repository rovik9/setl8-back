//! Local read-only inspection. Pages use fixed limits and stable SQL keysets.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_observation::now_ns;
use setl8_storage::Store;
use sqlx::Row;
use std::path::PathBuf;
pub fn page_limit(limit: i64) -> Result<i64> {
    ensure!((1..=100).contains(&limit), "page limit must be 1..100");
    Ok(limit)
}
fn heartbeat_path(run: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/recorder-heartbeats")
        .join(format!("{}.json", digest(run.as_bytes())))
}
pub fn heartbeat(run: &str, epoch: i64, state: &str) -> Result<()> {
    let path = heartbeat_path(run);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let data = serde_json::to_vec(
        &json!({"run_id":run,"epoch":epoch.to_string(),"pid":std::process::id(),"state":state,"heartbeat_ns":now_ns()?.to_string()}),
    )?;
    std::fs::write(&temp, data)?;
    std::fs::rename(temp, path)?;
    Ok(())
}
pub fn local_heartbeat(run: &str) -> Value {
    let result = (|| -> Result<Value> {
        let data = std::fs::read(heartbeat_path(run))?;
        ensure!(data.len() < 4096, "heartbeat size");
        let mut v: Value = serde_json::from_slice(&data)?;
        let at = v["heartbeat_ns"].as_str().unwrap_or("0").parse::<u64>()?;
        v["age_ns"] = json!((i128::from(now_ns()?) - i128::from(at)).to_string());
        Ok(v)
    })();
    result.unwrap_or_else(|_| json!({"state":"unavailable"}))
}
pub async fn runs(store: &Store, after: &str, limit: i64) -> Result<Value> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(r) FROM recorder_runs r WHERE run_id>$1 ORDER BY run_id LIMIT $2",
    )
    .bind(after)
    .bind(page_limit(limit)?)
    .fetch_all(store.pool())
    .await?;
    Ok(json!({"rows":rows,"next_after":rows.last().map(|r|&r["run_id"])}))
}
pub async fn streams(store: &Store, after: &str, limit: i64) -> Result<Value> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(s) FROM observation_streams s WHERE stream>$1 ORDER BY stream LIMIT $2",
    )
    .bind(after)
    .bind(page_limit(limit)?)
    .fetch_all(store.pool())
    .await?;
    Ok(json!({"rows":rows,"next_after":rows.last().map(|r|&r["stream"])}))
}
pub async fn events(store: &Store, run: &str, after: i64, limit: i64) -> Result<Value> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(e) FROM recorder_events e WHERE run_id=$1 AND event_id>$2 ORDER BY event_id LIMIT $3").bind(run).bind(after).bind(page_limit(limit)?).fetch_all(store.pool()).await?;
    Ok(json!({"rows":rows,"next_after":rows.last().map(|r|&r["event_id"])}))
}
pub async fn review(
    store: &Store,
    network: &str,
    slot: i64,
    index: i32,
    limit: i64,
) -> Result<Value> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(r) FROM chain_lifecycle_review r WHERE network=$1 AND (slot,event_index)>($2,$3) ORDER BY slot,event_index LIMIT $4").bind(network).bind(slot).bind(index).bind(page_limit(limit)?).fetch_all(store.pool()).await?;
    Ok(
        json!({"rows":rows,"next_after":rows.last().map(|r|json!({"slot":r["slot"],"event_index":r["event_index"]})),"lifecycle_application":"operator_only"}),
    )
}
pub async fn reconciliation(store: &Store, network: &str, after: i64, limit: i64) -> Result<Value> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(e) FROM chain_reconciliation_evidence e WHERE network=$1 AND evidence_id>$2 ORDER BY evidence_id LIMIT $3").bind(network).bind(after).bind(page_limit(limit)?).fetch_all(store.pool()).await?;
    let blocked: Option<String> =
        sqlx::query_scalar("SELECT blocked_reason FROM chain_networks WHERE network=$1")
            .bind(network)
            .fetch_one(store.pool())
            .await?;
    Ok(
        json!({"blocked_reason":blocked,"rows":rows,"next_after":rows.last().map(|r|&r["evidence_id"])}),
    )
}
pub async fn archives(store: &Store, after: i64, limit: i64) -> Result<Value> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(a) FROM archive_operations a WHERE operation_id>$1 ORDER BY operation_id LIMIT $2").bind(after).bind(page_limit(limit)?).fetch_all(store.pool()).await?;
    Ok(json!({"rows":rows,"next_after":rows.last().map(|r|&r["operation_id"])}))
}
pub async fn health(store: &Store, run: &str) -> Result<Value> {
    let row=sqlx::query("SELECT r.stream,r.state,r.last_error,r.stop_requested,r.config,to_jsonb(o) AS ownership,COALESCE(o.run_id=r.run_id AND o.lease_until>clock_timestamp(),false) AS owns FROM recorder_runs r LEFT JOIN recorder_owners o USING(stream) WHERE r.run_id=$1").bind(run).fetch_one(store.pool()).await?;
    let stream: String = row.get("stream");
    let s=sqlx::query("SELECT next_seq-1 AS captured,normalized_through,(SELECT count(*) FROM raw_observations r WHERE r.stream=s.stream) AS captures,(SELECT COALESCE(sum(octet_length(b.body)),0)::text FROM raw_observations r JOIN raw_blobs b ON b.sha256=r.body_sha256 WHERE r.stream=s.stream) AS bytes,(SELECT max((envelope->>'received_ns')::numeric)::text FROM raw_observations r WHERE r.stream=s.stream) AS last_capture_ns,(SELECT max(recorded_ns)::text FROM observation_timings t WHERE t.stream=s.stream AND stage='normalization_recorded') AS last_normalization_record_ns FROM observation_streams s WHERE stream=$1").bind(&stream).fetch_one(store.pool()).await?;
    let captured: i64 = s.get("captured");
    let normalized: i64 = s.get("normalized_through");
    let mut providers: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(p)||jsonb_build_object('last_success_receive_ns',r.envelope->>'received_ns') FROM recorder_providers p JOIN recorder_runs run USING(run_id) LEFT JOIN raw_observations r ON r.stream=run.stream AND r.capture_seq=p.last_success WHERE p.run_id=$1 ORDER BY provider",
    )
    .bind(run)
    .fetch_all(store.pool())
    .await?;
    let owner: Option<Value> = row.get("ownership");
    let pulse = local_heartbeat(run);
    let now = now_ns()?;
    let age = pulse["heartbeat_ns"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .map(|t| i128::from(now) - i128::from(t));
    let config: Value = row.get("config");
    let same_epoch = owner.as_ref().is_some_and(|o| {
        o["epoch"].to_string().trim_matches('"') == pulse["epoch"].as_str().unwrap_or("")
    });
    let pulse_recent = same_epoch
        && pulse["state"] == "running"
        && age.is_some_and(|n| {
            n >= 0
                && n < i128::from(config["heartbeat_ms"].as_u64().unwrap_or(2000) * 3) * 1_000_000
        });
    for p in &mut providers {
        let current_epoch = owner.as_ref().is_some_and(|o| o["epoch"] == p["epoch"]);
        let age = p["last_success_receive_ns"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .map(|t| i128::from(now) - i128::from(t));
        let threshold_ms = if p["provider"] == "hl_ws" {
            60000
        } else {
            config["http_interval_ms"].as_u64().unwrap_or(5000) * 3 + 15000
        };
        p["last_transport_success_age_ns"] = json!(age.map(|v| v.to_string()));
        p["connected_or_polling_observed"] = json!(
            row.get::<bool, _>("owns")
                && current_epoch
                && p["state"] == "receiving"
                && age.is_some_and(|n| n >= 0 && n < i128::from(threshold_ms) * 1_000_000)
        );
        p["coverage_validated"] = json!(false);
    }
    let progress:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('sample_id',sample_id::text,'epoch',epoch::text,'capture_cursor',capture_cursor::text,'normalization_cursor',normalization_cursor::text,'backlog',(capture_cursor-normalization_cursor)::text,'recorded_ns',recorded_ns::text) FROM recorder_progress_samples WHERE run_id=$1 ORDER BY sample_id DESC LIMIT 2").bind(run).fetch_all(store.pool()).await?;
    let growing = if progress.len() == 2 {
        Some(
            progress[0]["backlog"].as_str().unwrap().parse::<i64>()?
                > progress[1]["backlog"].as_str().unwrap().parse::<i64>()?,
        )
    } else {
        None
    };
    let last_valid:Option<String>=sqlx::query_scalar("SELECT max(t.recorded_ns)::text FROM normalization_results n JOIN observation_timings t USING(stream,capture_seq) WHERE n.stream=$1 AND t.stage='normalization_recorded' AND jsonb_array_length(n.result->'samples')>0 AND jsonb_array_length(n.result->'issues')=0").bind(&stream).fetch_one(store.pool()).await?;
    Ok(
        json!({"inspector_process_alive":true,"database_reachable":true,"run_id":run,"stream":stream,"persisted_run_state":row.get::<String,_>("state"),"effective_run_state":if row.get::<String,_>("state")=="running" && !row.get::<bool,_>("owns"){"ownership_expired_or_superseded".to_owned()}else{row.get::<String,_>("state")},"stop_requested":row.get::<bool,_>("stop_requested"),"last_error":row.get::<Option<String>,_>("last_error"),"ownership":owner,"owns_stream":row.get::<bool,_>("owns"),"recorder_heartbeat_recent":pulse_recent,"recorder_process_heartbeat":pulse,"capture_cursor":captured.to_string(),"normalization_cursor":normalized.to_string(),"backlog":(captured-normalized).to_string(),"backpressure_threshold":config["max_backlog"],"capture_count":s.get::<i64,_>("captures").to_string(),"capture_bytes":s.get::<String,_>("bytes"),"last_capture_ns":s.get::<Option<String>,_>("last_capture_ns"),"last_normalization_record_ns":s.get::<Option<String>,_>("last_normalization_record_ns"),"last_valid_price_normalization_record_ns":last_valid,"backlog_growing":growing,"latest_progress_samples":progress,"providers":providers,"application_queue_capacity":0,"max_pending_capture_slots":2,"trading_ready":false,"live_admission":"disabled","coverage_complete":false,"note":"Lease, process pulse, transport success and valid market coverage are distinct. Inspect report for normalization failures and coverage."}),
    )
}
pub async fn disk(store: &Store) -> Result<Value> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('relation',relname,'bytes',pg_total_relation_size(relid)::text) FROM pg_catalog.pg_statio_user_tables WHERE schemaname='public' ORDER BY relname").fetch_all(store.pool()).await?;
    let bytes: String = sqlx::query_scalar("SELECT pg_database_size(current_database())::text")
        .fetch_one(store.pool())
        .await?;
    Ok(
        json!({"recorded_ns":now_ns()?.to_string(),"database_bytes":bytes,"relations":rows,"local_artifact_usage":artifact_usage()?,"retention":"none; compare snapshots for physical growth; report gives captured-byte rate separately"}),
    )
}

// Bounded local-journal keyset is a byte offset returned by this function.
// A local storage fault journal is separate from a committed SQL capture log.
pub fn local_events(run: &str, after: u64, limit: i64) -> Result<Value> {
    use std::io::{BufRead, Read, Seek, SeekFrom};
    page_limit(limit)?;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/recorder-events")
        .join(format!("{}.jsonl", digest(run.as_bytes())));
    let mut file = std::fs::File::open(path)?;
    if after > 0 {
        file.seek(SeekFrom::Start(after - 1))?;
        let mut b = [0];
        file.read_exact(&mut b)?;
        ensure!(b[0] == b'\n', "invalid journal cursor");
    }
    file.seek(SeekFrom::Start(after))?;
    let mut reader = std::io::BufReader::new(file);
    let mut cursor = after;
    let mut rows = Vec::new();
    for _ in 0..limit {
        let mut line = Vec::new();
        let n = Read::by_ref(&mut reader)
            .take(4097)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        ensure!(
            n <= 4096 && line.last() == Some(&b'\n'),
            "incomplete local journal record"
        );
        cursor += n as u64;
        rows.push(serde_json::from_slice::<Value>(&line)?);
    }
    Ok(
        json!({"rows":rows,"next_byte_offset":cursor.to_string(),"scope":"fsynced local operational events; independent of SQL capture acknowledgement"}),
    )
}

fn artifact_usage() -> Result<Value> {
    fn walk(path: &std::path::Path, depth: usize) -> Result<(u64, u64)> {
        ensure!(depth <= 32, "artifact traversal depth limit");
        if !path.exists() || path.is_symlink() {
            return Ok((0, 0));
        }
        if path.is_file() {
            return Ok((1, std::fs::metadata(path)?.len()));
        }
        let (mut files, mut bytes) = (0, 0);
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let (n, b) = walk(&entry.path(), depth + 1)?;
            files += n;
            bytes += b;
        }
        Ok((files, bytes))
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.local");
    let mut result = Vec::new();
    for name in [
        "archives",
        "backups",
        "recorder-events",
        "recorder-heartbeats",
    ] {
        let (files, bytes) = walk(&root.join(name), 0)?;
        result.push(json!({"root":name,"files":files.to_string(),"bytes":bytes.to_string()}));
    }
    Ok(
        json!({"roots":result,"scope":"default artifact directories only; custom export/backup paths must be measured separately; symlinks excluded"}),
    )
}

/// Wide operator metadata stays lossless in JSON clients. Embedded canonical
/// payloads and operational configuration retain their original schemas.
pub fn exact_metadata(value: &mut Value) {
    match value {
        Value::Number(n) => *value = Value::String(n.to_string()),
        Value::Array(a) => {
            for item in a {
                exact_metadata(item);
            }
        }
        Value::Object(o) => {
            for (key, item) in o {
                if !matches!(
                    key.as_str(),
                    "decoded_effect"
                        | "prior_input"
                        | "initial_config"
                        | "origin"
                        | "config"
                        | "policy"
                        | "request"
                        | "envelope"
                ) {
                    exact_metadata(item);
                }
            }
        }
        _ => {}
    }
}
