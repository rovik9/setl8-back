//! Explicit local simulation, authenticated trader signatures, real durable canonical evaluation.
use crate::{
    auth, dev3000,
    error::{ApiError, ApiResult},
    practice_config, App,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use setl8_common::{digest, DrainPolicy, Input, Receipt, SignedIntent};
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
const LIMIT: i64 = 4096;
const TAPE: &[u8] = include_bytes!("../../../fixtures/practice/btc-tape.json");
pub const EXTENSION: &str = include_str!("../../../development_migrations/0001_practice.sql");
type Tx<'a> = Transaction<'a, Postgres>;
fn conflict() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "practice_conflict",
        "Practice request conflicts or requires reconciliation",
    )
}
fn stale() -> ApiError {
    ApiError(StatusCode::CONFLICT,"practice_quote_stale","Refresh practice context and inspect/sign a new order; no timestamp or signature was rewritten")
}
fn unavailable() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "practice_unavailable",
        "Explicit local practice lane unavailable",
    )
}
fn provenance() -> Value {
    json!({"purpose":"synthetic_test","lane":"practice","chain_origin":false,"real_funds":false,"price_basis":"looped_recorded_synthetic_replay","tape_sha256":digest(TAPE),"sdk_version":"0.1.0-dev.4","sdk_profile":"setl8-sdk-dev-v1","runtime_fingerprint":setl8_common::RUNTIME_FINGERPRINT})
}
fn tape_row(step: i64) -> anyhow::Result<Value> {
    let tape: Value = serde_json::from_slice(TAPE)?;
    Ok(tape["rows"][(step as usize) % 2].clone())
}
fn price(step: i64) -> anyhow::Result<i128> {
    Ok(tape_row(step)?["sample"]["normalized"]["value_e18"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("tape price"))?
        .parse()?)
}
fn sample(account: &str, step: i64, second: i64) -> anyhow::Result<(Input, Value)> {
    let source = tape_row(step)?;
    let evidence = json!({"purpose":"synthetic_test","price_basis":"looped_recorded_synthetic_replay","account":account,"replay_step":step.to_string(),"execution_second":second.to_string(),"original_record":source,"tape_sha256":digest(TAPE),"clock_mapping":"original timestamps retained as evidence; explicit distinct synthetic execution clock"});
    let hash = digest(&serde_json::to_vec(&evidence)?);
    let bytes: [u8; 32] = hex::decode(hash)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("digest"))?;
    let ns = u64::try_from(second)? * 1_000_000_000;
    Ok((
        Input::Sample {
            market: 0,
            ts_ns: ns,
            value: price(step)?,
            recv_ns: ns + 1_000_000,
            digest: bytes,
        },
        evidence,
    ))
}
pub async fn migrate(store: &Store) -> anyhow::Result<()> {
    dev3000::guard(store).await?;
    let mut tx = store.pool().begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7043011)")
        .execute(&mut *tx)
        .await?;
    let exists: bool =
        sqlx::query_scalar("SELECT to_regclass('public.practice_schema') IS NOT NULL")
            .fetch_one(&mut *tx)
            .await?;
    if exists {
        let hash: String = sqlx::query_scalar("SELECT sha256 FROM practice_schema WHERE version=1")
            .fetch_one(&mut *tx)
            .await?;
        anyhow::ensure!(
            hash == digest(EXTENSION.as_bytes()),
            "practice extension hash drift"
        );
    } else {
        sqlx::raw_sql(EXTENSION).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO practice_schema(version,sha256) VALUES(1,$1)")
            .bind(digest(EXTENSION.as_bytes()))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn guard(store: &Store) -> anyhow::Result<()> {
    dev3000::guard(store).await?;
    let hash: String = sqlx::query_scalar("SELECT sha256 FROM practice_schema WHERE version=1")
        .fetch_one(store.pool())
        .await?;
    anyhow::ensure!(
        hash == digest(EXTENSION.as_bytes()),
        "practice extension mismatch"
    );
    Ok(())
}
async fn identity(app: &App, h: &HeaderMap, mutation: bool) -> ApiResult<auth::Identity> {
    let id = auth::identity(app, h).await?;
    if mutation {
        auth::require_csrf(h, &id)?;
    }
    if app.config.audience != dev3000::AUDIENCE {
        return Err(unavailable());
    }
    guard(&app.store).await.map_err(|_| unavailable())?;
    Ok(id)
}
pub async fn is_registered(store: &Store, account: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM practice_accounts WHERE account=$1 AND purpose='synthetic_test')").bind(account).fetch_one(store.pool()).await?)
}
async fn now(tx: &mut Tx<'_>) -> ApiResult<i64> {
    Ok(
        sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::bigint",
        )
        .fetch_one(&mut **tx)
        .await?,
    )
}
async fn tx(store: &Store) -> ApiResult<Tx<'_>> {
    let mut t = store.pool().begin().await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *t)
        .await?;
    sqlx::query("SET LOCAL lock_timeout='1s'")
        .execute(&mut *t)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7043012)")
        .execute(&mut *t)
        .await?;
    Ok(t)
}
async fn request(
    t: &mut Tx<'_>,
    wallet: &str,
    op: &str,
    id: &str,
    body: &Value,
) -> ApiResult<Option<String>> {
    let r=sqlx::query("SELECT body_sha256,resource_id FROM practice_requests WHERE wallet=$1 AND operation=$2 AND request_id=$3").bind(wallet).bind(op).bind(id).fetch_optional(&mut **t).await?;
    if let Some(r) = r {
        if r.get::<String, _>("body_sha256")
            != digest(&serde_json::to_vec(body).map_err(|_| ApiError::invalid())?)
        {
            return Err(conflict());
        }
        return Ok(Some(r.get("resource_id")));
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM practice_requests")
        .fetch_one(&mut **t)
        .await?;
    if n >= 8192 {
        return Err(ApiError::busy());
    }
    Ok(None)
}
async fn bind_request(
    t: &mut Tx<'_>,
    wallet: &str,
    op: &str,
    id: &str,
    body: &Value,
    resource: &str,
) -> ApiResult<()> {
    sqlx::query("INSERT INTO practice_requests(wallet,operation,request_id,body_sha256,resource_id) VALUES($1,$2,$3,$4,$5)").bind(wallet).bind(op).bind(id).bind(digest(&serde_json::to_vec(body).map_err(|_|ApiError::invalid())?)).bind(resource).execute(&mut **t).await?;
    Ok(())
}
async fn account(store: &Store, wallet: &str, key: &str) -> ApiResult<Value> {
    let r=sqlx::query("SELECT p.*,p.retry_after_ns::text AS retry_after_text,a.next_input,a.processed_input,a.view,(floor(extract(epoch FROM clock_timestamp())*1000000000)-p.worker_seen_ns)::text AS lag_ns,(floor(extract(epoch FROM clock_timestamp())*1000000000)-(SELECT recorded_ns FROM practice_frames f WHERE f.account=p.account ORDER BY step DESC LIMIT 1))::text AS quote_age FROM practice_accounts p JOIN accounts a USING(account) WHERE p.account=$1 AND p.wallet=$2 AND p.purpose='synthetic_test'").bind(key).bind(wallet).fetch_optional(store.pool()).await?.ok_or_else(ApiError::missing)?;
    let clock: i64 = r.get("clock");
    let step: i64 = r.get("replay_step");
    let blocked: Option<String> = r.get("blocked_reason");
    let pending = r.get::<i64, _>("next_input") - 1 > r.get::<i64, _>("processed_input");
    let lag = r
        .get::<String, _>("lag_ns")
        .parse::<i128>()
        .map_err(|_| unavailable())?;
    let unavailable_clock = !(0..=15_000_000_000).contains(&lag);
    let window:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('window_id',w.id,'clock_unix_s',w.clock::text,'expires_unix_ns',w.expires_ns::text,'replay_paused',w.expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000)) FROM practice_signing_windows w WHERE w.id=$1").bind(r.get::<Option<String>,_>("signing_window_id")).fetch_optional(store.pool()).await?;

    let mut source_evidence = tape_row(step).map_err(|_| unavailable())?;
    crate::reads::exact(&mut source_evidence);
    Ok(
        json!({"account":key,"wallet":bs58::encode(hex::decode(wallet).map_err(|_|unavailable())?).into_string(),"starting_balance_micro_usd":"100000000000","market":"0","symbol":"BTC","phase":"2","clock_unix_s":clock.to_string(),"quote_clock_unix_s":clock.to_string(),"execution_clock_unix_s":r.get::<Option<Value>,_>("view").as_ref().and_then(|v|v["clock"].as_str()).map(String::from),"quote_wall_age_ns":r.get::<String,_>("quote_age"),"worker_heartbeat_age_ns":r.get::<String,_>("lag_ns"),"quote_stale":unavailable_clock,"replay_lag":"synthetic_clock_not_wall_time","price_e18":price(step).map_err(|_|unavailable())?.to_string(),"replay_step":step.to_string(),"last_source_evidence":source_evidence,"state":if blocked.is_some()||unavailable_clock{"blocked"}else if pending||r.get::<String,_>("worker_state")!="ready"{"processing"}else{"ready"},"blocked_reason":blocked.or_else(||unavailable_clock.then(||"practice_worker_stale".into())),"remaining_input_budget":(LIMIT-r.get::<i64,_>("next_input")+1).max(0).to_string(),"provenance":provenance(),"worker_state":r.get::<String,_>("worker_state"),"retry_after_unix_ns":r.get::<String,_>("retry_after_text"),"signing_window":window,"nonce_policy":"explicit_u32_exact_signed_retry"}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enroll {
    request_id: String,
}
async fn enroll(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<Enroll>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, true).await?;
    auth::hex_id(&q.request_id)?;
    let body = json!({"request_id":q.request_id});
    let mut t = tx(&app.store).await?;
    let (key, duplicate) = if let Some(key) =
        request(&mut t, &id.wallet_hex, "enroll", &q.request_id, &body).await?
    {
        (key, true)
    } else {
        let existing: Option<String> =
            sqlx::query_scalar("SELECT account FROM practice_accounts WHERE wallet=$1")
                .bind(&id.wallet_hex)
                .fetch_optional(&mut *t)
                .await?;
        let key = if let Some(key) = existing {
            key
        } else {
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM practice_accounts")
                .fetch_one(&mut *t)
                .await?;
            if n >= 16 {
                return Err(ApiError::busy());
            }
            let trader = auth::wallet_bytes(&id.wallet)?;
            let config = practice_config::config(trader)?;
            let key = hex::encode(config.params.account);
            Store::register_in(&mut t, &config).await?;
            let created = now(&mut t).await?;
            sqlx::query("INSERT INTO practice_accounts(account,wallet,purpose,clock,tape_sha256,created_ns,worker_seen_ns) VALUES($1,$2,'synthetic_test',$3,$4,$5,$5)").bind(&key).bind(&id.wallet_hex).bind(practice_config::T).bind(digest(TAPE)).bind(created).execute(&mut *t).await?;
            let (s, evidence) = sample(&key, 0, practice_config::T)?;
            let receipt = Store::append_in(&mut t, &key, "practice:bootstrap", &s).await?;
            sqlx::query("INSERT INTO practice_frames(account,step,execution_second,sample_input_seq,payload,sha256) VALUES($1,0,$2,$3,$4,$5)").bind(&key).bind(practice_config::T).bind(receipt.input_seq).bind(&evidence).bind(digest(&serde_json::to_vec(&evidence).map_err(|_|unavailable())?)).execute(&mut *t).await?;
            key
        };
        bind_request(&mut t, &id.wallet_hex, "enroll", &q.request_id, &body, &key).await?;
        (key, false)
    };
    t.commit().await?;
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","account":account(&app.store,&id.wallet_hex,&key).await?,"duplicate":duplicate}),
    ))
}
async fn window_in(t: &mut Tx<'_>, wallet: &str, key: &str) -> ApiResult<Value> {
    let r=sqlx::query("SELECT *,created_ns::text AS created,expires_ns::text AS expires FROM practice_signing_windows WHERE id=$1 AND wallet=$2").bind(key).bind(wallet).fetch_optional(&mut **t).await?.ok_or_else(ApiError::missing)?;
    Ok(
        json!({"window_id":key,"account":r.get::<String,_>("account"),"clock_unix_s":r.get::<i64,_>("clock").to_string(),"created_unix_ns":r.get::<String,_>("created"),"expires_unix_ns":r.get::<String,_>("expires"),"replay_paused":true,"purpose":"synthetic_test"}),
    )
}
async fn signing_window(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(q): Json<Enroll>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, true).await?;
    auth::hex_id(&key)?;
    auth::hex_id(&q.request_id)?;
    let body = json!({"account":key,"request_id":q.request_id});
    let mut t = tx(&app.store).await?;
    let (key, duplicate) = if let Some(k) = request(
        &mut t,
        &id.wallet_hex,
        "signing_window",
        &q.request_id,
        &body,
    )
    .await?
    {
        (k, true)
    } else {
        let r=sqlx::query("SELECT p.*,a.next_input,a.processed_input FROM practice_accounts p JOIN accounts a USING(account) WHERE p.account=$1 AND p.wallet=$2 FOR UPDATE OF p").bind(&key).bind(&id.wallet_hex).fetch_optional(&mut *t).await?.ok_or_else(ApiError::missing)?;
        if r.get::<Option<String>, _>("blocked_reason").is_some()
            || r.get::<String, _>("worker_state") != "ready"
            || r.get::<i64, _>("next_input") - 1 != r.get::<i64, _>("processed_input")
            || r.get::<bool, _>("dirty")
        {
            return Err(conflict());
        }
        let n = now(&mut t).await?;
        if let Some(existing) = r.get::<Option<String>, _>("signing_window_id") {
            let active: bool = sqlx::query_scalar(
                "SELECT expires_ns>$2 FROM practice_signing_windows WHERE id=$1",
            )
            .bind(existing)
            .bind(n)
            .fetch_one(&mut *t)
            .await?;
            if active {
                return Err(ApiError(
                    StatusCode::CONFLICT,
                    "practice_signing_window_active",
                    "Another explicit signing window is active; it is never extended silently",
                ));
            }
        }
        let window = auth::random_hex()?;
        sqlx::query("INSERT INTO practice_signing_windows(id,account,wallet,clock,created_ns,expires_ns) VALUES($1,$2,$3,$4,$5,$6)").bind(&window).bind(&key).bind(&id.wallet_hex).bind(r.get::<i64,_>("clock")).bind(n).bind(n+45_000_000_000_i64).execute(&mut *t).await?;
        sqlx::query("UPDATE practice_accounts SET signing_window_id=$2 WHERE account=$1")
            .bind(&key)
            .bind(&window)
            .execute(&mut *t)
            .await?;
        bind_request(
            &mut t,
            &id.wallet_hex,
            "signing_window",
            &q.request_id,
            &body,
            &window,
        )
        .await?;
        (window, false)
    };
    let window = window_in(&mut t, &id.wallet_hex, &key).await?;
    t.commit().await?;
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","window":window,"duplicate":duplicate}),
    ))
}
async fn context(State(app): State<App>, h: HeaderMap) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT account FROM practice_accounts WHERE wallet=$1 ORDER BY account LIMIT 16",
    )
    .bind(&id.wallet_hex)
    .fetch_all(app.store.pool())
    .await?;
    let mut accounts = Vec::new();
    for key in keys {
        accounts.push(account(&app.store, &id.wallet_hex, &key).await?);
    }
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","wallet":id.wallet,"accounts":accounts,"automatic_execution":true,"capabilities":{"market":true,"limit":true,"stop":true,"whole_close":true,"exact_partial_close":true,"attached_full_remaining_sl_tp":true,"cancel_pending":true,"multi_target_partial_tp":false,"complete_outcomes":false,"chain_submission":false,"real_payouts":false}}),
    ))
}
async fn ledger(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    auth::hex_id(&key)?;
    let a = account(&app.store, &id.wallet_hex, &key).await?;
    let r = sqlx::query("SELECT view,(next_input-1)::text AS n FROM accounts WHERE account=$1")
        .bind(&key)
        .fetch_one(app.store.pool())
        .await?;
    let mut journals: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM journal_work WHERE account=$1 ORDER BY work_id DESC LIMIT 51",
    )
    .bind(&key)
    .fetch_all(app.store.pool())
    .await?;
    let journals_has_more = journals.len() > 50;
    journals.truncate(50);
    journals.reverse();
    let mut execution_event_rows = Vec::new();
    for payload in &journals {
        let j: setl8_common::JournalWork =
            serde_json::from_value(payload.clone()).map_err(|_| unavailable())?;
        execution_event_rows
            .extend(setl8_execution::journal_event_rows(&j).map_err(|_| unavailable())?);
    }
    let seconds = execution_event_rows
        .iter()
        .filter_map(|r| {
            r["sample_proof"]["timestamp_ns"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|n| (n / 1_000_000_000) as i64)
        })
        .collect::<Vec<_>>();
    let frames=sqlx::query("SELECT step,execution_second,sample_input_seq,payload,sha256 FROM practice_frames WHERE account=$1 AND execution_second=ANY($2) ORDER BY step LIMIT 400").bind(&key).bind(&seconds).fetch_all(app.store.pool()).await?;
    for event in &mut execution_event_rows {
        event["practice_frame"]=frames.iter().find(|f|event["sample_proof"]["timestamp_ns"].as_str().and_then(|s|s.parse::<u64>().ok())==Some(f.get::<i64,_>("execution_second")as u64*1_000_000_000)&&f.get::<Value,_>("payload")["original_record"]["sample"]["normalized"]["value_e18"]==event["sample_proof"]["value_e18"]).map(|f|json!({"step":f.get::<i64,_>("step").to_string(),"sample_input_seq":f.get::<i64,_>("sample_input_seq").to_string(),"frame_sha256":f.get::<String,_>("sha256")})).unwrap_or(Value::Null);
    }
    let nonces: Vec<i64> = sqlx::query_scalar(
        "SELECT nonce FROM intent_status WHERE account=$1 ORDER BY nonce LIMIT 4096",
    )
    .bind(&key)
    .fetch_all(app.store.pool())
    .await?;
    Ok(crate::reads::response(
        json!({"api_version":"1","practice_version":"1","account":a,"evaluator_state":r.get::<Option<Value>,_>("view"),"journals":journals,"execution_event_rows":execution_event_rows,"journals_has_more":journals_has_more,"journals_limit":"50","used_nonces":nonces,"input_count":r.get::<String,_>("n"),"complete_outcomes_available":false,"chain_finality":"unavailable"}),
    ))
}
pub async fn admit(
    app: &App,
    id: &auth::Identity,
    key: &str,
    intent: &SignedIntent,
) -> ApiResult<Receipt> {
    guard(&app.store).await.map_err(|_| unavailable())?;
    let mut t = tx(&app.store).await?;
    let r=sqlx::query("SELECT p.*,a.next_input FROM practice_accounts p JOIN accounts a USING(account) WHERE p.account=$1 AND p.wallet=$2 FOR UPDATE OF p").bind(key).bind(&id.wallet_hex).fetch_optional(&mut *t).await?.ok_or_else(ApiError::missing)?;
    // Exact retries survive quote staleness/limits and never drive a second fill.
    let old:Option<Value>=sqlx::query_scalar("SELECT input FROM ordered_inputs WHERE account=$1 AND input->'intent'->>'nonce'=$2 AND input->>'type'='intent'").bind(key).bind(intent.nonce.to_string()).fetch_optional(&mut *t).await?;
    if old.is_none() {
        let count = r.get::<i64, _>("next_input") - 1;
        if count > LIMIT - 4 {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "practice_input_limit",
                "Practice input budget reached; no reset/truncation or additional admission",
            ));
        }
        if r.get::<Option<String>, _>("blocked_reason").is_some() {
            return Err(conflict());
        }
        let n = now(&mut t).await?;
        let worker_seen: String = sqlx::query_scalar(
            "SELECT worker_seen_ns::text FROM practice_accounts WHERE account=$1",
        )
        .bind(key)
        .fetch_one(&mut *t)
        .await?;
        if i128::from(n) - worker_seen.parse::<i128>().map_err(|_| unavailable())? > 15_000_000_000
        {
            return Err(stale());
        }
        let order = setl8_sdk::decode_order(&intent.order).map_err(|_| ApiError::invalid())?;
        let clock = r.get::<i64, _>("clock");
        let window = r
            .get::<Option<String>, _>("signing_window_id")
            .ok_or_else(stale)?;
        let valid:bool=sqlx::query_scalar("SELECT created_ns<=$2 AND expires_ns>$2 AND clock=$3 FROM practice_signing_windows WHERE id=$1 AND wallet=$4").bind(&window).bind(n).bind(order.client_time).bind(&id.wallet_hex).fetch_one(&mut *t).await?;
        if !valid || order.client_time != clock {
            return Err(stale());
        }
        if r.get::<String, _>("worker_state") != "ready" {
            return Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "practice_worker_waiting",
                "Practice recovery is waiting; no order admitted",
            ));
        }
    }
    let receipt = Store::append_in(
        &mut t,
        key,
        "",
        &Input::Intent {
            intent: intent.clone(),
        },
    )
    .await
    .map_err(|e| {
        if e.to_string() == "idempotency conflict" {
            ApiError(
                StatusCode::CONFLICT,
                "nonce_conflict",
                "Nonce already used with different signed content",
            )
        } else {
            e.into()
        }
    })?;
    if !receipt.duplicate {
        let window = r
            .get::<Option<String>, _>("signing_window_id")
            .ok_or_else(stale)?;
        sqlx::query(
            "INSERT INTO practice_window_consumptions(window_id,nonce,input_seq) VALUES($1,$2,$3)",
        )
        .bind(window)
        .bind(i64::from(intent.nonce))
        .bind(receipt.input_seq)
        .execute(&mut *t)
        .await?;
        sqlx::query(
            "UPDATE practice_accounts SET dirty=true,signing_window_id=NULL WHERE account=$1",
        )
        .bind(key)
        .execute(&mut *t)
        .await?;
    }
    t.commit().await?;
    Ok(receipt)
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PricePage {
    limit: Option<String>,
    after: Option<String>,
    through: Option<String>,
}
async fn prices(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Query(q): Query<PricePage>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    auth::hex_id(&key)?;
    account(&app.store, &id.wallet_hex, &key).await?;
    let limit = crate::purchase::model::decimal(q.limit.as_deref().unwrap_or("100"))?;
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid());
    }
    let after = if let Some(s) = q.after {
        i64::try_from(crate::purchase::model::decimal(&s)?).map_err(|_| ApiError::invalid())?
    } else {
        -1
    };
    let max: i64 =
        sqlx::query_scalar("SELECT COALESCE(max(step),-1) FROM practice_frames WHERE account=$1")
            .bind(&key)
            .fetch_one(app.store.pool())
            .await?;
    let through = if let Some(s) = q.through {
        let n =
            i64::try_from(crate::purchase::model::decimal(&s)?).map_err(|_| ApiError::invalid())?;
        if n > max {
            return Err(conflict());
        }
        n
    } else {
        max
    };
    let rs=sqlx::query("SELECT step,execution_second,sample_input_seq,payload,sha256 FROM practice_frames WHERE account=$1 AND step>$2 AND step<=$3 ORDER BY step LIMIT $4").bind(&key).bind(after).bind(through).bind(limit as i64+1).fetch_all(app.store.pool()).await?;
    let more = rs.len() > limit as usize;
    let mut rows = Vec::new();
    for r in rs.iter().take(limit as usize) {
        let v: Value = r.get("payload");
        if digest(&serde_json::to_vec(&v).map_err(|_| unavailable())?)
            != r.get::<String, _>("sha256")
        {
            return Err(unavailable());
        }
        let original = &v["original_record"]["sample"]["normalized"];
        rows.push(json!({"step":r.get::<i64,_>("step").to_string(),"execution_second":r.get::<i64,_>("execution_second").to_string(),"price_e18":original["value_e18"],"original_source_ns":original["source_ns"],"original_receive_ns":original["receive_ns"],"original_raw_sha256":original["raw_sha256"],"sample_input_seq":r.get::<i64,_>("sample_input_seq").to_string(),"frame_sha256":r.get::<String,_>("sha256")}));
    }
    let next = if more {
        rows.last()
            .map(|v| v["step"].clone())
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","purpose":"synthetic_test","price_basis":"looped_recorded_synthetic_replay","timestamp_basis":"synthetic_execution_second","account":key,"through_step":through.to_string(),"rows":rows,"has_more":more,"next_after":next,"interpolation":false,"traded_volume_available":false}),
    ))
}
async fn signed_order(
    State(app): State<App>,
    h: HeaderMap,
    Path((key, nonce)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    auth::hex_id(&key)?;
    account(&app.store, &id.wallet_hex, &key).await?;
    let nonce: u32 = nonce.parse().map_err(|_| ApiError::invalid())?;
    let r=sqlx::query("SELECT i.input_seq,i.input,i.input_sha256,s.state FROM ordered_inputs i JOIN intent_status s USING(account,input_seq) WHERE i.account=$1 AND s.nonce=$2").bind(&key).bind(i64::from(nonce)).fetch_optional(app.store.pool()).await?.ok_or_else(ApiError::missing)?;
    let v: Value = r.get("input");
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","purpose":"synthetic_test","account":key,"signed_intent":v["intent"],"payload_sha256":r.get::<String,_>("input_sha256"),"input_seq":r.get::<i64,_>("input_seq").to_string(),"state":r.get::<String,_>("state"),"complete_outcomes_available":false}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PayoutRequest {
    request_id: String,
    account: String,
    amount_micro_usd: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelRequest {
    request_id: String,
}
async fn payout_in(t: &mut Tx<'_>, wallet: &str, key: &str) -> ApiResult<Value> {
    let r = sqlx::query("SELECT *,amount_micro_usd::text AS amount_text,created_ns::text AS created_text FROM practice_payouts WHERE id=$1 AND wallet=$2")
        .bind(key)
        .bind(wallet)
        .fetch_optional(&mut **t)
        .await?
        .ok_or_else(ApiError::missing)?;
    let events:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('event',event,'recorded_unix_ns',recorded_ns::text,'payload',payload,'sha256',sha256) FROM practice_payout_events WHERE payout_id=$1 ORDER BY id LIMIT 2").bind(key).fetch_all(&mut **t).await?;
    for event in &events {
        if digest(&serde_json::to_vec(&event["payload"]).map_err(|_| unavailable())?)
            != event["sha256"].as_str().ok_or_else(unavailable)?
        {
            return Err(unavailable());
        }
    }
    let cancelled = events.iter().any(|e| e["event"] == "cancelled");
    let account: String = r.get("account");
    let view: Option<Value> = sqlx::query_scalar("SELECT view FROM accounts WHERE account=$1")
        .bind(&account)
        .fetch_one(&mut **t)
        .await?;
    let balance = view
        .as_ref()
        .and_then(|v| v["balance_micro"].as_str())
        .and_then(|s| s.parse::<i64>().ok());
    Ok(
        json!({"id":key,"account":account,"amount_micro_usd":r.get::<String,_>("amount_text"),"created_unix_ns":r.get::<String,_>("created_text"),"state":if cancelled{"cancelled"}else{"queued"},"simulated":true,"eligibility":"not_evaluated","balance_effect":"none","settlement":"not_sent","events":events,"preview":{"fixture_phase":"2","canonical_balance_micro_usd":balance.map(|n|n.to_string()),"starting_balance_micro_usd":"100000000000","positive_balance_difference_micro_usd":balance.map(|n|(n-100_000_000_000).max(0).to_string()),"withdrawable_amount":null,"real_payout_eligibility":"not_evaluated","reason":"historical phase2 fixture; no live claim, phase advancement, reservation or payment"}}),
    )
}
async fn payout_value(t: &mut Tx<'_>, wallet: &str, key: &str) -> ApiResult<Value> {
    payout_in(t, wallet, key).await
}
async fn payout_create(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<PayoutRequest>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, true).await?;
    auth::hex_id(&q.request_id)?;
    auth::hex_id(&q.account)?;
    let amount = crate::purchase::model::decimal(&q.amount_micro_usd)?;
    if amount == 0 || amount > 100_000_000_000 {
        return Err(ApiError::invalid());
    }
    account(&app.store, &id.wallet_hex, &q.account).await?;
    let body = json!({"request_id":q.request_id,"account":q.account,"amount_micro_usd":q.amount_micro_usd});
    let mut t = tx(&app.store).await?;
    let (key, duplicate) = if let Some(k) =
        request(&mut t, &id.wallet_hex, "payout", &q.request_id, &body).await?
    {
        (k, true)
    } else {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM practice_payouts WHERE wallet=$1")
            .bind(&id.wallet_hex)
            .fetch_one(&mut *t)
            .await?;
        if n >= 64 {
            return Err(ApiError::busy());
        }
        let key = auth::random_hex()?;
        let time = now(&mut t).await?;
        sqlx::query("INSERT INTO practice_payouts(id,account,wallet,amount_micro_usd,created_ns) VALUES($1,$2,$3,$4::text::numeric,$5)").bind(&key).bind(&q.account).bind(&id.wallet_hex).bind(&q.amount_micro_usd).bind(time).execute(&mut *t).await?;
        let event = json!({"simulated":true,"eligibility":"not_evaluated","balance_effect":"none","settlement":"not_sent","amount_micro_usd":q.amount_micro_usd});
        sqlx::query("INSERT INTO practice_payout_events(payout_id,event,recorded_ns,payload,sha256) VALUES($1,'queued',$2,$3,$4)").bind(&key).bind(time).bind(&event).bind(digest(&serde_json::to_vec(&event).map_err(|_|unavailable())?)).execute(&mut *t).await?;
        bind_request(&mut t, &id.wallet_hex, "payout", &q.request_id, &body, &key).await?;
        (key, false)
    };
    let value = payout_value(&mut t, &id.wallet_hex, &key).await?;
    t.commit().await?;
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","payout":value,"duplicate":duplicate}),
    ))
}
async fn payout_cancel(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(q): Json<CancelRequest>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, true).await?;
    auth::hex_id(&q.request_id)?;
    auth::hex_id(&key)?;
    let body = json!({"payout_id":key,"request_id":q.request_id});
    let mut t = tx(&app.store).await?;
    let op = "payout_cancel";
    let duplicate = request(&mut t, &id.wallet_hex, op, &q.request_id, &body)
        .await?
        .is_some();
    let value = payout_value(&mut t, &id.wallet_hex, &key).await?;
    if !duplicate {
        if value["state"] != "cancelled" {
            let time = now(&mut t).await?;
            let event = json!({"simulated":true,"eligibility":"not_evaluated","balance_effect":"none","settlement":"not_sent"});
            sqlx::query("INSERT INTO practice_payout_events(payout_id,event,recorded_ns,payload,sha256) VALUES($1,'cancelled',$2,$3,$4)").bind(&key).bind(time).bind(&event).bind(digest(&serde_json::to_vec(&event).map_err(|_|unavailable())?)).execute(&mut *t).await?;
        }
        bind_request(&mut t, &id.wallet_hex, op, &q.request_id, &body, &key).await?;
    }
    let value = payout_value(&mut t, &id.wallet_hex, &key).await?;
    t.commit().await?;
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","payout":value,"duplicate":duplicate}),
    ))
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PayoutPage {
    limit: Option<String>,
    after: Option<String>,
}
async fn payout_list(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<PayoutPage>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let n = crate::purchase::model::decimal(q.limit.as_deref().unwrap_or("25"))?;
    if !(1..=100).contains(&n) {
        return Err(ApiError::invalid());
    }
    let after = q.after.unwrap_or_default();
    if !after.is_empty() {
        auth::hex_id(&after)?;
    }
    let mut t = app.store.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *t)
        .await?;
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM practice_payouts WHERE wallet=$1 AND id>$2 ORDER BY id LIMIT $3",
    )
    .bind(&id.wallet_hex)
    .bind(after)
    .bind(n as i64 + 1)
    .fetch_all(&mut *t)
    .await?;
    let more = keys.len() > n as usize;
    let mut rows = Vec::new();
    for key in keys.iter().take(n as usize) {
        rows.push(payout_value(&mut t, &id.wallet_hex, key).await?);
    }
    let next = if more {
        rows.last().map(|r| r["id"].clone()).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    t.commit().await?;
    Ok(Json(
        json!({"api_version":"1","practice_version":"1","rows":rows,"has_more":more,"next_after":next}),
    ))
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/practice/context", get(context))
        .route("/v1/practice/accounts", post(enroll))
        .route(
            "/v1/practice/accounts/{account}/signing-window",
            post(signing_window),
        )
        .route("/v1/practice/accounts/{account}/ledger", get(ledger))
        .route("/v1/practice/accounts/{account}/prices", get(prices))
        .route(
            "/v1/practice/accounts/{account}/orders/{nonce}",
            get(signed_order),
        )
        .route("/v1/practice/payouts", get(payout_list).post(payout_create))
        .route("/v1/practice/payouts/{id}/cancel", post(payout_cancel))
}

async fn advance(store: &Store, key: &str) -> anyhow::Result<()> {
    // Recover committed/unprocessed input first. The runtime remains confined to its existing OS thread.
    let (next, processed): (i64, i64) =
        sqlx::query_as("SELECT next_input-1,processed_input FROM accounts WHERE account=$1")
            .bind(key)
            .fetch_one(store.pool())
            .await?;
    if next > processed {
        setl8_execution::run_once(
            store.clone(),
            key.into(),
            format!("practice-{}", std::process::id()),
            30_000,
        )
        .await?;
    }
    let mut t = store.pool().begin().await?;
    sqlx::query("SET LOCAL lock_timeout='1s'")
        .execute(&mut *t)
        .await?;
    let r=sqlx::query("SELECT p.*,a.next_input,a.view FROM practice_accounts p JOIN accounts a USING(account) WHERE p.account=$1 FOR UPDATE OF p").bind(key).fetch_one(&mut *t).await?;
    if r.get::<Option<String>, _>("blocked_reason").is_some() {
        return Ok(());
    }
    if let Some(window) = r.get::<Option<String>, _>("signing_window_id") {
        let active:bool=sqlx::query_scalar("SELECT expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000) FROM practice_signing_windows WHERE id=$1").bind(window).fetch_one(&mut *t).await?;
        if active {
            sqlx::query("UPDATE practice_accounts SET worker_seen_ns=floor(extract(epoch FROM clock_timestamp())*1000000000) WHERE account=$1").bind(key).execute(&mut *t).await?;
            t.commit().await?;
            return Ok(());
        }
        sqlx::query("UPDATE practice_accounts SET signing_window_id=NULL WHERE account=$1")
            .bind(key)
            .execute(&mut *t)
            .await?;
    }
    let view: Option<Value> = r.get("view");
    let active = view.as_ref().is_some_and(|v| {
        v["positions"].as_array().is_some_and(|a| !a.is_empty())
            || v["pending"].as_array().is_some_and(|a| !a.is_empty())
    });
    if !r.get::<bool, _>("dirty") && !active {
        sqlx::query("UPDATE practice_accounts SET worker_seen_ns=floor(extract(epoch FROM clock_timestamp())*1000000000) WHERE account=$1").bind(key).execute(&mut *t).await?;
        t.commit().await?;
        return Ok(());
    }
    let count = r.get::<i64, _>("next_input") - 1;
    if count + 3 > LIMIT {
        sqlx::query(
            "UPDATE practice_accounts SET blocked_reason='practice_input_limit' WHERE account=$1",
        )
        .bind(key)
        .execute(&mut *t)
        .await?;
        t.commit().await?;
        return Ok(());
    }
    let second = r.get::<i64, _>("clock") + 1;
    let step = r.get::<i64, _>("replay_step") + 1;
    let (s, evidence) = sample(key, step, second)?;
    let sample = Store::append_in(&mut t, key, &format!("practice:sample:{step}"), &s).await?;
    let tick = Store::append_in(
        &mut t,
        key,
        &format!("practice:tick:{step}"),
        &Input::Tick { now: second + 1 },
    )
    .await?;
    let drain = Store::append_in(
        &mut t,
        key,
        &format!("practice:drain:{step}"),
        &Input::Drain {
            policy: DrainPolicy::default(),
        },
    )
    .await?;
    sqlx::query("INSERT INTO practice_frames(account,step,execution_second,sample_input_seq,tick_input_seq,drain_input_seq,payload,sha256) VALUES($1,$2,$3,$4,$5,$6,$7,$8)").bind(key).bind(step).bind(second).bind(sample.input_seq).bind(tick.input_seq).bind(drain.input_seq).bind(&evidence).bind(digest(&serde_json::to_vec(&evidence)?)).execute(&mut *t).await?;
    sqlx::query("UPDATE practice_accounts SET clock=$2,replay_step=$3,dirty=false,worker_seen_ns=floor(extract(epoch FROM clock_timestamp())*1000000000) WHERE account=$1").bind(key).bind(second+1).bind(step).execute(&mut *t).await?;
    t.commit().await?;
    setl8_execution::run_once(
        store.clone(),
        key.into(),
        format!("practice-{}", std::process::id()),
        30_000,
    )
    .await?;
    Ok(())
}
fn retryable(error: &anyhow::Error) -> bool {
    if error
        .to_string()
        .contains("account lease held or account missing")
    {
        return true;
    }
    if let Some(error) = error.downcast_ref::<sqlx::Error>() {
        return match error {
            sqlx::Error::PoolTimedOut | sqlx::Error::Io(_) | sqlx::Error::Tls(_) => true,
            sqlx::Error::Database(e) => e.code().is_some_and(|c| {
                matches!(
                    c.as_ref(),
                    "55P03" | "57014" | "40001" | "40P01" | "57P01" | "08006"
                )
            }),
            _ => false,
        };
    }
    false
}
async fn cycle(store: &Store, key: &str) -> anyhow::Result<()> {
    let held:Option<String>=sqlx::query_scalar("SELECT CASE WHEN lease_until>clock_timestamp() THEN floor(extract(epoch FROM lease_until)*1000000000)::numeric::text END FROM accounts WHERE account=$1").bind(key).fetch_one(store.pool()).await?;
    if let Some(until) = held {
        sqlx::query("UPDATE practice_accounts SET worker_state='waiting_for_lease',retry_after_ns=$2::text::numeric+250000000,worker_seen_ns=floor(extract(epoch FROM clock_timestamp())*1000000000) WHERE account=$1").bind(key).bind(until).execute(store.pool()).await?;
        return Ok(());
    }
    match advance(store, key).await {
        Ok(()) => {
            sqlx::query("UPDATE practice_accounts SET worker_state='ready',retry_count=0,retry_after_ns=0 WHERE account=$1").bind(key).execute(store.pool()).await?;
        }
        Err(error) if retryable(&error) => {
            sqlx::query("UPDATE practice_accounts SET worker_state='waiting_for_storage',retry_count=least(retry_count+1,10),retry_after_ns=floor(extract(epoch FROM clock_timestamp())*1000000000)+least(3*(1::bigint<<least(retry_count,3)),30)*1000000000 WHERE account=$1").bind(key).execute(store.pool()).await?;
        }
        Err(_) => {
            sqlx::query("UPDATE practice_accounts SET blocked_reason='practice_worker_recovery_required',worker_state='blocked' WHERE account=$1").bind(key).execute(store.pool()).await?;
        }
    }
    Ok(())
}
pub fn worker(store: Store, stopping: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            let keys=sqlx::query_scalar::<_,String>("SELECT account FROM practice_accounts WHERE blocked_reason IS NULL AND retry_after_ns<=floor(extract(epoch FROM clock_timestamp())*1000000000) ORDER BY account LIMIT 16").fetch_all(store.pool()).await;
            if let Ok(keys) = keys {
                for key in keys {
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = cycle(&store, &key).await;
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    })
}
