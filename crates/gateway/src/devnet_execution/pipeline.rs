//! Durable purchase observation controller. No browser evidence uploads or authority actions.
use super::*;
use anyhow::{ensure, Context, Result};
async fn source(
    store: &Store,
    job: &str,
    slots: &Value,
    operator: &str,
) -> Result<origin::OperatorOrigin> {
    let ids = &slots[operator];
    let id = |key: &str| {
        ids[key]
            .as_str()
            .map(str::to_string)
            .with_context(|| format!("reviewed {operator}/{key} slot absent"))
    };
    // Receipt/status first; current state and program evidence must not predate this purchase.
    let transaction = rpc::capture(store, job, &id("transaction")?).await?;
    let status = rpc::capture(store, job, &id("status")?).await?;
    let genesis = rpc::capture(store, job, &id("genesis")?).await?;
    let programs = rpc::capture(store, job, &id("programs")?).await?;
    let state = rpc::capture(store, job, &id("state")?).await?;
    Ok(origin::OperatorOrigin {
        genesis,
        programs,
        state,
        transaction,
        status,
        program_roles: [
            "lev_program",
            "lev_program_data",
            "vault_program",
            "vault_program_data",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        state_roles: [
            "market",
            "config",
            "ruleset",
            "trading",
            "wallet",
            "registry",
            "vault",
            "trader_state",
            "clock",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
    })
}
/// Receipt waits spend distinct immutable reviewed slots. Null is evidence of pending
/// observation, never proof of absence and never permission to retry an already claimed slot.
async fn purchase_slots(
    store: &Store,
    job: &str,
    signature: &str,
    plan: &Value,
    created: u64,
) -> Result<Option<Value>> {
    let index: i64 =
        sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_origin_waits WHERE job_id=$1")
            .bind(job)
            .fetch_one(store.pool())
            .await?;
    let rounds = plan["origin_receipt_rounds"]
        .as_array()
        .context("explicit purchase finality read budget")?;
    let index = usize::try_from(index)?;
    ensure!(
        !rounds.is_empty() && rounds.len() <= 3 && index < rounds.len(),
        "purchase finality read budget exhausted; reconcile original signature"
    );
    let round = &rounds[index];
    let delay = round["not_before_elapsed_ns"]
        .as_str()
        .context("explicit purchase observation schedule")?
        .parse::<u64>()?;
    ensure!(
        delay <= 120_000_000_000,
        "bounded purchase finality schedule"
    );
    if store.host_time_ns().await?
        < created
            .checked_add(delay)
            .context("purchase schedule overflow")?
    {
        return Ok(None);
    }
    let mut slots = plan["origin_slots"].clone();
    let mut pending = false;
    let mut evidence = Vec::new();
    for operator in ["solana_public_devnet", "onfinality_public_devnet"] {
        let ids = &round["slots"][operator];
        let tx = rpc::planned(
            store,
            job,
            plan,
            ids["transaction"]
                .as_str()
                .context("purchase transaction slot")?,
        )
        .await?;
        let status = rpc::planned(
            store,
            job,
            plan,
            ids["status"].as_str().context("purchase status slot")?,
        )
        .await?;
        ensure!(
            tx.operator == operator
                && tx.method == "getTransaction"
                && tx.params
                    == json!([signature,{"commitment":"finalized","encoding":"base64","maxSupportedTransactionVersion":0}])
                && status.operator == operator
                && status.method == "getSignatureStatuses"
                && status.params == json!([[signature],{"searchTransactionHistory":true}]),
            "purchase finalized receipt scope"
        );
        let t = tx.response()?;
        let s = status.response()?;
        let statuses = s["value"].as_array().context("purchase status")?;
        ensure!(statuses.len() == 1, "single purchase status");
        let v = &statuses[0];
        if !v.is_null() {
            ensure!(
                v.get("err") == Some(&Value::Null),
                "purchase transaction failed; reconcile"
            );
        }
        pending |= t.is_null() || v.is_null() || v["confirmationStatus"] != "finalized";
        slots[operator]["transaction"] = ids["transaction"].clone();
        slots[operator]["status"] = ids["status"].clone();
        evidence.push(
            json!({"operator":operator,"transaction":tx.reference()?,"status":status.reference()?}),
        );
    }
    if pending {
        let n = store.host_time_ns().await?;
        let bytes = serde_json::to_vec(
            &json!({"format":"setl8-devnet-purchase-finality-wait-v1","job_id":job,"round":index,"signature":signature,"sources":evidence,"absence_not_established":true}),
        )?;
        let mut t = store.pool().begin().await?;
        sqlx::query("INSERT INTO devnet_rehearsal_origin_waits(job_id,round,evidence_bytes,evidence_sha256,received_ns) VALUES($1,$2,$3,$4,$5::text::numeric)").bind(job).bind(i32::try_from(index)?).bind(&bytes).bind(digest(&bytes)).bind(n.to_string()).execute(&mut *t).await?;
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='waiting_for_finality',blocked_reason=NULL WHERE job_id=$1").bind(job).execute(&mut *t).await?;
        t.commit().await?;
        return Ok(None);
    }
    Ok(Some(slots))
}
pub(super) async fn step(store: &Store) -> Result<()> {
    // A separate transaction holds one driver lock across async capture/sidecar work.
    // Cancellation rolls it back; a pooled session can never retain a session advisory lock.
    let mut driver = store.pool().begin().await?;
    let owned: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
        .fetch_one(&mut *driver)
        .await?;
    if !owned {
        return Ok(());
    }

    let mut t = write(store)
        .await
        .map_err(|_| anyhow::anyhow!("pipeline store unavailable"))?;
    let row=sqlx::query("SELECT j.job_id,j.kind,r.expected_account,j.hint,j.hint_sha256,j.run_id,r.wallet,r.expected_account_address,r.challenge_id::text AS challenge,r.tier_index,r.size_micro::text AS size,r.plan_bytes,r.plan_sha256,j.created_ns::text AS job_created FROM devnet_rehearsal_jobs j JOIN devnet_rehearsal_runs r USING(run_id) WHERE j.kind IN ('purchase_origin','market_source','whole_close_source') AND j.state IN ('queued','observing','waiting_for_finality') ORDER BY j.created_ns LIMIT 1 FOR UPDATE OF j SKIP LOCKED").fetch_optional(&mut *t).await?;
    let Some(r) = row else {
        t.commit().await?;
        return Ok(());
    };
    let job: String = r.get("job_id");
    let bytes: Vec<u8> = r.get("plan_bytes");
    ensure!(
        digest(&bytes) == r.get::<String, _>("plan_sha256"),
        "run plan byte mismatch"
    );
    let plan: Value = serde_json::from_slice(&bytes)?;
    if plan["read_driver_enabled"] != true {
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='blocked',blocked_reason='read_policy_not_armed' WHERE job_id=$1").bind(job).execute(&mut *t).await?;
        t.commit().await?;
        return Ok(());
    }
    let hint: Value = r.get("hint");
    ensure!(
        digest(&serde_json::to_vec(&hint)?) == r.get::<String, _>("hint_sha256"),
        "purchase hint record mismatch"
    );
    let signature = hint["signature"].as_str().unwrap_or_default().to_string();
    let kind: String = r.get("kind");
    let slots = plan["rpc_slots"]
        .as_array()
        .context("immutable bounded read slot plan")?;
    ensure!(
        slots.len() <= 128,
        "run read slot budget exceeds implementation bound"
    );
    for slot in slots.iter().filter(|s| s["job_id"] == job) {
        let slot_id = slot["slot_id"].as_str().context("planned slot id")?;
        let params = match rpc::resolve_params(&slot["params"], &hint) {
            Ok(p) => p,
            Err(e) if kind == "post_journal" => {
                let _ = e;
                continue;
            }
            Err(e) => return Err(e),
        };
        let params_sha = digest(&serde_json::to_vec(&params)?);
        let cap = slot["max_bytes"].as_u64().context("planned response cap")?;
        let expires = slot["expires_unix_ns"]
            .as_str()
            .context("planned slot expiry")?;
        sqlx::query("INSERT INTO devnet_rehearsal_rpc_slots(slot_id,run_id,job_id,operator,method,params,params_sha256,max_bytes,expires_ns) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9::text::numeric) ON CONFLICT DO NOTHING").bind(slot_id).bind(r.get::<String,_>("run_id")).bind(&job).bind(slot["operator"].as_str().context("planned operator")?).bind(slot["method"].as_str().context("planned read method")?).bind(&params).bind(params_sha).bind(i32::try_from(cap)?).bind(expires).execute(&mut *t).await?;
    }
    sqlx::query("UPDATE devnet_rehearsal_jobs SET state='observing' WHERE job_id=$1")
        .bind(&job)
        .execute(&mut *t)
        .await?;
    t.commit().await?;
    let result=(async {
        if kind=="purchase_origin" {
            let Some(origin_slots)=purchase_slots(store,&job,&signature,&plan,r.get::<String,_>("job_created").parse()?).await? else {return Ok(());};
            let primary=source(store,&job,&origin_slots,"solana_public_devnet").await?;
            let secondary=source(store,&job,&origin_slots,"onfinality_public_devnet").await?;
            let run=json!({"_job_id":job,"run_id":r.get::<String,_>("run_id"),"trader":bs58::encode(hex::decode(r.get::<String,_>("wallet"))?).into_string(),"account_address":r.get::<String,_>("expected_account_address"),"challenge_id":r.get::<String,_>("challenge"),"tier_index":r.get::<i32,_>("tier_index").to_string(),"size_micro":r.get::<String,_>("size"),"mint":plan["mint"]});
            let (verified,_proof)=origin::verify(store,&run,&signature,[primary,secondary]).await?;
            import_verified_origin(store,verified).await
        } else {
            let phase=if kind=="market_source"{"open"}else{"close"};let account:String=r.get("expected_account");
            ensure!(hint["account"]==account&&hint["stage"]==if phase=="open"{"Market"}else{"Close"},"source job armed subject mismatch");
            let before=stage::verify(store,&job,&plan,phase,&account,false).await?;
            stage::persist(store,&job,&before).await?;
            let (frame,received)=verifier::run(store,&job,&r.get::<String,_>("run_id"),phase,&plan).await?;
            // Independent NEW planned captures after acquisition; never replay preflight as current.
            let after=stage::verify(store,&job,&plan,phase,&account,true).await?;
            stage::persist(store,&job,&after).await?;
            let burst=verifier::consume(store,&job,&frame,received,&after,phase,&plan).await?;
            import_verified_go(store,burst).await?;
            Ok(())
        }
    }).await;
    if let Err(error) = result {
        // Unknown/incomplete one-use capture never becomes another network attempt on a GET or timeout.
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='unknown',blocked_reason=$2 WHERE job_id=$1 AND state IN ('observing','waiting_for_finality')").bind(job).bind(format!("trusted_pipeline_reconciliation_required: {error:#}")).execute(store.pool()).await?;
    }
    Ok(())
}
