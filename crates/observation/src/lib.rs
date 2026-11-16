//! Shared raw-response archive. Provider assertions remain distinct from chain authentication.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::{decimal, digest};
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{SystemTime, UNIX_EPOCH};
pub mod lease;

pub const MAX_BODY: usize = 8 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub kind: String,
    pub endpoint: String,
    pub request: Value,
    #[serde(with = "decimal")]
    pub started_ns: u64,
    #[serde(with = "decimal")]
    pub received_ns: u64,
    pub status: Option<u16>,
    pub headers: Value,
    pub body_sha256: String,
    pub transport_error: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Recorded {
    pub seq: i64,
    pub capture: Capture,
    pub body: Vec<u8>,
}
#[derive(Clone)]
pub struct Archive {
    pub store: Store,
    pub fence: Option<lease::Fence>,
    pub provider: &'static str,
    pub stopping: Arc<AtomicBool>,
}
impl Archive {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            fence: None,
            provider: "internal",
            stopping: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn managed(&self, fence: lease::Fence) -> Self {
        Self {
            fence: Some(fence),
            ..self.clone()
        }
    }
    pub fn for_provider(&self, provider: &'static str) -> Self {
        Self {
            provider,
            ..self.clone()
        }
    }
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
    pub async fn register(&self, stream: &str, kind: &str, policy: &Value) -> Result<()> {
        ensure!(
            !stream.is_empty() && stream.len() <= 160,
            "invalid stream identity"
        );
        sqlx::query("INSERT INTO observation_streams(stream,kind,policy) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(stream).bind(kind).bind(policy).execute(self.store.pool()).await?;
        let row = sqlx::query("SELECT kind,policy FROM observation_streams WHERE stream=$1")
            .bind(stream)
            .fetch_one(self.store.pool())
            .await?;
        ensure!(
            row.get::<String, _>("kind") == kind && row.get::<Value, _>("policy") == *policy,
            "stream policy conflict"
        );
        Ok(())
    }
    pub async fn record(
        &self,
        stream: &str,
        key: &str,
        capture: &Capture,
        body: &[u8],
    ) -> Result<i64> {
        let mut failures = 0;
        let mut pressure = false;
        loop {
            match self.record_once(stream, key, capture, body).await {
                Ok(seq) => {
                    if let Some(f) = &self.fence {
                        eprintln!(
                            "{}",
                            json!({"event":"capture_ack","run_id":f.run_id,"epoch":f.epoch.to_string(),"stream":stream,"capture_seq":seq.to_string(),"provider":self.provider,"bytes":body.len(),"body_sha256":capture.body_sha256})
                        );
                    }
                    return Ok(seq);
                }
                Err(e) if self.fence.is_some() && e.to_string() == "recorder backpressure" => {
                    if !pressure {
                        let f = self.fence.as_ref().unwrap();
                        eprintln!(
                            "{}",
                            json!({"event":"backpressure","run_id":f.run_id,"epoch":f.epoch,"provider":self.provider})
                        );
                        lease::event(
                            &self.store,
                            f,
                            "backpressure",
                            json!({"provider":self.provider}),
                        )
                        .await?;
                        pressure = true;
                    }
                    if self.is_stopping() {
                        continue;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(e)
                    if self.fence.is_some()
                        && e.chain().any(|v| v.downcast_ref::<sqlx::Error>().is_some())
                        && failures < 2 =>
                {
                    failures += 1;
                    let f = self.fence.as_ref().unwrap();
                    let _ = lease::local_event(
                        &f.run_id,
                        f.epoch,
                        "storage_retry",
                        json!({"provider":self.provider,"attempt":failures,"acknowledged":false}),
                    );
                    eprintln!(
                        "{}",
                        json!({"event":"storage_retry","run_id":self.fence.as_ref().unwrap().run_id,"epoch":self.fence.as_ref().unwrap().epoch,"provider":self.provider,"attempt":failures,"acknowledged":false})
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(250 * failures)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }
    async fn record_once(
        &self,
        stream: &str,
        key: &str,
        capture: &Capture,
        body: &[u8],
    ) -> Result<i64> {
        ensure!(
            body.len() <= MAX_BODY && digest(body) == capture.body_sha256,
            "raw content mismatch/limit"
        );
        ensure!(!key.is_empty() && key.len() <= 240, "invalid capture key");
        let hash = digest(&serde_json::to_vec(capture)?);
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        let seq: i64 = sqlx::query_scalar(
            "SELECT next_seq FROM observation_streams WHERE stream=$1 FOR UPDATE",
        )
        .bind(stream)
        .fetch_one(&mut *tx)
        .await?;
        lease::check(&mut tx, stream, self.fence.as_ref()).await?;
        if let Some(row)=sqlx::query("SELECT capture_seq,envelope_sha256 FROM raw_observations WHERE stream=$1 AND request_key=$2").bind(stream).bind(key).fetch_optional(&mut *tx).await? {
            ensure!(row.get::<String,_>("envelope_sha256")==hash,"capture idempotency conflict");let seq=row.get("capture_seq");tx.commit().await?;return Ok(seq);
        }
        if let Some(f) = &self.fence {
            let cursor: i64 = sqlx::query_scalar(
                "SELECT normalized_through FROM observation_streams WHERE stream=$1",
            )
            .bind(stream)
            .fetch_one(&mut *tx)
            .await?;
            ensure!(
                capture.kind != "http" && !capture.kind.starts_with("websocket")
                    || seq - 1 - cursor < f.max_backlog
                    || self.is_stopping(),
                "recorder backpressure"
            );
        }
        sqlx::query("INSERT INTO raw_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(&capture.body_sha256)
            .bind(body)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO raw_observations(stream,capture_seq,request_key,envelope,envelope_sha256,body_sha256) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(stream).bind(seq).bind(key).bind(serde_json::to_value(capture)?).bind(hash).bind(&capture.body_sha256).execute(&mut *tx).await?;
        sqlx::query("UPDATE observation_streams SET next_seq=next_seq+1 WHERE stream=$1")
            .bind(stream)
            .execute(&mut *tx)
            .await?;
        if let Some(f) = &self.fence {
            let state = if matches!(capture.status, Some(403 | 429)) {
                "throttled"
            } else if capture.transport_error.is_some() || capture.kind == "disconnect" {
                "disconnected"
            } else if capture.kind == "session_start" {
                "connecting"
            } else if capture.status == Some(200) || capture.kind == "websocket" {
                "receiving"
            } else {
                "unknown_coverage"
            };
            sqlx::query("INSERT INTO recorder_providers(run_id,provider,epoch,state,last_capture,last_success) VALUES($1,$2,$3,$4,$5,CASE WHEN $4='receiving' THEN $5 ELSE NULL END) ON CONFLICT(run_id,provider) DO UPDATE SET epoch=$3,state=$4,last_capture=$5,last_success=CASE WHEN $4='receiving' THEN $5 ELSE recorder_providers.last_success END,updated_at=clock_timestamp()")
                .bind(&f.run_id).bind(self.provider).bind(f.epoch).bind(state).bind(seq).execute(&mut *tx).await?;
            lease::check(&mut tx, stream, Some(f)).await?;
        }
        tx.commit().await?;
        Ok(seq)
    }
    pub async fn get(&self, stream: &str, seq: i64) -> Result<Recorded> {
        let r=sqlx::query("SELECT envelope,envelope_sha256,body FROM raw_observations JOIN raw_blobs ON sha256=body_sha256 WHERE stream=$1 AND capture_seq=$2")
            .bind(stream).bind(seq).fetch_one(self.store.pool()).await?;
        let capture: Capture = serde_json::from_value(r.get("envelope"))?;
        let body: Vec<u8> = r.get("body");
        ensure!(
            digest(&body) == capture.body_sha256
                && digest(&serde_json::to_vec(&capture)?) == r.get::<String, _>("envelope_sha256"),
            "archive hash mismatch"
        );
        Ok(Recorded { seq, capture, body })
    }
    pub async fn get_in(
        tx: &mut Transaction<'_, Postgres>,
        stream: &str,
        seq: i64,
    ) -> Result<Recorded> {
        let r=sqlx::query("SELECT envelope,envelope_sha256,body FROM raw_observations JOIN raw_blobs ON sha256=body_sha256 WHERE stream=$1 AND capture_seq=$2")
            .bind(stream).bind(seq).fetch_one(&mut **tx).await?;
        let capture: Capture = serde_json::from_value(r.get("envelope"))?;
        let body: Vec<u8> = r.get("body");
        ensure!(
            digest(&body) == capture.body_sha256
                && digest(&serde_json::to_vec(&capture)?) == r.get::<String, _>("envelope_sha256"),
            "archive hash mismatch"
        );
        Ok(Recorded { seq, capture, body })
    }
    pub async fn begin_session(&self, stream: &str, now_ns: u64) -> Result<i64> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SELECT stream FROM observation_streams WHERE stream=$1 FOR UPDATE")
            .bind(stream)
            .fetch_one(&mut *tx)
            .await?;
        lease::check(&mut tx, stream, self.fence.as_ref()).await?;
        let generation:i64=sqlx::query_scalar("UPDATE observation_streams SET generation=generation+1 WHERE stream=$1 RETURNING generation").bind(stream).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        // Every session start is evidence of an interval without guaranteed coverage,
        // including startup after a crash. It is never a synthetic price/backfill.
        self.marker(
            stream,
            &format!("session:{generation}"),
            "session_start",
            now_ns,
            json!({"generation":generation.to_string(),"coverage":"not_guaranteed"}),
        )
        .await?;
        Ok(generation)
    }
    pub async fn marker(
        &self,
        stream: &str,
        key: &str,
        kind: &str,
        now_ns: u64,
        mut details: Value,
    ) -> Result<i64> {
        if let Some(f) = &self.fence {
            details["recorder"] =
                json!({"run_id":f.run_id,"epoch":f.epoch.to_string(),"provider":self.provider});
        }
        let body = serde_json::to_vec(&details)?;
        let capture = Capture {
            kind: kind.into(),
            endpoint: "internal:transport-evidence".into(),
            request: Value::Null,
            started_ns: now_ns,
            received_ns: now_ns,
            status: None,
            headers: json!({}),
            body_sha256: digest(&body),
            transport_error: None,
        };
        self.record(stream, key, &capture, &body).await
    }
}
pub fn now_ns() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .try_into()?)
}
pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("setl8-back/0.1-development-read-only")
        .build()?)
}
/// Read-only public endpoints; raw error responses are archived as well.
pub async fn http_capture(
    client: &reqwest::Client,
    url: &str,
    request: Option<Value>,
) -> Result<(Capture, Vec<u8>)> {
    let started = now_ns()?;
    let r = match &request {
        Some(body) => client.post(url).json(body),
        None => client.get(url),
    }
    .send()
    .await;
    let mut capture = Capture {
        kind: "http".into(),
        endpoint: url.into(),
        request: request.unwrap_or(Value::Null),
        started_ns: started,
        received_ns: started,
        status: None,
        headers: json!({}),
        body_sha256: String::new(),
        transport_error: None,
    };
    let mut body = Vec::new();
    match r {
        Ok(mut r) => {
            capture.status = Some(r.status().as_u16());
            for name in ["date", "content-type", "etag", "retry-after"] {
                if let Some(value) = r.headers().get(name).and_then(|h| h.to_str().ok()) {
                    capture.headers[name] = json!(value);
                }
            }
            loop {
                match r.chunk().await {
                    Ok(Some(chunk)) => {
                        if body.len() + chunk.len() > MAX_BODY {
                            capture.transport_error = Some(
                                "response exceeds archive limit; partial body retained".into(),
                            );
                            break;
                        }
                        body.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(_) => {
                        capture.transport_error =
                            Some("response body read failed; partial body retained".into());
                        break;
                    }
                }
            }
        }
        Err(_) => capture.transport_error = Some("HTTP transport failure".into()),
    }
    capture.received_ns = now_ns()?;
    capture.body_sha256 = digest(&body);
    Ok((capture, body))
}
pub fn successful_json(record: &Recorded) -> Result<Value> {
    ensure!(
        record.capture.transport_error.is_none()
            && (record.capture.status == Some(200) || record.capture.kind == "websocket"),
        "unsuccessful transport response"
    );
    serde_json::from_slice(&record.body).context("provider response is not JSON")
}
pub use reqwest::Client as HttpClient;
pub use reqwest::Url;

pub mod export;
