//! Fresh two-operator BTC stage snapshot. Captures remain private one-use-driver values.
use super::*;
use anyhow::{ensure, Context, Result};
pub(super) struct Stage {
    pub account: String,
    pub configuration_sha256: String,
    pub evidence: Value,
    pub received_ns: u64,
}
pub(super) async fn one(
    store: &Store,
    job: &str,
    slots: &Value,
    operator: &str,
    plan: &Value,
    publication: bool,
) -> Result<(Value, Value, u64, Value)> {
    let id = |role: &str| {
        slots[operator][role]
            .as_str()
            .map(str::to_string)
            .context("reviewed stage slot missing")
    };
    let genesis = rpc::planned(store, job, plan, &id("genesis")?).await?;
    let programs = rpc::planned(store, job, plan, &id("programs")?).await?;
    let state = rpc::planned(store, job, plan, &id("state")?).await?;
    for c in [&genesis, &programs, &state] {
        ensure!(c.operator == operator, "stage operator mismatch");
    }
    ensure!(
        genesis.method == "getGenesisHash"
            && genesis.response()? == "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG",
        "stage genesis mismatch"
    );
    let roles: Vec<String> = [
        "lev_program",
        "lev_program_data",
        "vault_program",
        "vault_program_data",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let map = super::origin::records(&programs, &roles)?;
    let accounts: Vec<Value> = roles
        .iter()
        .map(|r| {
            let mut v = map[r].clone();
            v["role"] = json!(r);
            v
        })
        .collect();
    let program_slot = programs.response()?["context"]["slot"]
        .as_u64()
        .context("program slot")?;
    let images=adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"verify_programs","accounts":accounts,"context_slot":program_slot.to_string()})).await?;
    let mut roles: Vec<String> = [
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
    .collect();
    if publication {
        roles.push("evaluator".into());
    }
    let evaluator_lamports = if publication {
        state.response()?["value"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|a| a["lamports"].as_u64())
            .map(|n| n.to_string())
    } else {
        None
    };
    let mut records = super::origin::records(&state, &roles)?;
    for record in records
        .as_object_mut()
        .context("stage records")?
        .values_mut()
    {
        ensure!(record["executable"] == false, "executable state record");
        record
            .as_object_mut()
            .context("record")?
            .remove("executable");
    }
    let slot = state.response()?["context"]["slot"]
        .as_u64()
        .context("state context slot")?;
    let refs = [
        genesis.reference()?,
        programs.reference()?,
        state.reference()?,
    ];
    let received = genesis
        .received_ns
        .min(programs.received_ns)
        .min(state.received_ns);
    Ok((
        records,
        json!({"operator":operator,"slot":slot.to_string(),"images":images,"captures":refs,"evaluator_lamports":evaluator_lamports}),
        received,
        json!(slot.to_string()),
    ))
}
pub(super) async fn verify(
    store: &Store,
    job: &str,
    plan: &Value,
    phase: &str,
    key: &str,
    after: bool,
) -> Result<Stage> {
    let slot_phase = if after {
        format!("{phase}_after")
    } else {
        phase.to_string()
    };
    let slots = &plan["stage_slots"][&slot_phase];
    let (a, pa, ra, sa) = one(store, job, slots, "solana_public_devnet", plan, false).await?;
    let (b, pb, rb, sb) = one(store, job, slots, "onfinality_public_devnet", plan, false).await?;
    let mut aa = a.clone();
    let mut bb = b.clone();
    aa.as_object_mut().context("records")?.remove("clock");
    bb.as_object_mut().context("records")?.remove("clock");
    ensure!(aa == bb, "stage state/configuration disagreement");
    let r=sqlx::query("SELECT r.wallet,r.configuration_sha256,a.initial_config,a.view FROM devnet_rehearsal_accounts r JOIN accounts a USING(account) WHERE account=$1").bind(key).fetch_one(store.pool()).await?;
    let config: AccountConfig = serde_json::from_value(r.get("initial_config"))?;
    let trader = bs58::encode(config.params.trader).into_string();
    let request = |records: Value, slot: Value| json!({"format":"setl8-p30-actions-adapter-v1","operation":"read_origin","trader":trader,"challenge_id":config.params.challenge_id.to_string(),"size_micro":config.params.size_micro.to_string(),"records":records,"observed_slot":slot});
    let da = adapter::invoke(&request(a.clone(), sa)).await?;
    let db = adapter::invoke(&request(b.clone(), sb)).await?;
    ensure!(
        da["chain"] == db["chain"]
            && da["configuration_sha256"] == db["configuration_sha256"]
            && da["configuration_sha256"] == r.get::<String, _>("configuration_sha256"),
        "stage chain/configuration barrier"
    );
    ensure!(
        serde_json::from_value::<AccountConfig>(da["account_config"].clone())? == config,
        "unsupported historical configuration update"
    );
    let view = r
        .get::<Option<Value>, _>("view")
        .unwrap_or(setl8_evaluator_service::Runtime::new(&config)?.view());
    let chain = &da["chain"];
    ensure!(
        chain["account"] == key
            && chain["phase"] == "1"
            && chain["status"] == "0"
            && chain["held"] == "0"
            && chain["pass_pending"] == "0"
            && chain["seq"] == view["journal_seq"]
            && chain["journal_hash"] == view["journal_hash"]
            && chain["balance_micro"] == view["balance_micro"]
            && chain["flat"] == view["flat"],
        "stage canonical predecessor mismatch"
    );
    if phase == "open" {
        ensure!(
            chain["seq"] == "0" && chain["flat"] == true,
            "Market requires genuine genesis"
        );
    } else {
        ensure!(
            chain["flat"] == false
                && publication(store, key)
                    .await
                    .map_err(|_| anyhow::anyhow!("publication state"))?
                    == "finalized",
            "Close requires finalized Market predecessor"
        );
    }
    let n = store.host_time_ns().await?;
    let received = ra.min(rb);
    ensure!(
        received <= n && n - received < policy::AGE,
        "stage snapshot stale/future"
    );
    let clock_a = da["authenticated_clock"]["unix_s"]
        .as_str()
        .context("authenticated primary Clock")?
        .parse::<u64>()?;
    let clock_b = db["authenticated_clock"]["unix_s"]
        .as_str()
        .context("authenticated secondary Clock")?
        .parse::<u64>()?;
    let evidence = json!({"format":"setl8-devnet-fresh-stage-v1","phase":phase,"account":key,"configuration_sha256":da["configuration_sha256"],"immutable_context_sha256":plan["verifier_context_sha256"],"source_operator_snapshots":[pa,pb],"records":[a,b],"sdk_chain_time_unix_s":clock_a.min(clock_b).to_string(),"decoded":da});
    Ok(Stage {
        account: key.into(),
        configuration_sha256: r.get("configuration_sha256"),
        evidence,
        received_ns: received,
    })
}
pub(super) async fn persist(store: &Store, job: &str, stage: &Stage) -> Result<String> {
    let bytes = serde_json::to_vec(&stage.evidence)?;
    let sha = digest(&bytes);
    sqlx::query("INSERT INTO devnet_rehearsal_stage_contexts(job_id,received_ns,evidence_bytes,evidence_sha256) VALUES($1,$2::text::numeric,$3,$4)").bind(job).bind(stage.received_ns.to_string()).bind(bytes).bind(&sha).execute(store.pool()).await?;
    Ok(sha)
}
