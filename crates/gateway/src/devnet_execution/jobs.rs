//! Narrow durable owner triggers; browser hints never enroll an evaluator account.
use super::*;
use serde::Deserialize;
const SELECT:&str="SELECT j.*,r.expected_account,r.expected_account_address FROM devnet_rehearsal_jobs j JOIN devnet_rehearsal_runs r USING(run_id) ";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservePurchase {
    request_id: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareSource {
    request_id: String,
    stage: String,
}
fn terminal(state: &str) -> bool {
    matches!(
        state,
        "genesis_registered" | "source_ready" | "prepared_unsigned" | "blocked" | "unknown"
    )
}
fn hint_sha(hint: &Value) -> ApiResult<String> {
    Ok(digest(
        &serde_json::to_vec(hint).map_err(|_| unavailable())?,
    ))
}
fn view(r: &sqlx::postgres::PgRow, duplicate: bool) -> ApiResult<Value> {
    let hint: Value = r.get("hint");
    if hint_sha(&hint)? != r.get::<String, _>("hint_sha256") {
        return Err(unavailable());
    }
    let wallet =
        bs58::encode(hex::decode(r.get::<String, _>("wallet")).map_err(|_| unavailable())?)
            .into_string();
    let state: String = r.get("state");
    let kind: String = r.get("kind");
    let signature = hint["signature"].as_str();
    let signature_sha = signature
        .map(|s| bs58::decode(s).into_vec().map(|b| digest(&b)))
        .transpose()
        .map_err(|_| unavailable())?;
    Ok(
        json!({"api_version":"1","devnet_execution_version":"1","job_id":r.get::<String,_>("job_id"),"run_id":r.get::<String,_>("run_id"),"request_id":r.get::<String,_>("request_id"),"wallet":wallet,"subject":{"run_id":r.get::<String,_>("run_id"),"account":r.get::<String,_>("expected_account"),"account_address":r.get::<String,_>("expected_account_address"),"owner_wallet":wallet,"stage":match kind.as_str(){"market_source"=>Some("Market"),"whole_close_source"=>Some("Close"),"post_journal"=>hint["stage"].as_str().filter(|s|["Market","Close"].contains(s)),_=>None},"purchase_signature":signature,"purchase_signature_sha256":signature_sha,"basis":"armed_plan_not_origin_proof"},"kind":kind,"state":state,"blocked_reason":r.get::<Option<String>,_>("blocked_reason"),"evidence_ids":r.get::<Value,_>("evidence_ids"),"duplicate":duplicate,"polling":"read_only_no_acquisition","terminal":terminal(&state),"signing":"disabled","submission":"not_performed"}),
    )
}
async fn recover(
    t: &mut Tx<'_>,
    wallet: &str,
    request_id: &str,
) -> ApiResult<Option<sqlx::postgres::PgRow>> {
    Ok(
        sqlx::query(&format!("{SELECT} WHERE j.wallet=$1 AND j.request_id=$2"))
            .bind(wallet)
            .bind(request_id)
            .fetch_optional(&mut **t)
            .await?,
    )
}
fn same(r: &sqlx::postgres::PgRow, kind: &str, hint: &Value) -> ApiResult<()> {
    if r.get::<String, _>("kind") != kind || r.get::<String, _>("hint_sha256") != hint_sha(hint)? {
        return Err(blocked("devnet_operation_conflict_reconcile"));
    }
    Ok(())
}
async fn stored(t: &mut Tx<'_>, key: &str) -> ApiResult<sqlx::postgres::PgRow> {
    Ok(sqlx::query(&format!("{SELECT} WHERE j.job_id=$1"))
        .bind(key)
        .fetch_one(&mut **t)
        .await?)
}
async fn insert(
    t: &mut Tx<'_>,
    run: &str,
    wallet: &str,
    kind: &str,
    hint: &Value,
    request_id: &str,
    n: u64,
) -> ApiResult<Json<Value>> {
    let operation = if kind == "post_journal" {
        format!(
            "post_journal:{}",
            hint["stage"].as_str().ok_or_else(ApiError::invalid)?
        )
    } else {
        kind.to_string()
    };
    let mut identity = b"setl8-devnet-job-v1\0".to_vec();
    identity.extend(hex::decode(run).map_err(|_| unavailable())?);
    identity.extend(operation.as_bytes());
    let key = digest(&identity);
    sqlx::query("INSERT INTO devnet_rehearsal_jobs(job_id,run_id,wallet,kind,hint,hint_sha256,request_id,state,created_ns) VALUES($1,$2,$3,$4,$5,$6,$7,'queued',$8::text::numeric)").bind(&key).bind(run).bind(wallet).bind(kind).bind(hint).bind(hint_sha(hint)?).bind(request_id).bind(n.to_string()).execute(&mut **t).await?;
    Ok(Json(view(&stored(t, &key).await?, false)?))
}
async fn observe_purchase(
    State(app): State<App>,
    h: HeaderMap,
    Json(request): Json<ObservePurchase>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, true).await?;
    auth::hex_id(&request.request_id)?;
    if request.signature.len() > 90 {
        return Err(ApiError::invalid());
    }
    let signature = bs58::decode(&request.signature)
        .into_vec()
        .map_err(|_| ApiError::invalid())?;
    if signature.len() != 64 || bs58::encode(signature).into_string() != request.signature {
        return Err(ApiError::invalid());
    }
    let hint = json!({"signature":request.signature});
    let mut t = write(&app.store).await?;
    // Recover THIS immutable request, even after its original run expired; never latest-by-wallet.
    if let Some(r) = recover(&mut t, &id.wallet_hex, &request.request_id).await? {
        same(&r, "purchase_origin", &hint)?;
        let v = view(&r, true)?;
        t.commit().await?;
        return Ok(Json(v));
    }
    let n = now(&mut t).await?;
    let run=sqlx::query("SELECT * FROM devnet_rehearsal_runs WHERE wallet=$1 AND created_ns<=$2::text::numeric AND expires_ns>$2::text::numeric").bind(&id.wallet_hex).bind(n.to_string()).fetch_optional(&mut *t).await?.ok_or_else(||blocked("devnet_run_not_armed"))?;
    let plan: Vec<u8> = run.get("plan_bytes");
    if digest(&plan) != run.get::<String, _>("plan_sha256") {
        return Err(unavailable());
    }
    let run_id: String = run.get("run_id");
    if let Some(r) = sqlx::query(&format!(
        "{SELECT} WHERE j.run_id=$1 AND j.wallet=$2 AND j.kind='purchase_origin'"
    ))
    .bind(&run_id)
    .bind(&id.wallet_hex)
    .fetch_optional(&mut *t)
    .await?
    {
        same(&r, "purchase_origin", &hint)?;
        let v = view(&r, true)?;
        t.commit().await?;
        return Ok(Json(v));
    }
    let v = insert(
        &mut t,
        &run_id,
        &id.wallet_hex,
        "purchase_origin",
        &hint,
        &request.request_id,
        n,
    )
    .await?;
    t.commit().await?;
    Ok(v)
}
async fn source(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(request): Json<PrepareSource>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, true).await?;
    auth::hex_id(&key)?;
    auth::hex_id(&request.request_id)?;
    let kind = match request.stage.as_str() {
        "Market" => "market_source",
        "Close" => "whole_close_source",
        _ => return Err(ApiError::invalid()),
    };
    let hint = json!({"account":key,"stage":request.stage});
    let mut t = write(&app.store).await?;
    if let Some(r) = recover(&mut t, &id.wallet_hex, &request.request_id).await? {
        same(&r, kind, &hint)?;
        let v = view(&r, true)?;
        t.commit().await?;
        return Ok(Json(v));
    }
    account(&app.store, &id.wallet_hex, &key).await?;
    let run =
        sqlx::query("SELECT * FROM devnet_rehearsal_runs WHERE wallet=$1 AND expected_account=$2")
            .bind(&id.wallet_hex)
            .bind(&key)
            .fetch_optional(&mut *t)
            .await?
            .ok_or_else(|| blocked("devnet_run_not_armed"))?;
    let run_id: String = run.get("run_id");
    if let Some(r) = sqlx::query(&format!("{SELECT} WHERE j.run_id=$1 AND j.kind=$2"))
        .bind(&run_id)
        .bind(kind)
        .fetch_optional(&mut *t)
        .await?
    {
        same(&r, kind, &hint)?;
        let v = view(&r, true)?;
        t.commit().await?;
        return Ok(Json(v));
    }
    let n = now(&mut t).await?;
    let live:bool=sqlx::query_scalar("SELECT created_ns<=$2::text::numeric AND expires_ns>$2::text::numeric FROM devnet_rehearsal_runs WHERE run_id=$1").bind(&run_id).bind(n.to_string()).fetch_one(&mut *t).await?;
    if !live {
        return Err(blocked("devnet_run_expired"));
    }
    let barriers: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers WHERE account=$1)",
    )
    .bind(&key)
    .fetch_one(&mut *t)
    .await?;
    if barriers {
        return Err(blocked("devnet_reconciliation_required"));
    }
    let admitted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_intents WHERE account=$1 AND kind=$2)",
    )
    .bind(&key)
    .bind(if request.stage == "Market" {
        "market"
    } else {
        "whole_close"
    })
    .fetch_one(&mut *t)
    .await?;
    if admitted {
        return Err(blocked("finite_action_already_admitted"));
    }
    if request.stage == "Close" && publication(&app.store, &key).await? != "finalized" {
        return Err(blocked("prior_journal_not_finalized"));
    }
    let v = insert(
        &mut t,
        &run_id,
        &id.wallet_hex,
        kind,
        &hint,
        &request.request_id,
        n,
    )
    .await?;
    t.commit().await?;
    Ok(v)
}
async fn job(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = guard(&app, &h, false).await?;
    auth::hex_id(&key)?;
    let r = sqlx::query(&format!("{SELECT} WHERE j.job_id=$1 AND j.wallet=$2"))
        .bind(key)
        .bind(id.wallet_hex)
        .fetch_optional(app.store.pool())
        .await?
        .ok_or_else(ApiError::missing)?;
    Ok(Json(view(&r, false)?))
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/v1/devnet/execution/purchase-observations",
            post(observe_purchase),
        )
        .route(
            "/v1/devnet/execution/accounts/{account}/source-contexts",
            post(source),
        )
        .route("/v1/devnet/execution/jobs/{job_id}", get(job))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "owned disposable55460 metadata fixture; no chain/provider calls"]
    async fn request_recovery_subject_and_conflict_are_scoped() {
        let url = std::env::var("SETL8_DEVNET_CANDIDATE_TEST_DATABASE_URL").unwrap();
        assert_eq!(
            url,
            "postgresql://127.0.0.1:55460/setl8_devnet_candidate_test"
        );
        let store = Store::connect(&url).await.unwrap();
        let marker: String =
            sqlx::query_scalar("SELECT current_setting('setl8.validation_fixture')")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(marker, "devnet-consumer-v1");
        let wallet = hex::encode([45; 32]);
        let expected = hex::encode([46; 32]);
        let address = bs58::encode([46; 32]).into_string();
        let run = hex::encode([47; 32]);
        let req = hex::encode([48; 32]);
        let n = store.host_time_ns().await.unwrap();
        let plan = b"{\"fixture\":true}";
        sqlx::query("INSERT INTO devnet_rehearsal_runs(run_id,singleton,wallet,expected_account,expected_account_address,challenge_id,tier_index,size_micro,created_ns,expires_ns,backend_instance,plan_bytes,plan_sha256) VALUES($1,true,$2,$3,$4,0,0,2500000000,$5::text::numeric,$6::text::numeric,'isolated-fixture',$7,$8)").bind(&run).bind(&wallet).bind(&expected).bind(&address).bind((n-2_000_000_000).to_string()).bind((n-1_000_000_000).to_string()).bind(plan.as_slice()).bind(digest(plan)).execute(store.pool()).await.unwrap();
        let signature = bs58::encode([7; 64]).into_string();
        let hint = json!({"signature":signature});
        let mut t = store.pool().begin().await.unwrap();
        let Json(v) = insert(&mut t, &run, &wallet, "purchase_origin", &hint, &req, n)
            .await
            .unwrap();
        t.commit().await.unwrap();
        assert_eq!(v["request_id"], req);
        assert_eq!(v["subject"]["account"], expected);
        assert_eq!(v["subject"]["account_address"], address);
        assert_eq!(v["subject"]["purchase_signature_sha256"], digest(&[7; 64]));
        assert_eq!(v["subject"]["basis"], "armed_plan_not_origin_proof");
        assert_eq!(v["polling"], "read_only_no_acquisition");
        assert_eq!(v["terminal"], false);
        let mut t = store.pool().begin().await.unwrap();
        let r = recover(&mut t, &wallet, &req).await.unwrap().unwrap();
        same(&r, "purchase_origin", &hint).unwrap();
        assert_eq!(view(&r, true).unwrap()["job_id"], v["job_id"]);
        assert!(recover(&mut t, &hex::encode([49; 32]), &req)
            .await
            .unwrap()
            .is_none());
        assert!(recover(&mut t, &wallet, &hex::encode([50; 32]))
            .await
            .unwrap()
            .is_none());
        assert!(same(
            &r,
            "purchase_origin",
            &json!({"signature":bs58::encode([8;64]).into_string()})
        )
        .is_err());
        assert!(same(&r, "market_source", &hint).is_err());
        let current:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_runs WHERE wallet=$1 AND created_ns<=$2::text::numeric AND expires_ns>$2::text::numeric)").bind(&wallet).bind(n.to_string()).fetch_one(&mut *t).await.unwrap();
        assert!(
            !current,
            "expired operation recovered by exact request, not implicitly rearmed"
        );
        t.commit().await.unwrap();
        assert!(
            sqlx::query("UPDATE devnet_rehearsal_jobs SET hint='{}'::jsonb WHERE job_id=$1")
                .bind(v["job_id"].as_str().unwrap())
                .execute(store.pool())
                .await
                .is_err()
        );
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='unknown' WHERE job_id=$1")
            .bind(v["job_id"].as_str().unwrap())
            .execute(store.pool())
            .await
            .unwrap();
        let mut t = store.pool().begin().await.unwrap();
        let r = recover(&mut t, &wallet, &req).await.unwrap().unwrap();
        assert_eq!(view(&r, true).unwrap()["terminal"], true);
        assert_eq!(view(&r, true).unwrap()["state"], "unknown");
        t.commit().await.unwrap();
    }
}
