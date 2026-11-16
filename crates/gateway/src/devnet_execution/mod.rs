//! Genuine single-account BTC consumer. No browser origin upload, signer or publisher activation.
pub mod adapter;
mod broadcaster;
pub mod evidence;
mod jobs;
#[allow(dead_code)] // Connected by the armed job orchestrator; no caller capture uploads.
mod origin;
mod pipeline;
pub mod policy;
mod preflight;
pub mod publication;
mod publisher;
#[allow(dead_code)] // Default-off one-use driver; orchestration is under source review.
mod rpc;
mod signer_transport;
pub mod signing_work;
#[allow(dead_code)] // Used by source/publication stages as orchestration is connected.
mod stage;
#[allow(dead_code)] // Wired by the source job controller in this candidate.
mod verifier;
mod worker;
use crate::{
    auth, dev3000,
    error::{ApiError, ApiResult},
    App,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use setl8_common::{digest, AccountConfig, DrainPolicy, Input, Receipt, SignedIntent};
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};
pub use worker::worker;

const EXTENSION: &str =
    include_str!("../../../../development_migrations/0002_devnet_rehearsal.sql");
const SOURCE_SHA: &str = "b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f";
const DESCRIPTOR_SHA: &str = "077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6";
type Tx<'a> = Transaction<'a, Postgres>;
fn blocked(reason: &'static str) -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        reason,
        "Genuine devnet rehearsal admission is blocked; inspect exact context and reconcile",
    )
}
fn unavailable() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "devnet_consumer_unavailable",
        "Reviewed genuine devnet consumer not installed",
    )
}
pub async fn installed(store: &Store) -> ApiResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT to_regclass('public.devnet_rehearsal_schema') IS NOT NULL")
            .fetch_one(store.pool())
            .await?,
    )
}
pub async fn registered(store: &Store, key: &str) -> ApiResult<bool> {
    if !installed(store).await? {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_accounts WHERE account=$1)",
    )
    .bind(key)
    .fetch_one(store.pool())
    .await?)
}
pub async fn migrate(store: &Store) -> anyhow::Result<()> {
    dev3000::guard(store).await?;
    let mut t = store.pool().begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7044001)")
        .execute(&mut *t)
        .await?;
    let exists: bool =
        sqlx::query_scalar("SELECT to_regclass('public.devnet_rehearsal_schema') IS NOT NULL")
            .fetch_one(&mut *t)
            .await?;
    if exists {
        let h: String =
            sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
                .fetch_one(&mut *t)
                .await?;
        anyhow::ensure!(
            h == digest(EXTENSION.as_bytes()),
            "devnet extension drift; no implicit migration"
        );
    } else {
        sqlx::raw_sql(EXTENSION).execute(&mut *t).await?;
        sqlx::query("INSERT INTO devnet_rehearsal_schema(version,sha256) VALUES(1,$1)")
            .bind(digest(EXTENSION.as_bytes()))
            .execute(&mut *t)
            .await?;
    }
    t.commit().await?;
    Ok(())
}
async fn guard(app: &App, h: &HeaderMap, mutation: bool) -> ApiResult<auth::Identity> {
    let id = auth::identity(app, h).await?;
    if mutation {
        auth::require_csrf(h, &id)?;
    }
    if app.config.audience != dev3000::AUDIENCE {
        return Err(unavailable());
    }
    dev3000::guard(&app.store)
        .await
        .map_err(|_| unavailable())?;
    if !installed(&app.store).await? {
        return Err(unavailable());
    }
    let hash: String =
        sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
            .fetch_one(app.store.pool())
            .await?;
    if hash != digest(EXTENSION.as_bytes()) {
        return Err(unavailable());
    }
    Ok(id)
}
async fn now(t: &mut Tx<'_>) -> ApiResult<u64> {
    let n: String = sqlx::query_scalar(
        "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric::text",
    )
    .fetch_one(&mut **t)
    .await?;
    n.parse().map_err(|_| unavailable())
}
async fn write(store: &Store) -> ApiResult<Tx<'_>> {
    let mut t = store.pool().begin().await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *t)
        .await?;
    sqlx::query("SET LOCAL lock_timeout='1s'")
        .execute(&mut *t)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7044002)")
        .execute(&mut *t)
        .await?;
    Ok(t)
}
async fn account(store: &Store, wallet: &str, key: &str) -> ApiResult<Value> {
    let r=sqlx::query("SELECT r.*,a.next_input,a.processed_input FROM devnet_rehearsal_accounts r JOIN accounts a USING(account) WHERE r.account=$1 AND r.wallet=$2").bind(key).bind(wallet).fetch_optional(store.pool()).await?.ok_or_else(ApiError::missing)?;
    let barriers: Vec<String> = sqlx::query_scalar(
        "SELECT reason FROM devnet_rehearsal_barriers WHERE account=$1 ORDER BY id LIMIT 32",
    )
    .bind(key)
    .fetch_all(store.pool())
    .await?;
    let go:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_go WHERE account=$1 AND expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000))").bind(key).fetch_one(store.pool()).await?;
    Ok(
        json!({"account":key,"account_address":r.get::<String,_>("account_address"),"trader":bs58::encode(hex::decode(wallet).map_err(|_|unavailable())?).into_string(),"lane":"devnet_bounded_rehearsal","chain_origin":true,"synthetic":false,"runtime_admission":if !barriers.is_empty(){"blocked"}else if go{"source_go_ready"}else{"genesis_ready"},"blocked_reasons":barriers,"genesis_proof_sha256":r.get::<String,_>("genesis_proof_sha256"),"configuration_sha256":r.get::<String,_>("configuration_sha256"),"origin_evidence_ref":r.get::<String,_>("origin_evidence_ref"),"sdk_profile":"p30-devnet-2026-10-31-v1","max_market_intents":"1","max_whole_close_intents":"1","market":"0","local_execution":if r.get::<i64,_>("next_input")==1{"not_started"}else if r.get::<i64,_>("next_input")-1>r.get::<i64,_>("processed_input"){"received"}else{"processed"},"publication":"awaiting_reviewed_p30_adapter"}),
    )
}
async fn context(State(app): State<App>, h: HeaderMap) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, false).await?;
    let n = app.store.host_time_ns().await?;
    let key: Option<String> =
        sqlx::query_scalar("SELECT account FROM devnet_rehearsal_accounts WHERE wallet=$1")
            .bind(&id.wallet_hex)
            .fetch_optional(app.store.pool())
            .await?;
    let mut intent_policy = Value::Null;
    let mut quantity_policy = Value::Null;
    let mut a = Value::Null;
    let mut source = Value::Null;
    let mut clock = Value::Null;
    let mut actor_clock = Value::Null;
    let mut snapshot = Value::Null;
    let mut received = Value::Null;
    let mut source_age = Value::Null;
    let mut chain_age = Value::Null;
    let mut gate = "not_admitted";
    let mut reasons = vec!["trusted_pipeline_not_armed".to_string()];
    if adapter::compilation_state() != "reviewed_ready" {
        reasons.push("publisher_adapter_unavailable".into());
    }
    if let Some(key) = key {
        a = account(&app.store, &id.wallet_hex, &key).await?;
        let run:Option<(Vec<u8>,String)>=sqlx::query_as("SELECT plan_bytes,plan_sha256 FROM devnet_rehearsal_runs WHERE wallet=$1 AND expected_account=$2 AND created_ns<=$3::text::numeric AND expires_ns>$3::text::numeric").bind(&id.wallet_hex).bind(&key).bind(n.to_string()).fetch_optional(app.store.pool()).await?;
        if let Some((run, hash)) = run {
            if digest(&run) != hash {
                return Err(unavailable());
            }
            let plan: Value = serde_json::from_slice(&run).map_err(|_| unavailable())?;
            if [
                "intent_admission_enabled",
                "read_driver_enabled",
                "verifier_acquisition_enabled",
                "unsigned_publication_enabled",
                "finality_observation_enabled",
            ]
            .iter()
            .all(|k| plan[*k] == true)
            {
                reasons.retain(|r| r != "trusted_pipeline_not_armed");
            }
            if let Some(max) = plan["market_quantity_max_units"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|q| *q > 0 && *q <= 10_000)
            {
                let config = app.store.config(&key).await?;
                if let Some(m) = config.rules.markets.iter().find(|m| m.id == 0) {
                    let btc = format!("{}.{:06}", max / 1_000_000, max % 1_000_000)
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_string();
                    quantity_policy = json!({"scale":"1000000","max_units":max.to_string(),"max_btc":btc,"step_units":m.qty_step.to_string(),"min_units":m.qty_min.to_string(),"basis":"armed_run_plan","preflight":"required_before_new_admission"});
                    if plan["market_nonce"] == "1" && plan["close_nonce"] == "2" {
                        intent_policy = json!({"format":"setl8-devnet-fixed-first-run-intents-v1","account_size_micro":"2500000000","market_nonce":"1","whole_close_nonce":"2","market_max_units":max.to_string(),"market_qty_scale":"1000000","market_qty_step":m.qty_step.to_string(),"market_qty_min":m.qty_min.to_string(),"whole_close_qty":"0","nonce_allocator":false,"unknown_submission_blocks_next_action":true});
                    }
                }
            }
        }
        if intent_policy.is_null() {
            reasons.push("fixed_first_run_policy_unarmed".into());
        }
        if quantity_policy.is_null() {
            reasons.push("market_quantity_policy_unarmed".into());
        }

        a["publication"] = json!(publication(&app.store, &key).await?);
        for reason in a["blocked_reasons"].as_array().into_iter().flatten() {
            if let Some(s) = reason.as_str() {
                reasons.push(s.to_string());
            }
        }
        let v: Option<Value> = sqlx::query_scalar("SELECT view FROM accounts WHERE account=$1")
            .bind(&key)
            .fetch_one(app.store.pool())
            .await?;
        actor_clock = v.map(|v| v["clock"].clone()).unwrap_or(json!(app
            .store
            .config(&key)
            .await?
            .params
            .opened_time
            .to_string()));
        let market_used:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_intents WHERE account=$1 AND kind='market')").bind(&key).fetch_one(app.store.pool()).await?;
        let r=sqlx::query("SELECT observation,chain_snapshot_ref,chain_received_ns::text AS received,expires_ns::text AS expiry FROM devnet_rehearsal_go WHERE account=$1 AND stage=$2 ORDER BY created_ns DESC LIMIT 1")
            .bind(&key).bind(if market_used{"whole_close"}else{"market"}).fetch_optional(app.store.pool()).await?;
        if let Some(r) = r {
            source = r.get("observation");
            snapshot = json!(r.get::<String, _>("chain_snapshot_ref"));
            received = json!(r.get::<String, _>("received"));
            let source_ns = source["source_ns"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(unavailable)?;
            let chain_ns = r
                .get::<String, _>("received")
                .parse::<u64>()
                .map_err(|_| unavailable())?;
            let expiry = r
                .get::<String, _>("expiry")
                .parse::<u64>()
                .map_err(|_| unavailable())?;
            source_age = n
                .checked_sub(source_ns)
                .map(|a| json!(a.to_string()))
                .unwrap_or(Value::Null);
            chain_age = n
                .checked_sub(chain_ns)
                .map(|a| json!(a.to_string()))
                .unwrap_or(Value::Null);
            let actor = actor_clock
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .ok_or_else(unavailable)?;
            if n < expiry
                && chain_ns <= n
                && n - chain_ns <= policy::AGE
                && source_ns <= n
                && n - source_ns <= policy::AGE
                && i64::try_from(source_ns / 1_000_000_000).map_err(|_| unavailable())? >= actor
            {
                gate = "finite_go_ready";
                clock = json!((n / 1_000_000_000).to_string());
            } else {
                gate = "stale";
                reasons.push("finite_source_or_chain_go_stale".into());
            }
        } else {
            reasons.push("finite_source_go_missing".into());
        }
        if !a["blocked_reasons"].as_array().is_none_or(|r| r.is_empty()) {
            gate = "blocked";
            clock = Value::Null;
        }
    } else {
        reasons.push("trusted_genuine_genesis_origin_missing".into());
    }
    Ok(Json(
        json!({"api_version":"1","devnet_execution_version":"1","wallet":id.wallet,"scope":"one_genuine_genesis_account_btc_market_whole_close","account":a,"blocked_reasons":reasons,"clock_unix_s":clock,"actor_clock_unix_s":actor_clock,"backend_now_unix_ns":n.to_string(),"first_run_intent_policy":intent_policy,"market_quantity_policy":quantity_policy,"source_age_ns":source_age,"chain_snapshot_age_ns":chain_age,"source":source,"source_gate":gate,"chain_snapshot_ref":snapshot,"chain_snapshot_received_unix_ns":received,"signing":{"sdk_version":"0.1.0-dev.4","profile":"setl8-sdk-dev-v1","order_bytes":"48","message_bytes":"93","market_close_skew_seconds":"5","timestamp_rewrite":false,"backend_signs":false,"nonce_allocator":false},"publication_compilation":adapter::compilation_state(),"live_production_admission":false,"lifecycle":"operator_only"}),
    ))
}
/// Unforgeable outside this module. The reviewed SDK origin driver must supply this;
/// there is deliberately no serde/HTTP/CLI constructor before candidate adoption.
pub struct VerifiedOrigin {
    job_id: String,
    proof_bytes: Vec<u8>,
    config: AccountConfig,
    chain: Value,
    address: String,
    proof_sha: String,
    config_sha: String,
    evidence_ref: String,
    receipt: Value,
    received_ns: u64,
}
pub async fn import_verified_origin(store: &Store, origin: VerifiedOrigin) -> anyhow::Result<()> {
    dev3000::guard(store).await?;
    policy::check_genesis(&origin.config, &origin.chain)?;
    anyhow::ensure!(
        bs58::decode(&origin.address).into_vec()? == origin.config.params.account,
        "PDA hex/base58 mismatch"
    );
    let mut t = store.pool().begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7044002)")
        .execute(&mut *t)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_accounts")
        .fetch_one(&mut *t)
        .await?;
    anyhow::ensure!(
        count == 0,
        "only one explicitly admitted genuine account; no overwrite"
    );
    let n = now(&mut t)
        .await
        .map_err(|_| anyhow::anyhow!("database clock"))?;
    anyhow::ensure!(
        origin.received_ns <= n && n - origin.received_ns <= 60_000_000_000,
        "stale/future actual origin capture"
    );
    let key = hex::encode(origin.config.params.account);
    anyhow::ensure!(
        digest(&origin.proof_bytes) == origin.proof_sha,
        "original origin proof bytes mismatch"
    );
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_jobs j JOIN devnet_rehearsal_runs r USING(run_id) WHERE j.job_id=$1 AND j.kind='purchase_origin' AND j.state='observing' AND r.expected_account=$2 AND r.wallet=$3 AND r.expires_ns>$4::text::numeric)").bind(&origin.job_id).bind(&key).bind(hex::encode(origin.config.params.trader)).bind(n.to_string()).fetch_one(&mut *t).await?;
    anyhow::ensure!(allowed, "origin job/run no longer authorized");
    sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(&origin.proof_sha).bind(&origin.proof_bytes).execute(&mut *t).await?;

    let existing: Option<(i64, i64, Option<Value>)> = sqlx::query_as(
        "SELECT next_input,processed_input,view FROM accounts WHERE account=$1 FOR UPDATE",
    )
    .bind(&key)
    .fetch_optional(&mut *t)
    .await?;
    anyhow::ensure!(
        existing
            .is_none_or(|(next, processed, view)| next == 1 && processed == 0 && view.is_none()),
        "existing local history cannot be relabeled as genuine genesis"
    );
    Store::register_in(&mut t, &origin.config).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_accounts(singleton,account,wallet,account_address,genesis_proof_sha256,configuration_sha256,origin_evidence_ref,sdk_source_sha256,descriptor_sha256,registered_ns) VALUES(true,$1,$2,$3,$4,$5,$6,$7,$8,$9::text::numeric)").bind(&key).bind(hex::encode(origin.config.params.trader)).bind(origin.address).bind(&origin.proof_sha).bind(origin.config_sha).bind(origin.evidence_ref).bind(SOURCE_SHA).bind(DESCRIPTOR_SHA).bind(n.to_string()).execute(&mut *t).await?;
    sqlx::query("INSERT INTO chain_account_origins(network,account,slot,event_index,origin) VALUES('p30-devnet-rehearsal-v1',$1,$2,0,$3)").bind(&key).bind(origin.receipt["slot"].as_str().and_then(|s|s.parse::<i64>().ok()).ok_or_else(||anyhow::anyhow!("origin slot"))?).bind(origin.receipt).execute(&mut *t).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_worker_state(account,state) VALUES($1,'idle')")
        .bind(key)
        .execute(&mut *t)
        .await?;
    sqlx::query("UPDATE devnet_rehearsal_jobs SET state='genesis_registered',evidence_ids=jsonb_build_array($2::text),blocked_reason=NULL WHERE job_id=$1 AND state='observing'").bind(&origin.job_id).bind(&origin.proof_sha).execute(&mut *t).await?;
    t.commit().await?;
    Ok(())
}
/// A reviewed export/raw-hash/current-RPC verifier must construct this internally.
/// It is not browser input and has no public constructor while GO policy is pending.
pub struct VerifiedBurst {
    job_id: String,
    backend_received_ns: u64,
    account: String,
    stage: String,
    capture_ref: String,
    stream: String,
    sample: Value,
    original: Value,
    chain_snapshot_ref: String,
    chain_received_ns: u64,
    configuration_sha256: String,
}
pub async fn import_verified_go(store: &Store, burst: VerifiedBurst) -> anyhow::Result<String> {
    dev3000::guard(store).await?;
    anyhow::ensure!(
        ["market", "whole_close"].contains(&burst.stage.as_str()),
        "finite stage"
    );
    let mut t = store.pool().begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7044002)")
        .execute(&mut *t)
        .await?;
    let previous: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT id,observation_sha256,account,stage FROM devnet_rehearsal_go WHERE source_capture_ref=$1",
    )
    .bind(&burst.capture_ref)
    .fetch_optional(&mut *t)
    .await?;
    let observed_sha = digest(&serde_json::to_vec(&burst.original)?);
    if let Some((id, hash, account, stage)) = previous {
        anyhow::ensure!(
            account == burst.account && stage == burst.stage,
            "capture scope conflict"
        );
        anyhow::ensure!(hash == observed_sha, "capture identity conflict");
        return Ok(id);
    }
    let r=sqlx::query("SELECT r.configuration_sha256,a.view FROM devnet_rehearsal_accounts r JOIN accounts a USING(account) WHERE r.account=$1").bind(&burst.account).fetch_one(&mut *t).await?;
    anyhow::ensure!(
        r.get::<String, _>("configuration_sha256") == burst.configuration_sha256,
        "configuration barrier; no update API"
    );
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_jobs j JOIN devnet_rehearsal_runs r USING(run_id) WHERE j.job_id=$1 AND j.state='observing' AND r.expected_account=$2 AND j.kind=$3 AND r.expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000))").bind(&burst.job_id).bind(&burst.account).bind(if burst.stage=="market"{"market_source"}else{"whole_close_source"}).fetch_one(&mut *t).await?;
    anyhow::ensure!(allowed, "source job/run no longer authorized");
    let config = store.config(&burst.account).await?;
    let clock = r
        .get::<Option<Value>, _>("view")
        .as_ref()
        .and_then(|v| v["clock"].as_str())
        .map(|s| s.parse::<i64>())
        .transpose()?
        .unwrap_or(config.params.opened_time);
    let n = now(&mut t).await.map_err(|_| anyhow::anyhow!("clock"))?;
    anyhow::ensure!(
        burst.chain_received_ns <= n && n - burst.chain_received_ns <= policy::AGE,
        "stale/future chain consistency snapshot"
    );
    let previous_ns:Option<String>=sqlx::query_scalar("SELECT source_input->>'ts_ns' FROM devnet_rehearsal_go WHERE account=$1 ORDER BY created_ns DESC LIMIT 1").bind(&burst.account).fetch_optional(&mut *t).await?;
    anyhow::ensure!(
        burst.backend_received_ns <= n && n - burst.backend_received_ns < policy::AGE,
        "backend source receipt stale/future"
    );
    let input = policy::map_source(
        &burst.sample,
        &config,
        burst.backend_received_ns,
        previous_ns.map(|s| s.parse()).transpose()?,
        clock,
    )?;
    let id = auth::random_hex().map_err(|_| anyhow::anyhow!("entropy"))?;
    let verifier_ns = burst.sample["recv_ns"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("verifier receive"))?;
    let source_ns = burst.sample["source_ns"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("source timestamp"))?
        .parse::<u64>()?;
    let observation = json!({"identity":{"market":"0","symbol":"BTC","source":"2","feed_id":policy::FEED,"max_age_secs":"15"},"value_e18":burst.sample["price_e18"],"source_ns":source_ns.to_string(),"receive_ns":burst.backend_received_ns.to_string(),"verifier_receive_ns":verifier_ns,"provider_time_ns":burst.sample["provider_time_ns"],"timestamp_basis":burst.sample["timestamp_basis"],"metadata_evidence":burst.sample["metadata_ref"],"original_observation":burst.original});
    sqlx::query("INSERT INTO devnet_rehearsal_go(id,account,stage,source_stream,source_capture_ref,verifier_receive_ns,backend_receive_ns,observation,observation_sha256,chain_snapshot_ref,chain_received_ns,configuration_sha256,created_ns,expires_ns,source_input) VALUES($1,$2,$3,$4,$5,$6::text::numeric,$7::text::numeric,$8,$9,$10,$11::text::numeric,$12,$15::text::numeric,$13::text::numeric,$14)").bind(&id).bind(burst.account).bind(burst.stage).bind(burst.stream).bind(burst.capture_ref).bind(verifier_ns).bind(burst.backend_received_ns.to_string()).bind(observation).bind(observed_sha).bind(&burst.chain_snapshot_ref).bind(burst.chain_received_ns.to_string()).bind(burst.configuration_sha256).bind((source_ns+policy::AGE).min(n+policy::AGE).to_string()).bind(serde_json::to_value(input)?).bind(n.to_string()).execute(&mut *t).await?;
    sqlx::query("UPDATE devnet_rehearsal_jobs SET state='source_ready',blocked_reason=NULL,evidence_ids=jsonb_build_array($2::text,$3::text) WHERE job_id=$1 AND state='observing'").bind(&burst.job_id).bind(&id).bind(&burst.chain_snapshot_ref).execute(&mut *t).await?;
    t.commit().await?;
    Ok(id)
}

async fn publication(store: &Store, key: &str) -> ApiResult<String> {
    let unknown:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM (SELECT DISTINCT ON(work_id) state FROM devnet_rehearsal_publication_attempts WHERE account=$1 ORDER BY work_id,recorded_ns DESC,id DESC) p WHERE state IN ('unknown','blocked'))").bind(key).fetch_one(store.pool()).await?;
    if unknown {
        return Ok("unknown".into());
    }
    let current:Option<(String,String)>=sqlx::query_as("SELECT journal_seq,journal_hash FROM journal_work WHERE account=$1 ORDER BY work_id DESC LIMIT 1").bind(key).fetch_optional(store.pool()).await?;
    if let Some((seq, hash)) = current {
        let matched:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_finalized_heads WHERE account=$1 AND seq=$2::text::numeric AND journal_hash=$3)").bind(key).bind(&seq).bind(hash).fetch_one(store.pool()).await?;
        if matched {
            let unacknowledged:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_work_contexts c JOIN journal_work j USING(work_id) WHERE j.account=$1 AND j.journal_seq=$2 AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_signer_finality_acks a WHERE a.work_id=c.work_id))").bind(key).bind(&seq).fetch_one(store.pool()).await?;
            if unacknowledged {
                return Ok("pending".into());
            }
            return Ok("finalized".into());
        }
        return Ok("pending".into());
    }
    Ok("awaiting_reviewed_p30_adapter".into())
}
async fn ledger(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, false).await?;
    auth::hex_id(&key)?;
    let mut a = account(&app.store, &id.wallet_hex, &key).await?;
    a["publication"] = json!(publication(&app.store, &key).await?);
    let r=sqlx::query("SELECT view,(next_input-1)::text AS received,processed_input::text AS processed FROM accounts WHERE account=$1").bind(&key).fetch_one(app.store.pool()).await?;
    let journals: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM journal_work WHERE account=$1 ORDER BY work_id DESC LIMIT 16",
    )
    .bind(&key)
    .fetch_all(app.store.pool())
    .await?;
    let mut rows = Vec::new();
    for j in &journals {
        rows.extend(
            setl8_execution::journal_event_rows(
                &serde_json::from_value(j.clone()).map_err(|_| unavailable())?,
            )
            .map_err(|_| unavailable())?,
        );
    }
    let nonces: Vec<i64> = sqlx::query_scalar(
        "SELECT nonce FROM devnet_rehearsal_intents WHERE account=$1 ORDER BY nonce LIMIT 2",
    )
    .bind(&key)
    .fetch_all(app.store.pool())
    .await?;
    let worker:Value=sqlx::query_scalar("SELECT jsonb_build_object('state',state,'last_error',last_error,'retry_after_unix_ns',retry_after_ns::text) FROM devnet_rehearsal_worker_state WHERE account=$1").bind(&key).fetch_one(app.store.pool()).await?;
    let head:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('seq',seq::text,'journal_hash',journal_hash,'slot',slot::text,'evidence_ref',evidence_ref) FROM devnet_rehearsal_finalized_heads WHERE account=$1 ORDER BY seq DESC LIMIT 1").bind(&key).fetch_optional(app.store.pool()).await?;
    Ok(crate::reads::response(
        json!({"api_version":"1","devnet_execution_version":"1","account":a,"evaluator_state":r.get::<Option<Value>,_>("view"),"worker":worker,"received_through":r.get::<String,_>("received"),"processed_through":r.get::<String,_>("processed"),"used_nonces":nonces,"journals":journals,"execution_event_rows":rows,"complete_outcomes_available":false,"publication_finality_distinct":true,"finalized_chain_head":head}),
    ))
}
async fn recorded(
    State(app): State<App>,
    h: HeaderMap,
    Path((key, nonce)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, false).await?;
    auth::hex_id(&key)?;
    account(&app.store, &id.wallet_hex, &key).await?;
    let n: u32 = nonce.parse().map_err(|_| ApiError::invalid())?;
    let r=sqlx::query("SELECT i.input_seq,i.input,i.input_sha256,s.state,d.admitted_ns::text AS admitted,d.arrival_second::text AS arrival,d.sample_input_seq::text AS source_seq,d.arrival_tick_input_seq::text AS arrival_tick FROM ordered_inputs i JOIN intent_status s USING(account,input_seq) JOIN devnet_rehearsal_intents d ON d.account=i.account AND d.input_seq=i.input_seq WHERE i.account=$1 AND s.nonce=$2").bind(&key).bind(i64::from(n)).fetch_optional(app.store.pool()).await?.ok_or_else(ApiError::missing)?;
    let input: Value = r.get("input");
    Ok(Json(
        json!({"api_version":"1","devnet_execution_version":"1","account":key,"signed_intent":input["intent"],"input_seq":r.get::<i64,_>("input_seq").to_string(),"recorded_input_sha256":r.get::<String,_>("input_sha256"),"admitted_unix_ns":r.get::<String,_>("admitted"),"arrival_unix_s":r.get::<String,_>("arrival"),"source_input_seq":r.get::<String,_>("source_seq"),"arrival_tick_input_seq":r.get::<String,_>("arrival_tick"),"status":r.get::<String,_>("state"),"complete_outcomes_available":false}),
    ))
}
async fn intake(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(intent): Json<SignedIntent>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, true).await?;
    auth::hex_id(&key)?;
    account(&app.store, &id.wallet_hex, &key).await?;
    let receipt = admit(&app, &id, &key, &intent).await?;
    Ok(crate::reads::response(json!(receipt)))
}
pub async fn admit(
    app: &App,
    id: &auth::Identity,
    key: &str,
    intent: &SignedIntent,
) -> ApiResult<Receipt> {
    if app.config.audience != dev3000::AUDIENCE {
        return Err(unavailable());
    }
    dev3000::guard(&app.store)
        .await
        .map_err(|_| unavailable())?;
    let hash: String =
        sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
            .fetch_one(app.store.pool())
            .await?;
    if hash != digest(EXTENSION.as_bytes()) {
        return Err(unavailable());
    }
    let config = app.store.config(key).await?;
    if hex::encode(config.params.trader) != id.wallet_hex {
        return Err(ApiError::forbidden());
    }
    setl8_evaluator_service::verify_intent(&config, intent).map_err(|_| ApiError::auth())?;
    let mut t = write(&app.store).await?;
    let old: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ordered_inputs WHERE account=$1 AND request_key=$2)",
    )
    .bind(key)
    .bind(format!("intent:{}", intent.nonce))
    .fetch_one(&mut *t)
    .await?;
    if old {
        let r = Store::append_in(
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
                    "Nonce already bound to different signed bytes",
                )
            } else {
                e.into()
            }
        })?;
        t.commit().await?;
        return Ok(r);
    }
    let r=sqlx::query("SELECT r.*,a.view,a.next_input,a.processed_input,a.lease_epoch,COALESCE(a.lease_until>clock_timestamp(),false) AS worker_live FROM devnet_rehearsal_accounts r JOIN accounts a USING(account) WHERE r.account=$1 AND r.wallet=$2 FOR UPDATE OF a").bind(key).bind(&id.wallet_hex).fetch_optional(&mut *t).await?.ok_or_else(ApiError::missing)?;
    let barriers: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers WHERE account=$1)",
    )
    .bind(key)
    .fetch_one(&mut *t)
    .await?;
    if barriers {
        return Err(blocked("devnet_reconciliation_required"));
    }
    if r.get::<bool, _>("worker_live") {
        return Err(blocked("live_worker_busy"));
    }
    if r.get::<i64, _>("next_input") != r.get::<i64, _>("processed_input") + 1 {
        return Err(blocked("prior_ordered_input_pending"));
    }
    if r.get::<i64, _>("next_input") > 16 {
        return Err(blocked("finite_input_budget"));
    }
    let host_now = now(&mut t).await?;
    let plan:Vec<u8>=sqlx::query_scalar("SELECT plan_bytes FROM devnet_rehearsal_runs WHERE wallet=$1 AND expected_account=$2 AND created_ns<=$3::text::numeric AND expires_ns>$3::text::numeric").bind(&id.wallet_hex).bind(key).bind(host_now.to_string()).fetch_optional(&mut *t).await?.ok_or_else(||blocked("devnet_run_not_armed"))?;
    let plan: Value = serde_json::from_slice(&plan).map_err(|_| unavailable())?;
    if plan["intent_admission_enabled"] != true {
        return Err(blocked("trusted_pipeline_not_armed"));
    }

    if config.params.size_micro != 2_500_000_000 {
        return Err(blocked("finite_first_account_size_only"));
    }
    let order = setl8_sdk::decode_order(&intent.order).map_err(|_| ApiError::invalid())?;
    let kind = match order.kind {
        setl8_sdk::IntentKind::Market => "market",
        setl8_sdk::IntentKind::Close if order.qty == 0 => "whole_close",
        _ => return Err(blocked("finite_order_kind_unavailable")),
    };
    if plan["market_nonce"] != "1"
        || plan["close_nonce"] != "2"
        || intent.nonce != if kind == "market" { 1 } else { 2 }
    {
        return Err(blocked("fixed_first_run_reference_mismatch"));
    }
    if kind == "whole_close" {
        let exact_market:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_intents WHERE account=$1 AND kind='market' AND nonce=1)").bind(key).fetch_one(&mut *t).await?;
        if !exact_market {
            return Err(blocked("exact_market_reference_one_missing"));
        }
    }
    if order.market != 0
        || order.sl_e12 != 0
        || order.tp_e12 != 0
        || order.target_nonce != 0
        || order.price_e12 != 0
    {
        return Err(blocked("finite_btc_plain_order_only"));
    }
    if kind == "market" {
        let ceiling = plan["market_quantity_max_units"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| blocked("market_quantity_policy_unarmed"))?;
        let m = config
            .rules
            .markets
            .iter()
            .find(|m| m.id == 0)
            .ok_or_else(unavailable)?;
        policy::check_market_quantity(order.qty, m.qty_step, m.qty_min, ceiling)
            .map_err(|_| blocked("market_quantity_outside_armed_bounds"))?;
    }
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_intents WHERE account=$1 AND kind=$2)",
    )
    .bind(key)
    .bind(kind)
    .fetch_one(&mut *t)
    .await?;
    if used {
        return Err(blocked("finite_action_already_admitted"));
    }
    if kind == "whole_close" {
        let view: Value = r
            .get::<Option<Value>, _>("view")
            .ok_or_else(|| blocked("market_not_executed"))?;
        if view["positions"].as_array().is_none_or(|p| p.len() != 1) {
            return Err(blocked("market_not_executed"));
        }
        let seq = view["journal_seq"].as_str().ok_or_else(unavailable)?;
        let hash = view["journal_hash"].as_str().ok_or_else(unavailable)?;
        let finalized:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_finalized_heads WHERE account=$1 AND seq=$2::text::numeric AND journal_hash=$3)").bind(key).bind(seq).bind(hash).fetch_one(&mut *t).await?;
        if !finalized {
            return Err(blocked("prior_journal_not_finalized"));
        }
        let signer_pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM journal_work j
             JOIN devnet_rehearsal_work_contexts c USING(work_id)
             WHERE j.account=$1 AND j.journal_seq=$2
               AND NOT EXISTS (SELECT 1 FROM devnet_rehearsal_signer_finality_acks a
                               WHERE a.work_id=j.work_id))",
        )
        .bind(key)
        .bind(seq)
        .fetch_one(&mut *t)
        .await?;
        if signer_pending {
            return Err(blocked("prior_journal_signer_ack_pending"));
        }
    }
    let uncertain:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM (SELECT DISTINCT ON(work_id) state FROM devnet_rehearsal_publication_attempts WHERE account=$1 ORDER BY work_id,recorded_ns DESC,id DESC) p WHERE state IN ('prepared','reported','unknown','blocked'))").bind(key).fetch_one(&mut *t).await?;
    if uncertain {
        return Err(blocked("publication_inflight_or_unknown"));
    }
    let g=sqlx::query("SELECT *,expires_ns::text AS expiry,chain_received_ns::text AS chain_received FROM devnet_rehearsal_go WHERE account=$1 AND stage=$2 ORDER BY created_ns DESC LIMIT 1").bind(key).bind(kind).fetch_optional(&mut *t).await?.ok_or_else(||blocked("finite_source_go_missing"))?;
    let n = now(&mut t).await?;
    if n >= g
        .get::<String, _>("expiry")
        .parse::<u64>()
        .map_err(|_| unavailable())?
    {
        return Err(blocked("finite_source_go_expired"));
    }
    let chain_ns = g
        .get::<String, _>("chain_received")
        .parse::<u64>()
        .map_err(|_| unavailable())?;
    if chain_ns > n || n - chain_ns > policy::AGE {
        return Err(blocked("chain_consistency_snapshot_stale"));
    }
    if g.get::<String, _>("configuration_sha256") != r.get::<String, _>("configuration_sha256") {
        return Err(blocked("configuration_changed"));
    }
    let mut input: Input =
        serde_json::from_value(g.get("source_input")).map_err(|_| unavailable())?;
    let source_ns = if let Input::Sample {
        ts_ns,
        recv_ns,
        digest,
        ..
    } = &mut input
    {
        if *ts_ns > n || n - *ts_ns > policy::AGE || *digest != [0; 32] {
            return Err(blocked("source_mapping_invalid_or_stale"));
        }
        *recv_ns = n;
        *ts_ns
    } else {
        return Err(unavailable());
    };
    let arrival_second = i64::try_from(n / 1_000_000_000).map_err(|_| unavailable())?;
    let actor_clock = r
        .get::<Option<Value>, _>("view")
        .and_then(|v| v["clock"].as_str().and_then(|s| s.parse::<i64>().ok()))
        .unwrap_or(config.params.opened_time);
    if i64::try_from(source_ns / 1_000_000_000).map_err(|_| unavailable())? < actor_clock
        || arrival_second < actor_clock
    {
        return Err(blocked("source_or_host_behind_actor_clock"));
    }
    if !policy::order_time_is_admissible(order.client_time, arrival_second) {
        return Err(blocked("signed_intent_clock_stale"));
    }
    let audit_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_preflights WHERE account=$1")
            .bind(key)
            .fetch_one(&mut *t)
            .await?;
    if audit_count >= 32 {
        return Err(blocked("bounded_preflight_budget_exhausted"));
    }
    let quantity = if kind == "market" {
        order.qty
    } else {
        r.get::<Option<Value>, _>("view")
            .and_then(|v| {
                v["positions"][0]["qty"]
                    .as_str()
                    .and_then(|s| s.parse::<i128>().ok())
            })
            .and_then(|q| u64::try_from(q.unsigned_abs()).ok())
            .ok_or_else(|| blocked("close_quantity_unavailable"))?
    };
    let advisory = preflight::evaluate(
        app.store.clone(),
        key.to_string(),
        input.clone(),
        arrival_second,
        intent.clone(),
        quantity,
    )
    .await
    .map_err(|_| blocked("canonical_preflight_unavailable"))?;
    let preflight_id = preflight::record(&app.store, key, intent, &input, n, &advisory).await?;
    if !advisory.validated {
        return Err(blocked("no_validated_canonical_execution"));
    }
    if advisory.prefix_through != r.get::<i64, _>("processed_input")
        || r.get::<Option<Value>, _>("view")
            .is_some_and(|v| v != advisory.prefix_view)
    {
        return Err(blocked("preflight_prefix_changed"));
    }
    let commit_ns = now(&mut t).await?;
    let run_still_live:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_runs WHERE wallet=$1 AND expected_account=$2 AND created_ns<=$3::text::numeric AND expires_ns>$3::text::numeric)").bind(&id.wallet_hex).bind(key).bind(commit_ns.to_string()).fetch_one(&mut *t).await?;
    let fence:bool=sqlx::query_scalar("SELECT next_input=$2 AND processed_input=$3 AND lease_epoch=$4 AND NOT COALESCE(lease_until>clock_timestamp(),false) FROM accounts WHERE account=$1").bind(key).bind(r.get::<i64,_>("next_input")).bind(r.get::<i64,_>("processed_input")).bind(r.get::<i64,_>("lease_epoch")).fetch_one(&mut *t).await?;
    if !fence
        || !run_still_live
        || commit_ns
            >= g.get::<String, _>("expiry")
                .parse::<u64>()
                .map_err(|_| unavailable())?
        || source_ns > commit_ns
        || commit_ns - source_ns > policy::AGE
        || chain_ns > commit_ns
        || commit_ns - chain_ns > policy::AGE
    {
        return Err(blocked("preflight_expired_or_prefix_fence_changed"));
    }
    let sample = Store::append_in(
        &mut t,
        key,
        &format!("devnet:source:{}", g.get::<String, _>("id")),
        &input,
    )
    .await?;
    // Actual host arrival clock, not provider time or signed time. Source precedes it.
    let arrival_tick = Store::append_in(
        &mut t,
        key,
        &format!("devnet:arrival:{}", intent.nonce),
        &Input::Tick {
            now: arrival_second,
        },
    )
    .await?;
    let receipt = Store::append_in(
        &mut t,
        key,
        "",
        &Input::Intent {
            intent: intent.clone(),
        },
    )
    .await?;
    sqlx::query("INSERT INTO devnet_rehearsal_intents(account,nonce,kind,sample_input_seq,arrival_tick_input_seq,input_seq,admitted_ns,arrival_second,go_id,signed_intent_json_sha256,preflight_id,commit_ns) VALUES($1,$2,$3,$4,$5,$6,$7::text::numeric,$8,$9,$10,$11,$12::text::numeric)").bind(key).bind(i64::from(intent.nonce)).bind(kind).bind(sample.input_seq).bind(arrival_tick.input_seq).bind(receipt.input_seq).bind(n.to_string()).bind(arrival_second).bind(g.get::<String,_>("id")).bind(digest(&serde_json::to_vec(intent).map_err(|_|ApiError::invalid())?)).bind(preflight_id).bind(commit_ns.to_string()).execute(&mut *t).await?;
    t.commit().await?;
    Ok(receipt)
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .merge(jobs::routes())
        .route("/v1/devnet/execution/context", get(context))
        .route(
            "/v1/devnet/execution/accounts/{account}/ledger",
            get(ledger),
        )
        .route(
            "/v1/devnet/execution/accounts/{account}/intents",
            post(intake),
        )
        .route(
            "/v1/devnet/execution/accounts/{account}/intents/{nonce}",
            get(recorded),
        )
}
