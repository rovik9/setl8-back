//! Bounded unsigned producer only. Original committed journals and private RPC captures are
//! the only inputs. No signer client, submission transport, lifecycle or source acquisition.
use super::*;
use anyhow::{ensure, Context, Result};
use setl8_common::{JournalWork, Lease, ProcessingResult};
fn decimal(v: &Value) -> Result<u64> {
    let s = v.as_str().context("exact decimal")?;
    ensure!(
        !s.is_empty() && (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit()),
        "canonical decimal"
    );
    Ok(s.parse()?)
}
pub(super) fn base64(bytes: &[u8]) -> String {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let a = c[0];
        let b = *c.get(1).unwrap_or(&0);
        let d = *c.get(2).unwrap_or(&0);
        out.push(alphabet[usize::from(a >> 2)] as char);
        out.push(alphabet[usize::from(((a & 3) << 4) | (b >> 4))] as char);
        out.push(if c.len() > 1 {
            alphabet[usize::from(((b & 15) << 2) | (d >> 6))] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            alphabet[usize::from(d & 63)] as char
        } else {
            '='
        });
    }
    out
}
fn identity(run: &str, stage: &str) -> Result<String> {
    let mut b = b"setl8-devnet-job-v1\0".to_vec();
    b.extend(hex::decode(run)?);
    b.extend(format!("post_journal:{stage}").as_bytes());
    Ok(digest(&b))
}
async fn enqueue(store: &Store) -> Result<()> {
    let mut t = store.pool().begin().await?;
    let rows=sqlx::query("SELECT r.run_id,r.wallet,r.expected_account,i.kind,j.work_id FROM devnet_rehearsal_runs r JOIN devnet_rehearsal_accounts a ON a.account=r.expected_account JOIN devnet_rehearsal_intents i ON i.account=a.account JOIN devnet_rehearsal_drains d ON d.account=i.account AND d.nonce=i.nonce JOIN accounts core ON core.account=a.account JOIN journal_work j ON j.account=a.account AND j.input_seq=d.drain_input_seq WHERE core.processed_input>=d.drain_input_seq AND j.publication_state='pending' AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers b WHERE b.account=a.account) ORDER BY j.work_id LIMIT 2").fetch_all(&mut *t).await?;
    for r in rows {
        let run: String = r.get("run_id");
        let stage = if r.get::<String, _>("kind") == "market" {
            "Market"
        } else {
            "Close"
        };
        let id = identity(&run, stage)?;
        let hint = json!({"account":r.get::<String,_>("expected_account"),"stage":stage,"work_id":r.get::<i64,_>("work_id").to_string()});
        let n = now(&mut t).await.map_err(|_| anyhow::anyhow!("clock"))?;
        sqlx::query("INSERT INTO devnet_rehearsal_jobs(job_id,run_id,wallet,kind,hint,hint_sha256,request_id,state,created_ns) VALUES($1,$2,$3,'post_journal',$4,$5,$6,'queued',$7::text::numeric) ON CONFLICT DO NOTHING").bind(&id).bind(run).bind(r.get::<String,_>("wallet")).bind(&hint).bind(digest(&serde_json::to_vec(&hint)?)).bind(digest(format!("setl8-auto-publication-request-v1:{id}").as_bytes())).bind(n.to_string()).execute(&mut *t).await?;
    }
    t.commit().await?;
    Ok(())
}
async fn blob(store: &Store, sha: &str) -> Result<Vec<u8>> {
    let b: Vec<u8> =
        sqlx::query_scalar("SELECT body FROM devnet_rehearsal_evidence_blobs WHERE sha256=$1")
            .bind(sha)
            .fetch_one(store.pool())
            .await?;
    ensure!(digest(&b) == sha, "original evidence blob drift");
    Ok(b)
}
async fn policy_blob(store: &Store, plan: &Value, name: &str) -> Result<String> {
    let b = hex::decode(
        plan[format!("{name}_json_utf8_hex")]
            .as_str()
            .context("reviewed policy bytes")?,
    )?;
    ensure!(
        b.len() <= 32768 && digest(&b) == plan[format!("{name}_sha256")],
        "reviewed policy hash"
    );
    let _: Value = serde_json::from_slice(&b)?;
    let sha = digest(&b);
    sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(&sha).bind(b).execute(store.pool()).await?;
    Ok(sha)
}
struct Work {
    row: sqlx::postgres::PgRow,
    run: sqlx::postgres::PgRow,
    plan: Value,
    key: String,
    job: String,
    stage: String,
    work_id: i64,
    journal: JournalWork,
    batch: setl8_sdk::journal::JournalBatch,
    config: AccountConfig,
    lease: Lease,
    round: usize,
    stage_grant: Option<signer_transport::StageGrant>,
}
async fn snapshot(
    store: &Store,
    w: &Work,
    slots: &Value,
) -> Result<(Value, Value, Vec<Value>, Value, Value, u64)> {
    let (mut a, pa, ra, sa) =
        stage::one(store, &w.job, slots, "solana_public_devnet", &w.plan, true).await?;
    let (mut b, pb, rb, sb) = stage::one(
        store,
        &w.job,
        slots,
        "onfinality_public_devnet",
        &w.plan,
        true,
    )
    .await?;
    for record in [&mut a, &mut b] {
        let evaluator = record
            .as_object_mut()
            .context("records")?
            .remove("evaluator")
            .context("evaluator record")?;
        ensure!(
            evaluator["address"] == "9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7"
                && evaluator["owner"] == "11111111111111111111111111111111",
            "fee payer identity/owner"
        );
    }
    let decode = |records: &Value, slot: &Value| json!({"format":"setl8-p30-actions-adapter-v1","operation":"read_origin","trader":bs58::encode(w.config.params.trader).into_string(),"challenge_id":w.config.params.challenge_id.to_string(),"size_micro":w.config.params.size_micro.to_string(),"records":records,"observed_slot":slot});
    let da = adapter::invoke(&decode(&a, &sa)).await?;
    let db = adapter::invoke(&decode(&b, &sb)).await?;
    ensure!(
        da["chain"] == db["chain"]
            && da["configuration_sha256"] == db["configuration_sha256"]
            && da["configuration_sha256"] == w.row.get::<String, _>("configuration_sha256")
            && serde_json::from_value::<AccountConfig>(da["account_config"].clone())? == w.config
            && serde_json::from_value::<AccountConfig>(db["account_config"].clone())? == w.config,
        "publication configuration barrier"
    );
    let chain = &da["chain"];
    let seq = w
        .batch
        .first_seq
        .checked_sub(1)
        .context("first journal sequence")?;
    ensure!(
        chain["account"] == w.key
            && decimal(&chain["seq"])? == seq
            && chain["journal_hash"] == hex::encode(w.batch.prev_hash)
            && chain["phase"] == "1"
            && chain["status"] == "0"
            && chain["held"] == "0"
            && chain["pass_pending"] == "0",
        "finalized publication predecessor conflict"
    );
    let predecessor = if seq == 0 {
        let v = setl8_evaluator_service::Runtime::new(&w.config)?.view();
        json!({"b":v["balance_micro"],"flat":v["flat"],"phase":"1"})
    } else {
        let v:Value=sqlx::query_scalar("SELECT payload FROM journal_work WHERE account=$1 AND journal_seq=$2 AND publication_state='finalized'").bind(&w.key).bind(seq.to_string()).fetch_one(store.pool()).await?;
        v["account_after"].clone()
    };
    ensure!(
        chain["balance_micro"] == predecessor["b"] && chain["flat"] == predecessor["flat"],
        "finalized predecessor economic state mismatch"
    );
    let received = ra.min(rb);
    let n = store.host_time_ns().await?;
    ensure!(
        received <= n && n - received < policy::AGE,
        "fresh publication snapshot required"
    );
    let snap = evidence::snapshot_refs(
        [&a, &b],
        [pa["captures"][2].clone(), pb["captures"][2].clone()],
        [decimal(&sa)?, decimal(&sb)?],
        [&da, &db],
    )?;
    let mut images = evidence::images_ref(&pa["images"], &pa["captures"][1])?;
    images.extend(evidence::images_ref(&pb["images"], &pb["captures"][1])?);
    let clock = decimal(&snap["sdk_chain_time_unix_s"])?;
    let chosen = if decimal(&da["authenticated_clock"]["unix_s"])? == clock {
        a
    } else {
        b
    };
    let payer = json!([pa["evaluator_lamports"], pb["evaluator_lamports"]]);
    Ok((
        snap,
        chosen,
        images,
        json!([pa["captures"][0], pb["captures"][0]]),
        payer,
        received,
    ))
}
async fn prepare(store: &Store, w: &Work) -> Result<()> {
    ensure!(
        w.plan["unsigned_publication_enabled"] == true && w.plan["read_driver_enabled"] == true,
        "unsigned publication is not armed"
    );
    ensure!(
        w.config.params.size_micro == 2_500_000_000
            && w.plan["market_nonce"] == "1"
            && w.plan["close_nonce"] == "2",
        "fixed first-run account policy"
    );
    let rounds = w.plan["publication_rounds"][&w.stage]
        .as_array()
        .context("reviewed finalized-Clock/read budget")?;
    ensure!(
        !rounds.is_empty() && rounds.len() <= 3 && w.round < rounds.len(),
        "finalized Clock read budget exhausted; reconcile committed journal"
    );
    let round = &rounds[w.round];
    let delay = decimal(&round["not_before_elapsed_ns"])?;
    ensure!(
        delay <= 120_000_000_000,
        "finite Clock observation schedule"
    );
    let job_created = w.run.get::<String, _>("job_created").parse::<u64>()?;
    if store.host_time_ns().await?
        < job_created
            .checked_add(delay)
            .context("Clock schedule overflow")?
    {
        store.release(&w.lease).await?;
        return Ok(());
    }

    let (snapshot, records, images, genesis, payer, received) =
        snapshot(store, w, &round["snapshot_slots"]).await?;
    let clock = decimal(&snapshot["sdk_chain_time_unix_s"])?;
    let meta = w
        .batch
        .events
        .iter()
        .find_map(|e| {
            if let setl8_sdk::journal::JournalEvent::Meta { time, .. } = e {
                Some(*time)
            } else {
                None
            }
        })
        .context("canonical Meta")?;
    if i128::from(meta) > i128::from(clock) + 2 {
        let bytes = serde_json::to_vec(
            &json!({"format":"setl8-finalized-clock-wait-v1","job_id":w.job,"round":w.round,"snapshot":snapshot,"program_images":images,"meta_time_unix_s":meta.to_string(),"batch_sha256":digest(&hex::decode(&w.journal.encoded_hex)?)}),
        )?;
        let mut t = store.pool().begin().await?;
        sqlx::query("INSERT INTO devnet_rehearsal_publication_rounds(job_id,round,evidence_bytes,evidence_sha256,received_ns) VALUES($1,$2,$3,$4,$5::text::numeric)").bind(&w.job).bind(i32::try_from(w.round)?).bind(&bytes).bind(digest(&bytes)).bind(received.to_string()).execute(&mut *t).await?;
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='waiting_for_finalized_clock',blocked_reason='finalized_clock_lags_original_meta' WHERE job_id=$1").bind(&w.job).execute(&mut *t).await?;
        t.commit().await?;
        store.release(&w.lease).await?;
        return Ok(());
    }
    let hash_slot = round["blockhash_slot"]
        .as_str()
        .context("reviewed blockhash slot")?;
    let hash = rpc::planned(store, &w.job, &w.plan, hash_slot).await?;
    ensure!(
        hash.operator == "solana_public_devnet"
            && hash.method == "getLatestBlockhash"
            && hash.params == json!([{"commitment":"finalized"}]),
        "chosen blockhash source/scope"
    );
    let result = hash.response()?;
    let chosen = result["value"]["blockhash"]
        .as_str()
        .context("chosen blockhash")?;
    let bytes = bs58::decode(chosen).into_vec()?;
    ensure!(
        bytes.len() == 32 && bs58::encode(&bytes).into_string() == chosen,
        "blockhash identity"
    );
    rpc::bind(store, &w.job, "chosen_blockhash", chosen, &hash.capture_id).await?;
    let compiled=adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"compile_post_journal","trader":bs58::encode(w.config.params.trader).into_string(),"challenge_id":w.config.params.challenge_id.to_string(),"size_micro":w.config.params.size_micro.to_string(),"records":records,"observed_slot":snapshot["sdk_observed_slot"],"chain_time":snapshot["sdk_chain_time_unix_s"],"batch_hex":w.journal.encoded_hex,"markets":w.journal.markets,"compute_units":w.journal.cu_limit.to_string(),"blockhash_hex":hex::encode(&bytes)})).await?;
    ensure!(
        compiled["state"] == "compiled_unsigned"
            && compiled["canonical_batch_sha256"] == digest(&hex::decode(&w.journal.encoded_hex)?)
            && decimal(&compiled["compute_units"])? == w.journal.cu_limit,
        "exact canonical SDK compilation"
    );
    let message = hex::decode(
        compiled["message_hex"]
            .as_str()
            .context("original compiled bytes")?,
    )?;
    ensure!(
        digest(&message) == compiled["message_sha256"],
        "compiled message hash"
    );
    rpc::bind(
        store,
        &w.job,
        "compiled_message_base64",
        &base64(&message),
        compiled["message_sha256"]
            .as_str()
            .context("message digest")?,
    )
    .await?;
    let last = result["value"]["lastValidBlockHeight"]
        .as_u64()
        .context("last valid block height")?;
    let mut validity = Vec::new();
    let mut fees = Vec::new();
    let mut fee_max = 0;
    for (i, operator) in ["solana_public_devnet", "onfinality_public_devnet"]
        .iter()
        .enumerate()
    {
        let ids = &round["validation_slots"][operator];
        let mut cs = Vec::new();
        for role in ["validity", "height", "fee"] {
            let c = rpc::planned(
                store,
                &w.job,
                &w.plan,
                ids[role].as_str().context("reviewed validation slot")?,
            )
            .await?;
            ensure!(c.operator == *operator, "validation operator");
            cs.push(c);
        }
        let valid = &cs[0];
        let height = &cs[1];
        let fee = &cs[2];
        ensure!(
            valid.method == "isBlockhashValid"
                && valid.params == json!([chosen,{"commitment":"finalized"}])
                && valid.response()?["value"] == true,
            "chosen blockhash invalid"
        );
        ensure!(
            height.method == "getBlockHeight"
                && height.params == json!([{"commitment":"finalized"}]),
            "height scope"
        );
        let current = height.response()?.as_u64().context("current height")?;
        ensure!(current <= last, "chosen blockhash expired");
        ensure!(
            fee.method == "getFeeForMessage"
                && fee.params == json!([base64(&message),{"commitment":"finalized"}]),
            "exact message fee scope"
        );
        let amount = fee.response()?["value"]
            .as_u64()
            .context("fee unavailable")?;
        ensure!(
            decimal(&payer[i])? >= amount,
            "configured evaluator cannot cover observed fee"
        );
        fee_max = fee_max.max(amount);
        validity.push(json!({"capture":valid.reference()?,"chosen_blockhash":chosen,"valid":true,"current_block_height":current.to_string(),"height_capture":height.reference()?}));
        fees.push(json!({"capture":fee.reference()?,"fee_lamports":amount.to_string()}));
    }
    let max_fee = decimal(&w.plan["publication_max_fee_lamports"])?;
    let max_run = decimal(&w.plan["publication_max_run_fee_lamports"])?;
    ensure!(
        fee_max > 0
            && fees[0]["fee_lamports"] == fees[1]["fee_lamports"]
            && max_fee <= 10_000
            && max_run <= 20_000
            && fee_max <= max_fee
            && max_run >= max_fee.checked_mul(2).context("fee budget overflow")?,
        "explicit finite per-message/run fee budget"
    );
    let created = store.host_time_ns().await?;
    ensure!(
        created >= received && created - received < policy::AGE,
        "snapshot expired during unsigned preparation"
    );
    let ttl = decimal(&w.plan["publication_context_ttl_ns"])?;
    ensure!(
        (1..=15_000_000_000).contains(&ttl),
        "bounded explicit context TTL"
    );
    let lease_ns:String=sqlx::query_scalar("SELECT floor(extract(epoch FROM lease_until)*1000000000)::numeric::text FROM accounts WHERE account=$1 AND lease_holder=$2 AND lease_epoch=$3 AND lease_until>clock_timestamp()").bind(&w.key).bind(&w.lease.holder).bind(w.lease.epoch).fetch_one(store.pool()).await?;
    let expires = created
        .checked_add(ttl)
        .context("context time overflow")?
        .min(lease_ns.parse()?)
        .min(w.run.get::<String, _>("expiry").parse()?);
    let expires = if let Some(grant) = &w.stage_grant {
        expires.min(
            grant
                .expires_at_ms
                .checked_mul(1_000_000)
                .context("stage deadline overflow")?,
        )
    } else {
        expires
    };
    ensure!(expires > created, "publication context expired");
    let market = w
        .config
        .rules
        .markets
        .iter()
        .find(|m| m.id == 0)
        .context("BTC market")?;
    let max = decimal(&w.plan["market_quantity_max_units"])?;
    policy::check_market_quantity(max, market.qty_step, market.qty_min, 10_000)?;
    let fixed = json!({"format":"setl8-devnet-fixed-first-run-intents-v1","account_size_micro":"2500000000","market_nonce":"1","whole_close_nonce":"2","market_max_units":max.to_string(),"market_qty_scale":"1000000","market_qty_step":market.qty_step.to_string(),"market_qty_min":market.qty_min.to_string(),"whole_close_qty":"0","nonce_allocator":false,"unknown_submission_blocks_next_action":true});
    let quantity = json!({"scale":"1000000","max_units":max.to_string(),"step_units":market.qty_step.to_string(),"min_units":market.qty_min.to_string()});
    let context = json!({"format":"setl8-devnet-post-journal-compile-context-v1","action":"post_journal","run_id":w.run.get::<String,_>("run_id"),"sdk_profile":adapter::PROFILE,"sdk_artifact_sha256":adapter::SOURCE,"approved_npm_artifact_sha256":"ac7067ccd66c3462456c7daaf6e357c81ef086dec9ad761fd6a564d00bec62db","descriptor_sha256":adapter::DESCRIPTOR,"review_sha256":adapter::REVIEW,"genuine_origin_evidence_id":w.row.get::<String,_>("origin_evidence_ref"),"configuration_sha256":w.row.get::<String,_>("configuration_sha256"),"first_run_intent_policy":fixed,"market_quantity_policy":quantity,"created_unix_ns":created.to_string(),"expires_unix_ns":expires.to_string(),"snapshot":snapshot,"genesis":genesis,"program_images":images,"blockhash":{"hex":hex::encode(bytes),"base58":chosen,"source_operator":hash.operator,"source_slot":result["context"]["slot"].as_u64().context("blockhash source slot")?.to_string(),"last_valid_block_height":last.to_string(),"acquisition":hash.reference()?,"acquisition_response_utf8_hex":hex::encode(&hash.bytes),"acquisition_response_sha256":digest(&hash.bytes)},"validity":validity,"fees":{"message_sha256":digest(&message),"compute_unit_limit":w.journal.cu_limit.to_string(),"priority_fee_micro_lamports":"0","rent_lamports":"0","maximum_fee_lamports":max_fee.to_string(),"maximum_run_fee_lamports":max_run.to_string(),"observations":fees},"message_hex":hex::encode(&message),"message_sha256":digest(&message),"unsigned_transaction_hex":compiled["unsigned_transaction_hex"],"packet_bytes":compiled["packet_bytes"]});
    persist(
        store, w, &message, &compiled, &context, created, expires, &lease_ns,
    )
    .await
}
async fn committed_wallet(
    store: &Store,
    account: &str,
    stage: &str,
    config: &AccountConfig,
) -> Result<(
    sqlx::postgres::PgRow,
    Vec<u8>,
    SignedIntent,
    [u8; 93],
    Vec<u8>,
)> {
    let nonce = if stage == "Market" { 1i64 } else { 2 };
    let r=sqlx::query("SELECT i.input_seq,i.sample_input_seq,i.admitted_ns::text AS admitted,o.input,o.input_sha256,g.observation,g.source_capture_ref,g.backend_receive_ns::text AS backend_received,g.verifier_receive_ns::text AS verifier_received,g.source_stream FROM devnet_rehearsal_intents i JOIN ordered_inputs o ON o.account=i.account AND o.input_seq=i.input_seq JOIN devnet_rehearsal_go g ON g.id=i.go_id WHERE i.account=$1 AND i.nonce=$2 AND i.commit_ns IS NOT NULL").bind(account).bind(nonce).fetch_one(store.pool()).await?;
    let ordered: Input = serde_json::from_value(r.get("input"))?;
    let original = serde_json::to_vec(&ordered)?;
    ensure!(
        digest(&original) == r.get::<String, _>("input_sha256"),
        "original wallet input serialization mismatch"
    );
    let intent = match ordered {
        Input::Intent { intent } => intent,
        _ => anyhow::bail!("committed wallet Intent required"),
    };
    setl8_evaluator_service::verify_intent(config, &intent)?;
    let signing = setl8_sdk::signing_message(&config.params.account, intent.nonce, &intent.order)?;
    let mut signed = signing.to_vec();
    signed.extend(intent.signature);
    Ok((r, original, intent, signing, signed))
}

fn exact_ms(ns: &str) -> Result<u64> {
    let ms = ns.parse::<u64>()? / 1_000_000;
    ensure!(
        ms <= 9_007_199_254_740_991,
        "time outside exact signer integer range"
    );
    Ok(ms)
}

#[allow(clippy::too_many_arguments)] // the exact reviewed fields of the stage; grouping them into a struct is left for a later refactor
fn stage_semantics(
    config: &AccountConfig,
    journal: &JournalWork,
    batch: &setl8_sdk::journal::JournalBatch,
    intent: &SignedIntent,
    state: &impl serde::Serialize,
    run_id: &str,
    stage: &str,
    work_id: i64,
    created: u64,
    deadline: u64,
    policy_sha: &str,
    source_policy: &str,
    verifier_sha: &str,
    wallet_sha: &str,
) -> Result<Value> {
    let order = setl8_sdk::decode_order(&intent.order)
        .map_err(|e| anyhow::anyhow!("canonical order: {e:?}"))?;
    let key = hex::encode(config.params.account);
    let trader = bs58::encode(config.params.trader).into_string();
    // All numbers here are safe JSON integers or explicit decimal strings matching the signer.
    Ok(json!({
        "domain":"p30-semantic-journal-job-v1", "policy_sha256":policy_sha,
        "run_id":run_id, "account":key, "stage":stage, "work_id":work_id.to_string(),
        "run_created_at_ms":created,
        "run_expires_at_ms":deadline,
        "canonical_job_sha256":digest(&serde_json::to_vec(journal)?),
        "source_policy_sha256":source_policy,
        "runtime_fingerprint":digest(include_bytes!("../../../../interfaces/runtime-pin.json")),
        "wallet_intent_sha256":wallet_sha, "verifier_evidence_sha256":verifier_sha,
        "canonical_state_sha256":digest(&serde_json::to_vec(state)?),
        "journal":{"raw_batch_hex":journal.encoded_hex,
            "start":{"sequence":batch.first_seq.checked_sub(1).context("journal start")?.to_string(),"hash":hex::encode(batch.prev_hash)},
            "end":{"sequence":journal.seq.to_string(),"hash":journal.journal_hash}},
        "intent":{"kind":stage,"market":order.market,"qty":order.qty.to_string(),"nonce":intent.nonce,"target_nonce":order.target_nonce},
        "account_binding":{"trader":trader,"challenge_id":config.params.challenge_id.to_string(),"size_s":config.params.size_micro.to_string()},
    }))
}

#[allow(clippy::too_many_arguments)] // the exact reviewed fields of the stage; grouping them into a struct is left for a later refactor
async fn staged_grant(
    store: &Store,
    run: &sqlx::postgres::PgRow,
    row: &sqlx::postgres::PgRow,
    plan: &Value,
    job: &str,
    key: &str,
    stage: &str,
    work_id: i64,
    journal: &JournalWork,
    batch: &setl8_sdk::journal::JournalBatch,
    config: &AccountConfig,
) -> Result<Option<signer_transport::StageGrant>> {
    let (wallet, _, intent, _, signed) = committed_wallet(store, key, stage, config).await?;
    let result: ProcessingResult = serde_json::from_value(row.get("result"))?;
    ensure!(
        result.journals.iter().filter(|j| *j == journal).count() == 1,
        "committed semantic work missing or ambiguous"
    );
    let source_ref: String = wallet.get("source_capture_ref");
    let parts: Vec<_> = source_ref.split(':').collect();
    ensure!(
        parts.len() == 3 && parts[0] == "verifier",
        "retained verifier prefix identity"
    );
    let _ = blob(store, parts[1]).await?;
    let source_policy = policy_blob(store, plan, "source_policy").await?;
    let policy_sha = plan["signer_policy_sha256"]
        .as_str()
        .context("reviewed signer policy digest")?;
    ensure!(
        policy_sha.len() == 64
            && policy_sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "reviewed signer policy hash shape"
    );
    let trader = bs58::encode(config.params.trader).into_string();
    let run_id: String = run.get("run_id");
    let deadline = exact_ms(&run.get::<String, _>("expiry"))?;
    let wallet_sha = digest(&signed);
    let semantic = stage_semantics(
        config,
        journal,
        batch,
        &intent,
        &result.view,
        &run_id,
        stage,
        work_id,
        exact_ms(&run.get::<String, _>("created"))?,
        deadline,
        policy_sha,
        &source_policy,
        parts[1],
        &wallet_sha,
    )?;
    let semantic_bytes = serde_json::to_vec(&semantic)?;
    let semantic_sha = digest(&semantic_bytes);
    let request = json!({"run_id":run_id,"account":key,"trader":trader,"stage":stage,
        "work_id":work_id.to_string(),"wallet_intent_sha256":wallet_sha,
        "semantic_sha256":semantic_sha,"run_deadline_ms":deadline});
    sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(&semantic_sha).bind(semantic_bytes).execute(store.pool()).await?;
    let ready = signer_transport::readiness(store, plan, &request, stage, None).await?;
    if let Some(grant) = &ready {
        ensure!(
            grant.expires_at_ms <= deadline,
            "stage grant extends immutable run"
        );
    } else {
        sqlx::query("UPDATE devnet_rehearsal_jobs SET blocked_reason='waiting_for_stage_grant',evidence_ids=$2 WHERE job_id=$1")
            .bind(job).bind(json!([semantic_sha])).execute(store.pool()).await?;
    }
    Ok(ready)
}

#[allow(clippy::too_many_arguments)] // the exact reviewed fields of the stage; grouping them into a struct is left for a later refactor
async fn persist(
    store: &Store,
    w: &Work,
    message: &[u8],
    compiled: &Value,
    context: &Value,
    created: u64,
    expires: u64,
    lease_ns: &str,
) -> Result<()> {
    let (r, original, intent, signing, signed) =
        committed_wallet(store, &w.key, &w.stage, &w.config).await?;
    let observation: Value = r.get("observation");
    let capture = &observation["original_observation"]["observation"]["capture"];
    let sample = &observation["original_observation"]["observation"]["sample"];
    let source_capture: String = r.get("source_capture_ref");
    let parts = source_capture.split(':').collect::<Vec<_>>();
    ensure!(
        parts.len() == 3 && parts[0] == "verifier" && parts[2] == capture["seq"],
        "retained verifier prefix identity"
    );
    let manifest = parts[1];
    let _ = blob(store, manifest).await?;
    let record_bytes = blob(
        store,
        capture["record_sha256"]
            .as_str()
            .context("exact original verifier record")?,
    )
    .await?;
    let record: Value = serde_json::from_slice(&record_bytes)?;
    let source = json!({"format":"setl8-devnet-recorded-btc-source-proof-v1","stream":r.get::<String,_>("source_stream"),"purpose":"live_record_only","capture_seq":capture["seq"],"raw_body_sha256":capture["body_sha256"],"headers_sha256":capture["headers_sha256"],"envelope_sha256":digest(&verifier::canonical(&record["envelope"])?),"chain_sha256":capture["chain_sha256"],"record_sha256":capture["record_sha256"],"normalization_sha256":capture["normalization_sha256"],"verifier_manifest_sha256":manifest,"metadata":sample["metadata_ref"],"source_ns":sample["source_ns"],"verifier_receive_ns":r.get::<String,_>("verifier_received"),"backend_import_receive_ns":r.get::<String,_>("backend_received"),"backend_admission_ns":r.get::<String,_>("admitted"),"ordered_sample_input_seq":r.get::<i64,_>("sample_input_seq").to_string(),"raw_evidence_id":capture["record_sha256"]});
    let origin_sha: String = w.row.get("origin_evidence_ref");
    let mut origin: Value = serde_json::from_slice(&blob(store, &origin_sha).await?)?;
    ensure!(
        origin["format"] == "setl8-devnet-genuine-origin-evidence-v1"
            && origin.get("evidence_id").is_none()
            && origin.get("evidence_sha256").is_none(),
        "typed original origin proof"
    );
    origin["evidence_id"] = json!(origin_sha);
    origin["evidence_sha256"] = origin["evidence_id"].clone();
    let source_profile = policy_blob(store, &w.plan, "source_profile").await?;
    let source_policy = policy_blob(store, &w.plan, "source_policy").await?;
    let result: ProcessingResult = serde_json::from_value(w.row.get("result"))?;
    ensure!(
        result.journals.iter().filter(|j| *j == &w.journal).count() == 1,
        "canonical journal absent/ambiguous in committed processing result"
    );
    let state = serde_json::to_vec(&result.view)?;
    let payload = serde_json::to_vec(&w.journal)?;
    let batch = hex::decode(&w.journal.encoded_hex)?;
    let evidence_bytes = serde_json::to_vec(
        &json!({"format":"setl8-devnet-prepared-work-evidence-v1","stage_grant":w.stage_grant,"run_id":w.run.get::<String,_>("run_id"),"job_id":w.job,"stage":w.stage,"work_id":w.work_id.to_string(),"work_payload_sha256":digest(&payload),"canonical_batch_sha256":digest(&batch),"wallet_intent_sha256":digest(&signed),"ordered_input_sha256":digest(&original),"canonical_state_sha256":digest(&state),"source_proof_refs":[source.clone()],"origin_sha256":origin_sha,"configuration_sha256":w.row.get::<String,_>("configuration_sha256"),"source_profile_sha256":source_profile,"source_policy_sha256":source_policy,"prepared_compile_context":context}),
    )?;
    ensure!(evidence_bytes.len() <= 65536, "work evidence bound");
    let evidence_sha = digest(&evidence_bytes);
    let message_sha = digest(message);
    let mut t = store.pool().begin().await?;
    let safe:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_runs r JOIN accounts a ON a.account=r.expected_account WHERE r.run_id=$1 AND r.expected_account=$2 AND r.expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000) AND a.lease_holder=$3 AND a.lease_epoch=$4 AND a.lease_until>clock_timestamp() AND a.processed_input=a.next_input-1) AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers WHERE account=$2) AND NOT EXISTS(SELECT 1 FROM (SELECT DISTINCT ON(work_id) state FROM devnet_rehearsal_publication_attempts WHERE account=$2 ORDER BY work_id,recorded_ns DESC,id DESC) p WHERE state IN ('prepared','reported','unknown','blocked'))").bind(w.run.get::<String,_>("run_id")).bind(&w.key).bind(&w.lease.holder).bind(w.lease.epoch).fetch_one(&mut *t).await?;
    ensure!(
        safe,
        "final publication run/fence/prefix/reconciliation barrier"
    );
    let attempt = Store::prepare_message_in(&mut t, &w.lease, w.work_id, message, context).await?;
    let reference = signing_work::SigningWorkRef {
        format: "setl8-devnet-signing-work-ref-v1".into(),
        run_id: w.run.get("run_id"),
        stage: w.stage.clone(),
        account: w.key.clone(),
        work_id: w.work_id.to_string(),
        attempt_id: attempt.to_string(),
        holder: w.lease.holder.clone(),
        lease_epoch: w.lease.epoch.to_string(),
        message_sha256: message_sha.clone(),
        work_evidence_id: evidence_sha.clone(),
        work_evidence_sha256: evidence_sha.clone(),
    };
    let mut trusted = serde_json::to_value(&reference)?;
    trusted["format"] = json!("setl8-devnet-signing-work-v1");
    let fields = json!({"run_created_unix_ns":w.run.get::<String,_>("created"),"run_expires_unix_ns":w.run.get::<String,_>("expiry"),"backend_instance":w.run.get::<String,_>("backend_instance"),"account_address":w.row.get::<String,_>("account_address"),"trader":bs58::encode(w.config.params.trader).into_string(),"fence_id":signing_work::fence_id(&w.config.params.account,w.work_id.try_into()?,attempt.try_into()?,w.lease.epoch.try_into()?,&w.lease.holder,&hex::decode(&message_sha)?)?,"lease_valid_until_unix_ns":lease_ns,"context_expires_unix_ns":expires.to_string(),"message_hex":hex::encode(message),"canonical_batch_hex":hex::encode(&batch),"canonical_batch_sha256":digest(&batch),"start_seq":(w.batch.first_seq-1).to_string(),"start_journal_hash":hex::encode(w.batch.prev_hash),"end_seq":w.journal.seq.to_string(),"end_journal_hash":w.journal.journal_hash,"work_payload_sha256":digest(&payload),"runtime_fingerprint":digest(include_bytes!("../../../../interfaces/runtime-pin.json")),"wallet_signing_message_hex":hex::encode(signing),"wallet_signature_hex":hex::encode(intent.signature),"wallet_intent_sha256":digest(&signed),"ordered_input_json_utf8_hex":hex::encode(&original),"ordered_input_sha256":digest(&original),"verifier_evidence_sha256":manifest,"canonical_state_json_utf8_hex":hex::encode(&state),"canonical_state_sha256":digest(&state),"account_state_bytes_hex":compiled["account_state_hex"],"account_state_sha256":compiled["account_state_sha256"],"compute_units":w.journal.cu_limit.to_string()});
    trusted
        .as_object_mut()
        .context("trusted wire")?
        .extend(fields.as_object().context("trusted fields")?.clone());
    let fields = json!({"provenance":{"source_id":"setl8-back-devnet-owner-v1","operator":"backend","evidence_sha256":evidence_sha,"observed_unix_ns":created.to_string()},"source_proof_refs":[source],"genuine_origin_evidence":origin,"genuine_origin_ref":origin_sha,"configuration_sha256":w.row.get::<String,_>("configuration_sha256"),"origin_sha256":origin_sha,"source_profile_sha256":source_profile,"database_marker_sha256":digest(dev3000::PROFILE.as_bytes()),"source_policy_sha256":source_policy,"prepared_compile_context":context,"chain_profile":{"genesis_hash":"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG","lev_program":"HmkvQfgCMnihGzdZE1FTKVacZN76JS9bfEu2QBJBAdvY","vault_program":"qmeDsSeK7eFSU8aNoqLFJxZstoMA3EgMrcsuMFjsF2Z","configured_evaluator":"9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7","sdk_profile":adapter::PROFILE,"sdk_artifact_sha256":adapter::SOURCE,"approved_npm_artifact_sha256":"ac7067ccd66c3462456c7daaf6e357c81ef086dec9ad761fd6a564d00bec62db","descriptor_sha256":adapter::DESCRIPTOR,"review_sha256":adapter::REVIEW},"action":"post_journal","publication_state":"prepared"});
    trusted
        .as_object_mut()
        .context("trusted wire")?
        .extend(fields.as_object().context("trusted fields")?.clone());
    let trusted_bytes = serde_json::to_vec(&trusted)?;
    ensure!(
        trusted_bytes.len() <= 65536,
        "trusted resolver wire exceeds reviewed64KiB"
    );
    sqlx::query("INSERT INTO devnet_rehearsal_work_contexts(work_evidence_id,work_evidence_sha256,account,work_id,attempt_id,reference,trusted_work_bytes,work_evidence_bytes,work_payload_bytes,stage_grant) VALUES($1,$1,$2,$3,$4,$5,$6,$7,$8,$9)").bind(&evidence_sha).bind(&w.key).bind(w.work_id).bind(attempt).bind(serde_json::to_value(&reference)?).bind(trusted_bytes).bind(&evidence_bytes).bind(payload).bind(w.stage_grant.as_ref().map(serde_json::to_value).transpose()?).execute(&mut *t).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,recorded_ns,evidence) VALUES($1,$2,$3,'prepared',$4,$5::text::numeric,$6)").bind(digest(format!("setl8-devnet-prepared:{attempt}:{evidence_sha}").as_bytes())).bind(&w.key).bind(w.work_id).bind(message_sha).bind(created.to_string()).bind(json!({"reference":reference,"action_authority":"none","submission":"not_performed"})).execute(&mut *t).await?;
    sqlx::query("UPDATE devnet_rehearsal_jobs SET state='prepared_unsigned',blocked_reason=NULL,evidence_ids=$2 WHERE job_id=$1").bind(&w.job).bind(json!([evidence_sha])).execute(&mut *t).await?;
    let n = now(&mut t).await.map_err(|_| anyhow::anyhow!("clock"))?;
    ensure!(n < expires, "context expired before atomic preparation");
    t.commit().await?;
    // Leave this exact finite lease alive for independent resolver checks. Never renew or
    // replace prepared work automatically; ambiguous signer state cannot unlock by timeout.
    Ok(())
}
pub(super) async fn step(store: &Store) -> Result<()> {
    let mut driver = store.pool().begin().await?;
    let owned: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
        .fetch_one(&mut *driver)
        .await?;
    if !owned {
        return Ok(());
    }
    enqueue(store).await?;
    let run=sqlx::query("SELECT r.*,r.created_ns::text AS created,r.expires_ns::text AS expiry,j.created_ns::text AS job_created,j.job_id,j.hint,j.hint_sha256 FROM devnet_rehearsal_jobs j JOIN devnet_rehearsal_runs r USING(run_id) WHERE j.kind='post_journal' AND j.state IN ('queued','observing','waiting_for_finalized_clock') ORDER BY j.created_ns LIMIT 1").fetch_optional(store.pool()).await?;
    let Some(run) = run else {
        return Ok(());
    };
    let job: String = run.get("job_id");
    let result=(async {
        let plan_bytes:Vec<u8>=run.get("plan_bytes");ensure!(digest(&plan_bytes)==run.get::<String,_>("plan_sha256"),"run plan drift");let plan:Value=serde_json::from_slice(&plan_bytes)?;
        ensure!(plan["unsigned_publication_enabled"]==true,"unsigned publisher not armed");let now=store.host_time_ns().await?;ensure!(now>=run.get::<String,_>("created").parse()?&&now<run.get::<String,_>("expiry").parse()?,"publication run expired");
        let hint:Value=run.get("hint");ensure!(digest(&serde_json::to_vec(&hint)?)==run.get::<String,_>("hint_sha256"),"immutable publication subject");
        let key:String=run.get("expected_account");ensure!(hint["account"]==key,"publication account subject");let stage=hint["stage"].as_str().context("publication stage")?.to_string();ensure!(["Market","Close"].contains(&stage.as_str())&&identity(&run.get::<String,_>("run_id"),&stage)?==job,"fixed publication operation");let work_id=i64::try_from(decimal(&hint["work_id"])?)?;
        let row=sqlx::query("SELECT j.payload,j.input_seq,j.publication_state,p.result,r.origin_evidence_ref,r.configuration_sha256,r.account_address FROM journal_work j JOIN processing_results p ON p.account=j.account AND p.input_seq=j.input_seq JOIN devnet_rehearsal_accounts r ON r.account=j.account WHERE j.work_id=$1 AND j.account=$2").bind(work_id).bind(&key).fetch_one(store.pool()).await?;
        ensure!(row.get::<String,_>("publication_state")=="pending","publication already prepared/uncertain; recover exact original");
        let journal:JournalWork=serde_json::from_value(row.get("payload"))?;let batch=setl8_sdk::journal::JournalBatch::decode(&hex::decode(&journal.encoded_hex)?).map_err(|e|anyhow::anyhow!("canonical journal decode {e:?}"))?;
        let (head,seq)=setl8_sdk::journal::apply_batch(&setl8_sdk::journal::NativeSha256,&batch.prev_hash,batch.first_seq,&batch).map_err(|e|anyhow::anyhow!("canonical journal rehash {e:?}"))?;
        ensure!(journal.markets==vec![0]&&batch.events.len()<=8&&batch.proofs.len()<=3&&seq==journal.seq&&hex::encode(head)==journal.journal_hash&&matches!(journal.kind,setl8_common::BatchKind::PostJournal),"finite canonical post_journal bounds");
        let config=store.config(&key).await?;let ttl=i64::try_from(decimal(&plan["publication_lease_ttl_ms"])?)?;ensure!((1..=180_000).contains(&ttl),"explicit bounded publisher lease");
        let stage_grant=if plan["authority_release_enabled"]==true {
            let Some(grant)=staged_grant(store,&run,&row,&plan,&job,&key,&stage,work_id,&journal,&batch,&config).await? else {return Ok(());};
            Some(grant)
        }else{None};
        let busy:bool=sqlx::query_scalar("SELECT COALESCE(lease_until>clock_timestamp(),false) FROM accounts WHERE account=$1").bind(&key).fetch_one(store.pool()).await?;if busy{return Ok(());}
        let lease=store.acquire(&key,&format!("devnet-unsigned-{}",std::process::id()),ttl).await?;
        let round:i64=sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_publication_rounds WHERE job_id=$1").bind(&job).fetch_one(store.pool()).await?;
        let work=Work{row,run,plan,key,job:job.clone(),stage,work_id,journal,batch,config,lease,round:usize::try_from(round)?,stage_grant};
        let res=(async{let replay=setl8_execution::verify_recovery(store.clone(),work.key.clone()).await?;let persisted:Value=sqlx::query_scalar("SELECT view FROM accounts WHERE account=$1 AND processed_input=next_input-1").bind(&work.key).fetch_one(store.pool()).await?;ensure!(replay==persisted,"full committed-prefix economic replay mismatch");prepare(store,&work).await}).await;
        if res.is_err(){store.release(&work.lease).await?;}res
    }).await;
    if let Err(error) = result {
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='unknown',blocked_reason=$2 WHERE job_id=$1 AND state IN ('queued','observing','waiting_for_finalized_clock')").bind(job).bind(format!("unsigned_publication_reconciliation_required: {error:#}")).execute(store.pool()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rand_core::OsRng;
    fn set(record: &mut Value, offset: usize, bytes: &[u8]) {
        let mut b = hex::decode(record["data_hex"].as_str().unwrap()).unwrap();
        b[offset..offset + bytes.len()].copy_from_slice(bytes);
        record["data_hex"] = json!(hex::encode(b));
    }
    // Fixture offsets are the accepted SDK's lifecycle_generated.rs and bindings_vault.rs.
    // This helper is TEST ONLY: it fabricates raw account state, never imports or persists it.
    fn account_state(record: &mut Value, view: &Value, after: bool) {
        for (offset, name) in [
            (64, if after { "b" } else { "balance_micro" }),
            (72, "q_tally"),
            (80, "lock_until"),
            (88, "last_batch_time"),
            (167, "r"),
            (175, "g_peak"),
            (183, "l_level"),
        ] {
            let n = view[name].as_str().unwrap_or("0").parse::<i64>().unwrap();
            set(record, offset, &n.to_le_bytes());
        }
        let seq = view[if after { "seq" } else { "journal_seq" }]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        set(record, 112, &seq.to_le_bytes());
        set(
            record,
            120,
            &hex::decode(view["journal_hash"].as_str().unwrap()).unwrap(),
        );
        set(
            record,
            152,
            &u32::try_from(view["trades_closed"].as_u64().unwrap())
                .unwrap()
                .to_le_bytes(),
        );
        for (offset, name) in [(160, "latch"), (161, "flat"), (165, "tight_on")] {
            set(record, offset, &[u8::from(view[name].as_bool().unwrap())]);
        }
    }
    #[tokio::test]
    async fn canonical_market_then_close_compile_exact_dev6_unsigned() {
        let key = SigningKey::generate(&mut OsRng);
        let trader = bs58::encode(key.verifying_key().to_bytes()).into_string();
        let readiness:Value=serde_json::from_str(include_str!("../../../../fixtures/devnet-readiness/256634fd9fafaa6bb84b663d485fa901f475d1742e714234a1cac20ef41c93b1/result.json")).unwrap();
        let template:Value=serde_json::from_str(include_str!("../../../../.deps/p30-actions/7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2/fixtures/p30-actions-synthetic.json")).unwrap();
        let case = template["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["kind"] == "post_journal")
            .unwrap();
        let mut records = json!({});
        for (role, sdk) in [
            ("trading", "trading"),
            ("wallet", "wallet"),
            ("trader_state", "traderState"),
            ("registry", "registry"),
            ("vault", "vault"),
        ] {
            let t = &case["snapshots"][sdk];
            records[role] = json!({"address":t["address"],"owner":t["owner"],"data_hex":t["data"]});
        }
        for (i, (role, name)) in [
            ("market", "btc_market"),
            ("ruleset", "ruleset"),
            ("config", "sector_config"),
        ]
        .iter()
        .enumerate()
        {
            let row = &readiness["providers"]["solana"]["snapshot"]["value"][i];
            records[*role] = json!({"address":readiness["keys"][*name],"owner":row["owner"],"data_base64":row["data"][0]});
        }
        let common = |operation: &str, records: &Value| json!({"format":"setl8-p30-actions-adapter-v1","operation":operation,"trader":trader,"challenge_id":"0","size_micro":"2500000000","records":records});
        let decoded=adapter::invoke(&common("read_configuration",&json!({"market":records["market"],"ruleset":records["ruleset"],"config":records["config"]}))).await.unwrap();
        let addresses = &decoded["addresses"];
        for (role, bump, offset) in [
            ("trading", "trading_bump", 164),
            ("wallet", "wallet_bump", 49),
            ("trader_state", "trader_state_bump", 114),
        ] {
            records[role]["address"] = addresses[role].clone();
            set(&mut records[role], 8, &key.verifying_key().to_bytes());
            set(
                &mut records[role],
                offset,
                &[u8::try_from(decimal(&addresses[bump]).unwrap()).unwrap()],
            );
        }
        set(&mut records["trading"], 40, &0u64.to_le_bytes());
        set(&mut records["trading"], 48, &2_500_000_000u64.to_le_bytes());
        let opened = 1_793_640_000i64;
        set(&mut records["trading"], 56, &opened.to_le_bytes());
        set(&mut records["trading"], 156, &1u16.to_le_bytes());
        for (o, v) in [(158, 0), (159, 1), (162, 0), (163, 0), (166, 0)] {
            set(&mut records["trading"], o, &[v]);
        }
        set(&mut records["wallet"], 40, &1u64.to_le_bytes());
        set(&mut records["wallet"], 48, &[1]);
        set(&mut records["wallet"], 50, &[0, 0]);
        set(&mut records["trader_state"], 72, &0u64.to_le_bytes());
        set(
            &mut records["trader_state"],
            80,
            &2_500_000_000u64.to_le_bytes(),
        );
        set(&mut records["trader_state"], 96, &[0]);
        set(&mut records["trader_state"], 113, &[0]);
        let config:AccountConfig=serde_json::from_value(json!({"version":1,"runtime_fingerprint":"08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5","sdk_fingerprint":"4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1","params":{"account":hex::encode(bs58::decode(addresses["trading"].as_str().unwrap()).into_vec().unwrap()),"trader":hex::encode(key.verifying_key().to_bytes()),"challenge_id":"0","size_micro":"2500000000","phase":1,"tier_index":decoded["tier_index"].as_str().unwrap().parse::<u8>().unwrap(),"opened_time":opened.to_string()},"rules":decoded["rules"]})).unwrap();
        let mut runtime = setl8_evaluator_service::Runtime::new(&config).unwrap();
        account_state(&mut records["trading"], &runtime.view(), false);
        let mut signer_fixtures = Vec::new();
        for nonce in [1u32, 2] {
            let time = opened + i64::from(nonce) * 4;
            let price = 100_000_000_000_000_000_000_000i128;
            let sample = Input::Sample {
                market: 0,
                ts_ns: u64::try_from(time - 1).unwrap() * 1_000_000_000,
                value: price,
                recv_ns: u64::try_from(time).unwrap() * 1_000_000_000,
                digest: [0; 32],
            };
            let order = setl8_sdk::encode_order(&setl8_sdk::OrderIntent {
                kind: if nonce == 1 {
                    setl8_sdk::IntentKind::Market
                } else {
                    setl8_sdk::IntentKind::Close
                },
                market: 0,
                side: 0,
                qty: if nonce == 1 { 10_000 } else { 0 },
                price_e12: 0,
                sl_e12: 0,
                tp_e12: 0,
                target_nonce: 0,
                client_time: time,
            })
            .unwrap();
            let signing =
                setl8_sdk::signing_message(&config.params.account, nonce, &order).unwrap();
            let intent = SignedIntent {
                nonce,
                order,
                signature: key.sign(&signing).to_bytes(),
            };
            setl8_evaluator_service::verify_intent(&config, &intent).unwrap();
            for input in [
                sample,
                Input::Tick { now: time },
                Input::Intent {
                    intent: intent.clone(),
                },
                Input::Tick { now: time + 1 },
            ] {
                runtime.apply(&input).unwrap();
            }
            let result = runtime
                .apply(&Input::Drain {
                    policy: DrainPolicy::default(),
                })
                .unwrap();
            assert_eq!(result.journals.len(), 1);
            let work = &result.journals[0];
            let rows = setl8_execution::journal_event_rows(work).unwrap();
            assert!(rows
                .iter()
                .any(|r| r["kind"] == if nonce == 1 { "fill" } else { "close" }
                    && r["intent_nonce"].as_str() == Some(nonce.to_string().as_str())));
            let clock_time = time + 1;
            let mut clock = vec![0u8; 40];
            clock[..8].copy_from_slice(&1000u64.to_le_bytes());
            clock[32..40].copy_from_slice(&clock_time.to_le_bytes());
            records["clock"] = json!({"address":"SysvarC1ock11111111111111111111111111111111","owner":"Sysvar1111111111111111111111111111111111111","data_hex":hex::encode(&clock)});
            let mut request = common("compile_post_journal", &records);
            request["observed_slot"] = json!("1000");
            request["chain_time"] = json!(clock_time.to_string());
            request["batch_hex"] = json!(work.encoded_hex);
            request["markets"] = json!(work.markets);
            request["compute_units"] = json!(work.cu_limit.to_string());
            request["blockhash_hex"] = json!("07".repeat(32));
            let compiled = adapter::invoke(&request).await.unwrap();
            assert_eq!(compiled["state"], "compiled_unsigned");
            assert_eq!(
                compiled["canonical_batch_sha256"],
                digest(&hex::decode(&work.encoded_hex).unwrap())
            );
            assert_eq!(
                compiled["required_signer"],
                "9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7"
            );
            assert!(decimal(&compiled["packet_bytes"]).unwrap() <= 1232);
            assert_eq!(
                compiled["message_sha256"],
                digest(&hex::decode(compiled["message_hex"].as_str().unwrap()).unwrap())
            );
            if std::env::var("SETL8_OFFLINE_SIGNER_WIRE").as_deref() == Ok("1") {
                let stage = if nonce == 1 { "Market" } else { "Close" };
                let batch = setl8_sdk::journal::JournalBatch::decode(
                    &hex::decode(&work.encoded_hex).unwrap(),
                )
                .unwrap();
                let journal = json!({
                    "raw_batch_hex":work.encoded_hex,
                    "start":{"sequence":(batch.first_seq-1).to_string(),"hash":hex::encode(batch.prev_hash)},
                    "end":{"sequence":work.seq.to_string(),"hash":work.journal_hash},
                });
                let reference = json!({
                    "format":"setl8-devnet-signing-work-ref-v1","stage":stage,
                    "run_id":digest(b"disposable run"),"account":hex::encode(config.params.account),
                    "work_id":nonce.to_string(),"attempt_id":nonce.to_string(),
                    "holder":"disposable-fixture","lease_epoch":"1",
                    "message_sha256":compiled["message_sha256"],
                    "work_evidence_id":digest(work.encoded_hex.as_bytes()),
                    "work_evidence_sha256":digest(work.encoded_hex.as_bytes()),
                });
                let mut wire_work = reference.clone();
                wire_work["format"] = json!("setl8-devnet-signing-work-v1");
                wire_work["backend_instance"] = json!("disposable-fixture");
                wire_work["message_hex"] = compiled["message_hex"].clone();
                wire_work["prepared_compile_context"] =
                    json!({"blockhash":{"last_valid_block_height":"2000"}});
                let (envelope, identity) =
                    super::super::signer_transport::envelope(&reference, &wire_work).unwrap();
                let mut snapshot =
                    json!({"observedSlot":"1000","chainTime":clock_time.to_string()});
                for role in [
                    "trading",
                    "wallet",
                    "config",
                    "ruleset",
                    "registry",
                    "vault",
                    "trader_state",
                ] {
                    let raw = evidence::raw(&records[role]).unwrap();
                    snapshot[if role == "trader_state" {
                        "traderState"
                    } else {
                        role
                    }] = json!({
                        "address":raw["address"],"owner":raw["owner"],"data":raw["data_hex"],
                    });
                }
                let wallet_sha = digest(&[signing.as_slice(), &intent.signature].concat());
                let semantics = stage_semantics(
                    &config,
                    work,
                    &batch,
                    &intent,
                    &result.view,
                    reference["run_id"].as_str().unwrap(),
                    stage,
                    nonce.into(),
                    1000,
                    2000,
                    "bc15ee26b9ff8ac83b96aaf5f8e38d2c0a64daf16ba56f0dc88956753d653c01",
                    &digest(b"fixture source policy"),
                    &digest(b"fixture verifier evidence"),
                    &wallet_sha,
                )
                .unwrap();
                let input = json!({
                    "semantic":semantics,"semantic_sha256":digest(&serde_json::to_vec(&semantics).unwrap()),
                    "classification":"disposable_canonical_fixture",
                    "envelope":envelope,"identity":identity,"reference":reference,
                    "work":{"account":reference["account"],"journal":journal,"compute_units":work.cu_limit},
                    "snapshot":snapshot,"instruction_data_hex":compiled["instruction"]["data_hex"],
                    "wallet_hex":hex::encode(key.verifying_key().to_bytes()),
                    "wallet_message_hex":hex::encode(signing),
                    "wallet_signature_hex":hex::encode(key.sign(&signing).to_bytes()),
                });
                signer_fixtures.push(input);
            }
            clock[32..40].copy_from_slice(&(time - 10).to_le_bytes());
            request["records"]["clock"]["data_hex"] = json!(hex::encode(clock));
            request["chain_time"] = json!((time - 10).to_string());
            assert_eq!(
                adapter::invoke(&request).await.unwrap()["state"],
                "waiting_for_finalized_clock"
            );
            account_state(&mut records["trading"], &work.account_after, true);
        }
        if !signer_fixtures.is_empty() {
            use std::io::Write;
            use std::process::{Command, Stdio};
            let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tools/check_devnet_signer_wire.mjs");
            let mut command = Command::new("/Users/rovik/.hermes/node/bin/node");
            command.arg(script);
            if let Ok(digest) = std::env::var("SETL8_OFFLINE_SIGNER_SOURCE_DIGEST") {
                command.arg(digest);
            }
            let mut child = command
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&serde_json::to_vec(&signer_fixtures).unwrap())
                .unwrap();
            let result = child.wait_with_output().unwrap();
            print!("{}", String::from_utf8(result.stdout).unwrap());
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        assert_eq!(runtime.view()["flat"], true);
    }
    #[test]
    fn stage_identity_and_exact_base64() {
        let run = "11".repeat(32);
        assert_ne!(
            identity(&run, "Market").unwrap(),
            identity(&run, "Close").unwrap()
        );
        for b in [b"".as_slice(), b"a", b"ab", b"abc", &[255, 0, 254, 128]] {
            assert_eq!(verifier::decode_base64(&base64(b), 16).unwrap(), b);
        }
    }
}
