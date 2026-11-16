//! All account queries start at the same owner/admin query boundary.
use crate::{
    auth::{self, Identity},
    error::{ApiError, ApiResult},
    App,
};
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};

pub type Tx<'a> = Transaction<'a, Postgres>;
/// Every API number is a decimal string, including small protocol discriminants.
/// This transforms response copies only; persisted/canonical schemas are untouched.
pub fn exact(v: &mut Value) {
    match v {
        Value::Number(n) => *v = Value::String(n.to_string()),
        Value::Array(a) => {
            for x in a {
                exact(x)
            }
        }
        Value::Object(o) => {
            for x in o.values_mut() {
                exact(x)
            }
        }
        _ => {}
    }
}
pub fn response(mut v: Value) -> Json<Value> {
    if let Some(o) = v.as_object_mut() {
        o.insert("api_version".into(), json!("1"));
    }
    exact(&mut v);
    Json(v)
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub limit: Option<String>,
    pub after: Option<String>,
}
impl Page {
    pub fn limit(&self) -> ApiResult<i64> {
        let n = self
            .limit
            .as_deref()
            .unwrap_or("25")
            .parse()
            .map_err(|_| ApiError::invalid())?;
        if !(1..=100).contains(&n) {
            return Err(ApiError::invalid());
        }
        Ok(n)
    }
    pub fn seq(&self) -> ApiResult<i64> {
        let n = self
            .after
            .as_deref()
            .unwrap_or("0")
            .parse()
            .map_err(|_| ApiError::invalid())?;
        if n < 0 {
            return Err(ApiError::invalid());
        }
        Ok(n)
    }
}
pub async fn transaction(app: &App) -> ApiResult<Tx<'_>> {
    let mut tx = app.store.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
pub async fn authorize(tx: &mut Tx<'_>, id: &Identity, account: &str) -> ApiResult<()> {
    auth::hex_id(account)?;
    // A guessed existing foreign account is deliberately indistinguishable from
    // a missing account. Admin is a server-derived boolean, never request data.
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts WHERE account=$1 AND ($2 OR initial_config->'params'->>'trader'=$3))")
        .bind(account).bind(id.admin).bind(&id.wallet_hex).fetch_one(&mut **tx).await?;
    if !allowed {
        return Err(ApiError::missing());
    }
    Ok(())
}
pub async fn boundary(tx: &mut Tx<'_>, account: &str) -> ApiResult<String> {
    let r = sqlx::query("SELECT feed_id,revision FROM read_revision_clock WHERE singleton")
        .fetch_one(&mut **tx)
        .await?;
    Ok(format!(
        "{}:{}:{}",
        r.get::<String, _>("feed_id"),
        account,
        r.get::<i64, _>("revision")
    ))
}
pub async fn overview_in(tx: &mut Tx<'_>, account: &str) -> ApiResult<Value> {
    let r=sqlx::query("SELECT initial_config,next_input-1 AS received,processed_input,view,worker_error,COALESCE(lease_until>clock_timestamp(),false) AS worker_live,floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric::text AS now_ns FROM accounts WHERE account=$1").bind(account).fetch_one(&mut **tx).await?;
    let origins:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('network',o.network,'slot',o.slot::text,'event_index',o.event_index::text,'origin',o.origin,'evidence_kind','recorded_chain_origin','deployment_verified',false) FROM chain_account_origins o WHERE account=$1 ORDER BY network LIMIT 100").bind(account).fetch_all(&mut **tx).await?;
    let config: Value = r.get("initial_config");
    Ok(
        json!({"api_version":"1","account":account,"trader_hex":config["params"]["trader"],"initial_config":config,"received_through":r.get::<i64,_>("received").to_string(),"processed_through":r.get::<i64,_>("processed_input").to_string(),"evaluator_state":r.get::<Option<Value>,_>("view"),"worker_live":r.get::<bool,_>("worker_live"),"worker_error":r.get::<Option<String>,_>("worker_error"),"read_at_unix_ns":r.get::<String,_>("now_ns"),"update_cursor":boundary(tx,account).await?,"chain_origins":origins,"chain_finality":{"publication_reconciled":false,"deployed_compatibility_verified":false,"status":"unavailable"},"features":{"live_market_admission":false,"production_reorder_window_ns":null,"complete_outcomes":false,"cancel_sltp_completion":false,"lifecycle_application":"operator_only","independent_verdict":"unavailable"}}),
    )
}
pub async fn accounts(
    State(app): State<App>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let after = page.after.as_deref().unwrap_or("");
    if !after.is_empty() {
        auth::hex_id(after)?;
    }
    let mut tx = transaction(&app).await?;
    #[allow(unused_mut)] // Practice annotation is compiled only with explicit inactive feature.
    let mut rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('account',account,'trader_hex',initial_config->'params'->>'trader','received_through',(next_input-1)::text,'processed_through',processed_input::text,'evaluator_status',view->'status','state_available',view IS NOT NULL) FROM accounts WHERE account>$1 AND ($2 OR initial_config->'params'->>'trader'=$3) ORDER BY account LIMIT $4")
        .bind(after).bind(id.admin).bind(&id.wallet_hex).bind(page.limit()?+1).fetch_all(&mut *tx).await?;
    #[cfg(feature = "practice-presentation")]
    if app.config.audience == crate::dev3000::AUDIENCE {
        for row in &mut rows {
            if crate::practice::is_registered(
                &app.store,
                row["account"].as_str().ok_or_else(ApiError::invalid)?,
            )
            .await?
            {
                row["account_scope"] = json!("practice");
                row["purpose"] = json!("synthetic_test");
                row["chain_origin"] = json!(false);
            }
        }
    }
    Ok(response(page_result(rows, page.limit()?, "account")))
}
fn page_result(mut rows: Vec<Value>, limit: i64, key: &str) -> Value {
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last().map(|r| r[key].clone())
    } else {
        None
    };
    json!({"api_version":"1","rows":rows,"next_after":next,"has_more":more})
}
pub async fn overview(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    Ok(response(overview_in(&mut tx, &account).await?))
}
pub async fn positions(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
) -> ApiResult<Json<Value>> {
    state_part(app, headers, account, "positions").await
}
pub async fn pending(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
) -> ApiResult<Json<Value>> {
    state_part(app, headers, account, "pending").await
}
async fn state_part(
    app: App,
    headers: HeaderMap,
    account: String,
    key: &str,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let r = sqlx::query("SELECT processed_input,view FROM accounts WHERE account=$1")
        .bind(&account)
        .fetch_one(&mut *tx)
        .await?;
    let view: Option<Value> = r.get("view");
    Ok(response(
        json!({"api_version":"1","account":account,"processed_through":r.get::<i64,_>("processed_input").to_string(),"available":view.is_some(),"rows":view.as_ref().map(|v|&v[key]),"update_cursor":boundary(&mut tx,&account).await?,"basis":"last_committed_canonical_view","complete_outcomes_available":false}),
    ))
}
pub async fn intent(
    State(app): State<App>,
    headers: HeaderMap,
    Path((account, nonce)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let nonce: u32 = nonce.parse().map_err(|_| ApiError::invalid())?;
    let r = sqlx::query(
        "SELECT input_seq,state,reason FROM intent_status WHERE account=$1 AND nonce=$2",
    )
    .bind(&account)
    .bind(i64::from(nonce))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::missing)?;
    Ok(response(
        json!({"api_version":"1","account":account,"nonce":nonce.to_string(),"input_seq":r.get::<i64,_>("input_seq").to_string(),"state":r.get::<String,_>("state"),"reason":r.get::<Option<String>,_>("reason"),"completion":null,"complete_outcomes_available":false,"chain_finality":"unavailable","update_cursor":boundary(&mut tx,&account).await?}),
    ))
}
pub async fn activity(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('input_seq',i.input_seq::text,'request_key',i.request_key,'input',i.input,'input_sha256',i.input_sha256,'received_unix_ns',floor(extract(epoch FROM i.received_at)*1000000000)::numeric::text,'processing_outcome',r.result->'outcome','recorded_refusals',r.result->'refusals','result_sha256',r.result_sha256,'state',CASE WHEN r.input_seq IS NULL THEN 'received' ELSE 'processed' END) FROM ordered_inputs i LEFT JOIN processing_results r USING(account,input_seq) WHERE i.account=$1 AND i.input_seq>$2 ORDER BY input_seq LIMIT $3")
        .bind(&account).bind(page.seq()?).bind(page.limit()?+1).fetch_all(&mut *tx).await?;
    let mut result = page_result(rows, page.limit()?, "input_seq");
    result["update_cursor"] = json!(boundary(&mut tx, &account).await?);
    result["history_basis"] =
        json!("durable_account_input_order; processing fields are current at this request");
    Ok(response(result))
}
pub async fn journals(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('work_id',work_id::text,'input_seq',input_seq::text,'journal_seq',journal_seq,'journal_hash',journal_hash,'payload',payload,'publication_state',publication_state,'chain_reconciliation_available',false) FROM journal_work WHERE account=$1 AND work_id>$2 ORDER BY work_id LIMIT $3")
        .bind(&account).bind(page.seq()?).bind(page.limit()?+1).fetch_all(&mut *tx).await?;
    let mut result = page_result(rows, page.limit()?, "work_id");
    result["update_cursor"] = json!(boundary(&mut tx, &account).await?);
    Ok(response(result))
}
pub async fn attempts(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('attempt_id',a.attempt_id::text,'work_id',a.work_id::text,'lease_epoch',a.lease_epoch::text,'message_sha256',a.message_sha256,'message_hex',encode(a.message,'hex'),'context',a.context,'created_unix_ns',floor(extract(epoch FROM a.created_at)*1000000000)::numeric::text,'meaning','compiled_message_prepared; not signer approval or submission') FROM publication_attempts a JOIN journal_work w USING(work_id) WHERE w.account=$1 AND a.attempt_id>$2 ORDER BY a.attempt_id LIMIT $3")
        .bind(&account).bind(page.seq()?).bind(page.limit()?+1).fetch_all(&mut *tx).await?;
    Ok(response(page_result(rows, page.limit()?, "attempt_id")))
}
pub async fn chain_observations(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Query(page): Query<ChainPage>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let mut tx = transaction(&app).await?;
    authorize(&mut tx, &id, &account).await?;
    let (slot, index) = page.cursor()?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(r) FROM chain_lifecycle_review r WHERE account=$1 AND network=$2 AND (slot,event_index)>($3,$4) ORDER BY slot,event_index LIMIT $5")
        .bind(&account).bind(&page.network).bind(slot).bind(index).bind(page.limit()?+1).fetch_all(&mut *tx).await?;
    Ok(response(chain_page(rows, page.limit()?)))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainPage {
    pub network: String,
    pub after_slot: Option<String>,
    pub after_index: Option<String>,
    pub limit: Option<String>,
}
impl ChainPage {
    fn cursor(&self) -> ApiResult<(i64, i32)> {
        name(&self.network)?;
        let slot = self
            .after_slot
            .as_deref()
            .unwrap_or("-1")
            .parse()
            .map_err(|_| ApiError::invalid())?;
        let index = self
            .after_index
            .as_deref()
            .unwrap_or("-1")
            .parse()
            .map_err(|_| ApiError::invalid())?;
        if slot < -1 || index < -1 || self.after_slot.is_some() != self.after_index.is_some() {
            return Err(ApiError::invalid());
        }
        Ok((slot, index))
    }
    fn limit(&self) -> ApiResult<i64> {
        Page {
            limit: self.limit.clone(),
            after: None,
        }
        .limit()
    }
}
fn chain_page(mut rows: Vec<Value>, limit: i64) -> Value {
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last()
            .map(|r| json!({"after_slot":r["slot"],"after_index":r["event_index"]}))
    } else {
        None
    };
    json!({"api_version":"1","rows":rows,"has_more":more,"next_after":next,"lifecycle_application":"operator_only","deployment_verified":false,"meaning":"finalized recorded observations under configured corroborating RPC policy; no evaluator lifecycle application"})
}
pub async fn catalog(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    auth::identity(&app, &headers).await?;
    Ok(response(
        json!({"api_version":"1","rows":setl8_ingestion::catalog()?,"launch_sha256":setl8_common::digest(setl8_ingestion::LAUNCH_BYTES),"live_admission":"disabled","production_reorder_window_ns":null}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketQuery {
    pub stream: String,
}
pub async fn market_observations(
    State(app): State<App>,
    headers: HeaderMap,
    Path(market): Path<u16>,
    Query(q): Query<MarketQuery>,
) -> ApiResult<Json<Value>> {
    auth::identity(&app, &headers).await?;
    name(&q.stream)?;
    if !setl8_ingestion::catalog()?
        .iter()
        .any(|m| m.market == market)
    {
        return Err(ApiError::missing());
    }
    let mut tx = transaction(&app).await?;
    let s=sqlx::query("SELECT policy->>'purpose' AS purpose,next_seq-1 AS captured,normalized_through FROM observation_streams WHERE stream=$1 AND kind='market_data'")
        .bind(&q.stream).fetch_optional(&mut *tx).await?.ok_or_else(ApiError::missing)?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('sample_id',s.sample_id::text,'capture_seq',s.capture_seq::text,'observation',s.normalized,'raw_sha256',r.body_sha256,'envelope_sha256',r.envelope_sha256,'endpoint',r.envelope->'endpoint','transport_kind',r.envelope->'kind','receive_age_ns',(floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric-(s.normalized->>'receive_ns')::numeric)::text,'source_age_ns',(floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric-(s.normalized->>'source_ns')::numeric)::text) FROM market_samples s JOIN raw_observations r USING(stream,capture_seq) WHERE s.stream=$1 AND market=$2 ORDER BY capture_seq DESC,sample_id DESC LIMIT 1")
        .bind(&q.stream).bind(i32::from(market)).fetch_all(&mut *tx).await?;
    Ok(response(
        json!({"api_version":"1","stream":q.stream,"market":market.to_string(),"purpose":s.get::<Option<String>,_>("purpose"),"capture_through":s.get::<i64,_>("captured").to_string(),"normalization_through":s.get::<i64,_>("normalized_through").to_string(),"rows":rows,"available":!rows.is_empty(),"selection":"latest stored normalized candidate by capture sequence within requested stream; not an execution selector","recording_only":true,"executable_quote":false,"coverage_complete":false,"age_basis":"database clock minus recorded source/receive nanoseconds; signed diagnostic, no freshness acceptance policy"}),
    ))
}
pub fn name(s: &str) -> ApiResult<()> {
    if s.is_empty()
        || s.len() > 160
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
    {
        return Err(ApiError::invalid());
    }
    Ok(())
}
async fn admin(app: &App, headers: &HeaderMap) -> ApiResult<()> {
    if !auth::identity(app, headers).await?.admin {
        return Err(ApiError::forbidden());
    }
    Ok(())
}
pub async fn recorder_runs(
    State(app): State<App>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    admin(&app, &headers).await?;
    let after = page.after.as_deref().unwrap_or("");
    if !after.is_empty() {
        name(after)?;
    }
    Ok(response(
        setl8_ingestion::operations::runs(&app.store, after, page.limit()?).await?,
    ))
}
pub async fn recorder_health(
    State(app): State<App>,
    headers: HeaderMap,
    Path(run): Path<String>,
) -> ApiResult<Json<Value>> {
    admin(&app, &headers).await?;
    name(&run)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recorder_runs WHERE run_id=$1)")
            .bind(&run)
            .fetch_one(app.store.pool())
            .await?;
    if !exists {
        return Err(ApiError::missing());
    }
    Ok(response(
        setl8_ingestion::operations::health(&app.store, &run).await?,
    ))
}
pub async fn review(
    State(app): State<App>,
    headers: HeaderMap,
    Query(page): Query<ChainPage>,
) -> ApiResult<Json<Value>> {
    admin(&app, &headers).await?;
    let (slot, index) = page.cursor()?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(r) FROM chain_lifecycle_review r WHERE network=$1 AND (slot,event_index)>($2,$3) ORDER BY slot,event_index LIMIT $4")
        .bind(&page.network).bind(slot).bind(index).bind(page.limit()?+1).fetch_all(app.store.pool()).await?;
    Ok(response(chain_page(rows, page.limit()?)))
}
pub async fn reconciliation(
    State(app): State<App>,
    headers: HeaderMap,
    Path(network): Path<String>,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    admin(&app, &headers).await?;
    name(&network)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM chain_networks WHERE network=$1)")
            .bind(&network)
            .fetch_one(app.store.pool())
            .await?;
    if !exists {
        return Err(ApiError::missing());
    }
    Ok(response(
        setl8_ingestion::operations::reconciliation(
            &app.store,
            &network,
            page.seq()?,
            page.limit()?,
        )
        .await?,
    ))
}
pub async fn profile(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    auth::identity(&app, &headers).await?;
    if app.config.audience == crate::purchase::observed::AUDIENCE {
        return Ok(response(
            json!({"api_version":"1","profile":"p30-devnet-2026-10-31-v1","deployment_verified":false,"historical_rpc_profile_observed":true,"runtime_fingerprint":setl8_common::RUNTIME_FINGERPRINT,"sdk_fingerprint":setl8_common::SDK_FINGERPRINT,"purchase_sdk":"0.1.0-dev.5","purchase_preparation":"disabled","quote_admission":"disabled","chain_submission":"disabled","ownership":"recorded_origin_and_checked_pair_at_explicit_slots","live_admission":"disabled","lifecycle_application":"operator_only"}),
        ));
    }
    Ok(response(
        json!({"api_version":"1","profile":"setl8-sdk-dev-v1","deployment_verified":false,"runtime_fingerprint":setl8_common::RUNTIME_FINGERPRINT,"sdk_fingerprint":setl8_common::SDK_FINGERPRINT,"live_admission":"disabled","lifecycle_application":"operator_only"}),
    ))
}
/// Shared recording metadata only; private run/owner/RPC policy stays admin-only.
pub async fn market_recordings(
    State(app): State<App>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> ApiResult<Json<Value>> {
    auth::identity(&app, &headers).await?;
    let after = page.after.as_deref().unwrap_or("");
    if !after.is_empty() {
        name(after)?;
    }
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('stream',stream,'purpose',policy->'purpose','capture_through',(next_seq-1)::text,'normalization_through',normalized_through::text,'recording_only',true,'executable_quote',false) FROM observation_streams WHERE kind='market_data' AND stream>$1 ORDER BY stream LIMIT $2")
        .bind(after).bind(page.limit()?+1).fetch_all(app.store.pool()).await?;
    Ok(response(page_result(rows, page.limit()?, "stream")))
}
