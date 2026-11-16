//! Separate, inactive V2 candidate. Only a guarded disposable-fixture factory can install it.
//! Jobs commit before RPC; immutable result/attempt/V1 status commit before acknowledgment.
use crate::{
    auth,
    error::{ApiError, ApiResult},
    purchase, App,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const CAP: i64 = 5000;
const DEPLOYMENT: &str = purchase::model::DEPLOYMENT;
type Tx<'a> = Transaction<'a, Postgres>;
#[derive(Clone)]
pub struct Candidate {
    store: Store,
    runner: Runner,
}
#[derive(Clone)]
#[allow(dead_code)] // No active production constructor; trusted runner is candidate-review only.
enum Runner {
    Trusted {
        script: PathBuf,
        script_sha: String,
        helper: PathBuf,
        helper_sha: String,
        transport_sha: String,
    },
    #[cfg(feature = "purchase-preparation-candidate")]
    Fixture(Arc<std::sync::Mutex<Value>>),
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContextRequest {
    request_id: String,
    mint: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct QuoteRequest {
    request_id: String,
    context_id: String,
    tier_index: String,
    priority_fee_micro_lamports: Option<String>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AttemptRequest {
    request_id: String,
    quote_id: String,
    reviewed_values_sha256: String,
    message_base64: String,
}
fn gate() -> Value {
    json!({"capability":"candidate_only","wallet_action_authorized":false,"transaction_submission":"absent","next_action":"await_code_flow_review_and_separate_user_authorization"})
}
fn base(wallet: &str) -> Value {
    json!({"api_version":"1","preparation_version":"2","format":"setl8-purchase-preparation-v2","evidence_purpose":"unadmitted_rpc","wallet":wallet,"action_gate":gate()})
}
fn conflict() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "preparation_conflict",
        "Request or reviewed context conflicts; reconcile before repayment",
    )
}
fn unavailable() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "purchase_preparation_disabled",
        "Fresh preparation candidate is inactive",
    )
}
fn hash(v: &Value) -> ApiResult<String> {
    Ok(digest(
        &serde_json::to_vec(v).map_err(|_| ApiError::invalid())?,
    ))
}
fn public(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.remove("_material");
    }
    v
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v2/purchase-contexts", post(context))
        .route("/v2/purchase-contexts/{id}", get(context_read))
        .route("/v2/purchase-quotes", post(quote))
        .route("/v2/purchase-quotes/{id}", get(quote_read))
        .route("/v2/purchase-attempts", post(attempt))
        .route("/v2/purchase-attempts/{id}", get(attempt_read))
        .route("/v2/purchase-jobs/{id}", get(job_read))
}
async fn identity(app: &App, h: &HeaderMap, mutation: bool) -> ApiResult<auth::Identity> {
    let i = auth::identity(app, h).await?;
    if mutation {
        auth::require_csrf(h, &i)?;
    }
    Ok(i)
}
fn candidate(app: &App) -> ApiResult<&Arc<Candidate>> {
    app.preparation.as_ref().ok_or_else(unavailable)
}
async fn context(
    State(a): State<App>,
    h: HeaderMap,
    Json(q): Json<ContextRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let i = identity(&a, &h, true).await?;
    auth::hex_id(&q.request_id)?;
    if q.mint != "usdc" {
        return Err(ApiError::invalid());
    }
    candidate(&a)?
        .enqueue(
            &i,
            "context",
            &q.request_id,
            serde_json::to_value(&q).map_err(|_| ApiError::invalid())?,
            None,
        )
        .await
}
async fn quote(
    State(a): State<App>,
    h: HeaderMap,
    Json(q): Json<QuoteRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let i = identity(&a, &h, true).await?;
    auth::hex_id(&q.request_id)?;
    auth::hex_id(&q.context_id)?;
    if purchase::model::decimal(&q.tier_index)? >= 10 {
        return Err(ApiError::invalid());
    }
    if let Some(p) = &q.priority_fee_micro_lamports {
        purchase::model::decimal(p)?;
    }
    candidate(&a)?
        .enqueue(
            &i,
            "quote",
            &q.request_id,
            serde_json::to_value(&q).map_err(|_| ApiError::invalid())?,
            Some(&q.context_id),
        )
        .await
}
async fn attempt(
    State(a): State<App>,
    h: HeaderMap,
    Json(q): Json<AttemptRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let i = identity(&a, &h, true).await?;
    for k in [&q.request_id, &q.quote_id, &q.reviewed_values_sha256] {
        auth::hex_id(k)?;
    }
    if q.message_base64.is_empty() || q.message_base64.len() > 1644 {
        return Err(ApiError::invalid());
    }
    candidate(&a)?
        .enqueue(
            &i,
            "attempt",
            &q.request_id,
            serde_json::to_value(&q).map_err(|_| ApiError::invalid())?,
            Some(&q.quote_id),
        )
        .await
}
async fn resource(a: App, h: HeaderMap, id: String, kind: &str) -> ApiResult<Json<Value>> {
    let i = identity(&a, &h, false).await?;
    auth::hex_id(&id)?;
    let c = candidate(&a)?;
    let v = c.result(&i.wallet_hex, &id, kind).await?;
    auth::session_live(&a, &i).await?;
    Ok(Json(public(v)))
}
async fn context_read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    resource(a, h, id, "context").await
}
async fn quote_read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    resource(a, h, id, "quote").await
}
async fn attempt_read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    resource(a, h, id, "attempt").await
}
async fn job_read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let i = identity(&a, &h, false).await?;
    auth::hex_id(&id)?;
    let v = candidate(&a)?.job(&i, &id).await?;
    auth::session_live(&a, &i).await?;
    Ok(Json(v))
}
impl Candidate {
    async fn write(&self) -> ApiResult<Tx<'_>> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout='1s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT revision FROM purchase_clock WHERE singleton FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
        Ok(tx)
    }
    async fn now(tx: &mut Tx<'_>) -> ApiResult<i64> {
        Ok(sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::bigint",
        )
        .fetch_one(&mut **tx)
        .await?)
    }
    async fn result(&self, wallet: &str, id: &str, kind: &str) -> ApiResult<Value> {
        let r=sqlx::query("SELECT payload,sha256 FROM preparation_results WHERE job_id=$1 AND wallet=$2 AND kind=$3").bind(id).bind(wallet).bind(kind).fetch_optional(self.store.pool()).await?.ok_or_else(ApiError::missing)?;
        let v: Value = r.get("payload");
        if hash(&v)? != r.get::<String, _>("sha256") {
            return Err(unavailable());
        }
        Ok(v)
    }
    async fn job(&self, i: &auth::Identity, id: &str) -> ApiResult<Value> {
        let r=sqlx::query("SELECT operation,request_id,deadline_ns::text AS deadline FROM preparation_jobs WHERE id=$1 AND wallet=$2").bind(id).bind(&i.wallet_hex).fetch_optional(self.store.pool()).await?.ok_or_else(ApiError::missing)?;
        let result = sqlx::query(
            "SELECT kind,payload,sha256 FROM preparation_results WHERE job_id=$1 AND wallet=$2",
        )
        .bind(id)
        .bind(&i.wallet_hex)
        .fetch_optional(self.store.pool())
        .await?;
        let mut v = base(&i.wallet);
        v["job_id"] = json!(id);
        v["request_id"] = json!(r.get::<String, _>("request_id"));
        v["operation"] = json!(r.get::<String, _>("operation"));
        v["poll_after_ms"] = json!("2000");
        v["resource_id"] = Value::Null;
        if let Some(result) = result {
            let payload: Value = result.get("payload");
            if hash(&payload)? != result.get::<String, _>("sha256") {
                return Err(unavailable());
            }
            v["evidence_purpose"] = payload["evidence_purpose"].clone();
            v["state"] = payload["state"].clone();
            v["reasons"] = payload["reasons"].clone();
            if result.get::<String, _>("kind") != "failure" {
                v["resource_id"] = json!(id);
            }
        } else {
            let now: i64 = sqlx::query_scalar(
                "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::bigint",
            )
            .fetch_one(self.store.pool())
            .await?;
            let expired = now
                >= r.get::<String, _>("deadline")
                    .parse::<i64>()
                    .map_err(|_| unavailable())?;
            v["state"] = json!(if expired { "blocked" } else { "acquiring" });
            v["reasons"] = if expired {
                json!(["interrupted_job_outcome_unknown_no_automatic_retry"])
            } else {
                json!([])
            };
        }
        Ok(v)
    }
    async fn enqueue(
        self: &Arc<Self>,
        i: &auth::Identity,
        op: &str,
        request_id: &str,
        request: Value,
        parent_id: Option<&str>,
    ) -> ApiResult<(StatusCode, Json<Value>)> {
        let mut tx = self.write().await?;
        let now = Self::now(&mut tx).await?;
        let request_hash = hash(&request)?;
        let existing=sqlx::query("SELECT id,request_sha256 FROM preparation_jobs WHERE wallet=$1 AND operation=$2 AND request_id=$3").bind(&i.wallet_hex).bind(op).bind(request_id).fetch_optional(&mut *tx).await?;
        if let Some(r) = existing {
            if r.get::<String, _>("request_sha256") != request_hash {
                return Err(conflict());
            }
            let id: String = r.get("id");
            tx.commit().await?;
            if op == "attempt" {
                if let Ok(v) = self.result(&i.wallet_hex, &id, "attempt").await {
                    return Ok((StatusCode::OK, Json(public(v))));
                }
            }
            return Ok((StatusCode::ACCEPTED, Json(self.job(i, &id).await?)));
        }
        let last: Option<String> =
            sqlx::query_scalar("SELECT last_ns::text FROM preparation_owner_clock WHERE wallet=$1")
                .bind(&i.wallet_hex)
                .fetch_optional(&mut *tx)
                .await?;
        if last.is_some_and(|s| s.parse::<i64>().map_or(true, |t| now < t)) {
            return Err(conflict());
        }
        let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM preparation_jobs j WHERE j.wallet=$1 AND NOT EXISTS(SELECT 1 FROM preparation_results r WHERE r.job_id=j.id))").bind(&i.wallet_hex).fetch_one(&mut *tx).await?;
        if pending {
            return Err(conflict());
        } // Expired/crashed jobs never silently fan out into another RPC job.
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM preparation_jobs")
            .fetch_one(&mut *tx)
            .await?;
        if n >= CAP {
            return Err(ApiError::busy());
        }
        let recent:i64=sqlx::query_scalar("SELECT count(*) FROM preparation_jobs WHERE wallet=$1 AND operation=$2 AND created_ns>$3").bind(&i.wallet_hex).bind(op).bind(now-60_000_000_000_i64).fetch_one(&mut *tx).await?;
        if recent >= 10 {
            return Err(ApiError::busy());
        }
        let parent = if let Some(id) = parent_id {
            let kind = if op == "attempt" { "quote" } else { "context" };
            let r=sqlx::query("SELECT payload,sha256 FROM preparation_results WHERE job_id=$1 AND wallet=$2 AND kind=$3").bind(id).bind(&i.wallet_hex).bind(kind).fetch_optional(&mut *tx).await?.ok_or_else(ApiError::missing)?;
            let v: Value = r.get("payload");
            if hash(&v)? != r.get::<String, _>("sha256") || v["state"] != "ready" {
                return Err(conflict());
            }
            if op == "attempt"
                && (v["values_sha256"] != request["reviewed_values_sha256"]
                    || v["expires_unix_ns"]
                        .as_str()
                        .and_then(|x| x.parse::<i64>().ok())
                        .is_none_or(|t| now >= t))
            {
                return Err(conflict());
            }
            v
        } else {
            Value::Null
        };
        if op == "attempt" {
            let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM preparation_pending_attempts WHERE wallet=$1) OR EXISTS(SELECT 1 FROM purchase_records WHERE wallet=$1 AND kind='attempt')").bind(&i.wallet_hex).fetch_one(&mut *tx).await?;
            if blocked {
                return Err(conflict());
            } // Strict candidate: independent reconciliation release is not implemented.
        }
        let key = auth::random_hex()?;
        sqlx::query("INSERT INTO preparation_jobs(id,wallet,operation,request_id,request_sha256,request,parent_id,created_ns,deadline_ns) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)").bind(&key).bind(&i.wallet_hex).bind(op).bind(request_id).bind(request_hash).bind(&request).bind(parent_id).bind(now).bind(now+180_000_000_000_i64).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO preparation_owner_clock(wallet,last_ns) VALUES($1,$2) ON CONFLICT(wallet) DO UPDATE SET last_ns=EXCLUDED.last_ns").bind(&i.wallet_hex).bind(now).execute(&mut *tx).await?;
        if op == "attempt" {
            sqlx::query("INSERT INTO preparation_pending_attempts(wallet,job_id) VALUES($1,$2)")
                .bind(&i.wallet_hex)
                .bind(&key)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        let owned = self.clone();
        let identity = i.clone();
        let id = key.clone();
        let operation = op.to_owned();
        tokio::spawn(async move {
            let _ = owned
                .run(identity, &id, &operation, request, parent, now)
                .await;
        });
        Ok((StatusCode::ACCEPTED, Json(self.job(i, &key).await?)))
    }
    async fn run(
        &self,
        i: auth::Identity,
        id: &str,
        op: &str,
        request: Value,
        parent: Value,
        created: i64,
    ) -> ApiResult<()> {
        let input =
            json!({"operation":op,"wallet":i.wallet,"request":request,"parent":parent,"job_id":id});
        let mut output = match self.runner.execute(input).await {
            Ok(v) => v,
            Err(_) => {
                json!({"state":"unavailable","reasons":["worker_unavailable_outcome_requires_review"]})
            }
        };
        let mut tx = self.write().await?;
        let now = Self::now(&mut tx).await?;
        let already: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM preparation_results WHERE job_id=$1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if already {
            return Ok(());
        }
        let good = output["state"] == "ready"
            || output["state"] == "unavailable" && output["offers"].is_array();
        let mut kind = if good { op } else { "failure" };
        if now < created || now >= created + 180_000_000_000_i64 {
            kind = "failure";
            output = json!({"state":"blocked","reasons":["worker_clock_or_lease_unknown_requires_review"]});
        }
        if good && kind != "failure" {
            if output["wallet"] != i.wallet || output["action_gate"] != gate() {
                return Err(unavailable());
            }
            if output["evidence_purpose"] != "unadmitted_rpc"
                && output["evidence_purpose"] != "synthetic_test"
            {
                return Err(unavailable());
            }
            if op == "context" {
                output["context_id"] = json!(id);
                let offers = output["offers"].as_array().ok_or_else(unavailable)?;
                if offers.len() > 20 {
                    return Err(unavailable());
                }
            } else if op == "quote" {
                output["quote_id"] = json!(id);
                output["context_id"] = request["context_id"].clone();
                output["request_id"] = request["request_id"].clone();
            } else {
                output = self
                    .commit_attempt(&mut tx, &i, id, &request, &parent, &output, now)
                    .await?;
            }
        } else {
            output["wallet"] = json!(i.wallet);
            output["action_gate"] = gate();
            output["evidence_purpose"] = json!("unadmitted_rpc");
        }
        sqlx::query("INSERT INTO preparation_results(job_id,wallet,kind,payload,sha256,committed_ns) VALUES($1,$2,$3,$4,$5,$6)").bind(id).bind(&i.wallet_hex).bind(kind).bind(&output).bind(hash(&output)?).bind(now).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)] // grouping these into a struct is left for a later refactor
    async fn commit_attempt(
        &self,
        tx: &mut Tx<'_>,
        i: &auth::Identity,
        id: &str,
        request: &Value,
        quote: &Value,
        validated: &Value,
        now: i64,
    ) -> ApiResult<Value> {
        if validated["values_sha256"] != quote["values_sha256"]
            || validated["transaction"]["unsigned_message_base64"] != request["message_base64"]
            || validated["block_context"]["blockhash"] != quote["block_context"]["blockhash"]
            || validated["block_context"]["last_valid_block_height"]
                != quote["block_context"]["last_valid_block_height"]
            || validated["expected_account"] != quote["expected_account"]
            || quote["expires_unix_ns"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .is_none_or(|t| now >= t)
        {
            return Err(conflict());
        }
        let context = json!({"quote_id":request["quote_id"],"expected_account":quote["expected_account"],"message_sha256":validated["transaction"]["message_sha256"],"recent_blockhash":quote["block_context"]["blockhash"],"last_valid_block_height":quote["block_context"]["last_valid_block_height"]});
        let status = json!({"api_version":"1","purchase_version":"1","format":purchase::model::FORMAT,"evidence_purpose":validated["evidence_purpose"],"purchase_id":id,"request_id":request["request_id"],"wallet":i.wallet,"deployment":quote["deployment"],"quote_id":request["quote_id"],"transaction_signature":null,"expected_account":quote["expected_account"],"expected_message_sha256":context["message_sha256"],"recent_blockhash":context["recent_blockhash"],"last_valid_block_height":context["last_valid_block_height"],"recovery":{"action":"reconcile_before_repayment","unreported_signature_known":false},"submission":{"state":"prepared","basis":"client_report","reported_unix_ns":now.to_string()},"chain":{"state":"unknown","commitment":null,"slot":null,"blockhash":null,"transaction_error_code":null,"message_sha256":null,"evidence_ref":null},"verification":{"state":"pending","reasons":["no_submitted_or_landed_transaction_observed"],"actual_charge":null,"quote_match":"not_checked"},"indexing":{"state":"not_started","finalized_scanned_through_slot":null,"ownership_origin_ref":null,"blocked_reasons":[]},"verified_account":null,"updated_unix_ns":now.to_string(),"poll_after_ms":"2000"});
        // Preserve the V1 matcher quote shape as a bridge, plus immutable actual message/provenance.
        let mut v1quote = quote.clone();
        v1quote["refresh_required_at_unix_ns"] = quote["expires_unix_ns"].clone();
        v1quote
            .as_object_mut()
            .ok_or_else(unavailable)?
            .remove("_material");
        let quote_key = request["quote_id"].as_str().ok_or_else(unavailable)?;
        let record = json!({"context":context,"status":status,"preparation_v2":{"request":request,"exact_message":validated["transaction"],"revalidation_evidence":validated["evidence"],"original_quote":quote_key}});
        for (kind, key, value) in [("quote", quote_key, &v1quote), ("attempt", id, &record)] {
            sqlx::query("INSERT INTO purchase_records(kind,id,wallet,deployment,payload,sha256) VALUES($1,$2,$3,$4,$5,$6)").bind(kind).bind(key).bind(&i.wallet_hex).bind(DEPLOYMENT).bind(value).bind(hash(value)?).execute(&mut **tx).await?;
        }
        let rev =
            purchase::storage::Foundation::version(tx, &i.wallet_hex, "purchase", id, &status)
                .await?;
        let mut out = base(&i.wallet);
        out["evidence_purpose"] = validated["evidence_purpose"].clone();
        for (k,v)in json!({"attempt_id":id,"quote_id":request["quote_id"],"request_id":request["request_id"],"expected_account":quote["expected_account"],"expected_account_address":quote["expected_account_address"],"exact_message_base64":validated["transaction"]["unsigned_message_base64"],"exact_message_sha256":validated["transaction"]["message_sha256"],"recent_blockhash":context["recent_blockhash"],"last_valid_block_height":context["last_valid_block_height"],"reviewed_values_sha256":request["reviewed_values_sha256"],"created_unix_ns":now.to_string(),"context_valid_until_unix_ns":quote["expires_unix_ns"],"durability":{"committed":true,"append_only":true,"commit_revision":rev.to_string()},"v1_purchase_id":id,"submission":"not_observed","recovery":{"action":"reconcile_before_repayment","unreported_signature_known":false},"purchase_status":status,"state":"ready","reasons":[]}).as_object().ok_or_else(unavailable)?{out[k]=v.clone();}
        Ok(out)
    }
}
impl Runner {
    async fn execute(&self, input: Value) -> anyhow::Result<Value> {
        match self {
            #[cfg(feature = "purchase-preparation-candidate")]
            Self::Fixture(v) => {
                let v = v.lock().unwrap().clone();
                if let Some(ms) = v.get("_delay_ms").and_then(Value::as_u64) {
                    tokio::time::sleep(Duration::from_millis(ms.min(1000))).await;
                }
                Ok(v)
            }
            Self::Trusted {
                script,
                script_sha,
                helper,
                helper_sha,
                transport_sha,
            } => {
                anyhow::ensure!(
                    digest(&std::fs::read(script)?) == *script_sha
                        && digest(&std::fs::read(helper)?) == *helper_sha
                        && digest(&std::fs::read(
                            script.with_file_name("p30_preparation_transport.py")
                        )?) == *transport_sha,
                    "candidate build identity mismatch"
                );
                let mut child = tokio::process::Command::new("python3")
                    .arg(script)
                    .env("PYTHONDONTWRITEBYTECODE", "1")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn()?;
                let mut stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("stdin"))?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("stdout"))?;
                let work = async {
                    stdin.write_all(&serde_json::to_vec(&input)?).await?;
                    drop(stdin);
                    let mut raw = Vec::new();
                    stdout.take(196609).read_to_end(&mut raw).await?;
                    anyhow::ensure!(raw.len() <= 196608, "worker output bound");
                    let status = child.wait().await?;
                    anyhow::ensure!(status.success(), "worker exit");
                    Ok::<_, anyhow::Error>(serde_json::from_slice(&raw)?)
                };
                tokio::time::timeout(Duration::from_secs(150), work).await?
            }
        }
    }
}
#[cfg(feature = "purchase-preparation-candidate")]
pub mod fixture {
    use super::*;
    pub async fn router(
        store: Store,
        output: Arc<std::sync::Mutex<Value>>,
    ) -> anyhow::Result<Router> {
        purchase::fixture::guard(&store).await?;
        let candidate = Arc::new(Candidate {
            store: store.clone(),
            runner: Runner::Fixture(output),
        });
        let purchase = purchase::observed::fixture_capability(store.clone()).await?;
        crate::router_with_candidate_control(
            store,
            auth::Config::local(),
            purchase,
            Some(candidate),
        )
        .map(|p| p.0)
    }
    /// Installs only in the guarded disposable database, never normal store.migrate().
    pub async fn migrate(store: &Store) -> anyhow::Result<()> {
        purchase::fixture::guard(store).await?;
        sqlx::raw_sql(include_str!(
            "../../../candidate_migrations/0015_preparation_candidate.sql"
        ))
        .execute(store.pool())
        .await?;
        Ok(())
    }
    /// Trusted RPC wiring is available only for offline candidate review in the disposable store.
    /// No normal/P30 serve constructor calls this factory.
    pub async fn trusted_router(store: Store) -> anyhow::Result<Router> {
        purchase::fixture::guard(&store).await?;
        let root = purchase::observed::root();
        let script = root.join("tools/p30_preparation_worker.py");
        let helper =
            root.join(".local/p30-preparation/target/debug/setl8-p30-preparation-candidate");
        let runner = Runner::Trusted {
            script_sha: digest(&std::fs::read(&script)?),
            helper_sha: digest(&std::fs::read(&helper)?),
            transport_sha: digest(&std::fs::read(
                root.join("tools/p30_preparation_transport.py"),
            )?),
            script,
            helper,
        };
        let purchase = purchase::observed::fixture_capability(store.clone()).await?;
        crate::router_with_candidate_control(
            store.clone(),
            auth::Config::local(),
            purchase,
            Some(Arc::new(Candidate { store, runner })),
        )
        .map(|p| p.0)
    }
}
