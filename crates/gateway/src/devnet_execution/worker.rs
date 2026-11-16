//! Finite durable jobs only. No source acquisition, artificial price/time or chain actions.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

async fn barrier(store: &Store, key: &str, reason: &str) -> anyhow::Result<()> {
    let mut t = write(store)
        .await
        .map_err(|_| anyhow::anyhow!("worker metadata unavailable"))?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers WHERE account=$1 AND reason=$2)",
    )
    .bind(key)
    .bind(reason)
    .fetch_one(&mut *t)
    .await?;
    if !exists {
        sqlx::query("INSERT INTO devnet_rehearsal_barriers(account,reason,evidence,created_ns) VALUES($1,$2,$3,$4::text::numeric)").bind(key).bind(reason).bind(json!({"basis":"durable_job_processing_failure","no_replacement_source":true})).bind(now(&mut t).await.map_err(|_|anyhow::anyhow!("clock"))?.to_string()).execute(&mut *t).await?;
    }
    sqlx::query(
        "UPDATE devnet_rehearsal_worker_state SET state='blocked',last_error=$2 WHERE account=$1",
    )
    .bind(key)
    .bind(reason)
    .execute(&mut *t)
    .await?;
    t.commit().await?;
    Ok(())
}
async fn step(store: &Store) -> anyhow::Result<()> {
    let mut t = write(store)
        .await
        .map_err(|_| anyhow::anyhow!("worker transaction unavailable"))?;
    let row=sqlx::query("SELECT a.account,a.processed_input,COALESCE(a.lease_until>clock_timestamp(),false) AS leased,i.nonce,i.input_seq,i.sample_input_seq,i.preflight_id,i.arrival_second,g.source_input,g.expires_ns::text AS expiry,g.chain_received_ns::text AS chain_received,d.drain_input_seq FROM devnet_rehearsal_accounts r JOIN accounts a USING(account) JOIN devnet_rehearsal_worker_state ws USING(account) JOIN devnet_rehearsal_intents i USING(account) JOIN devnet_rehearsal_go g ON g.id=i.go_id LEFT JOIN devnet_rehearsal_drains d ON d.account=i.account AND d.nonce=i.nonce WHERE ws.retry_after_ns<=floor(extract(epoch FROM clock_timestamp())*1000000000) AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers b WHERE b.account=a.account) AND (d.drain_input_seq IS NULL OR d.drain_input_seq>a.processed_input) ORDER BY i.input_seq LIMIT 1 FOR UPDATE OF a")
 .fetch_optional(&mut *t).await?;
    let Some(r) = row else {
        t.commit().await?;
        return Ok(());
    };
    let key: String = r.get("account");
    let n = now(&mut t).await.map_err(|_| anyhow::anyhow!("clock"))?;
    let expiry: u64 = r.get::<String, _>("expiry").parse()?;
    let chain: u64 = r.get::<String, _>("chain_received").parse()?;
    let input: Input = serde_json::from_value(r.get("source_input"))?;
    let source = match input {
        Input::Sample { ts_ns, .. } => ts_ns,
        _ => anyhow::bail!("invalid durable source input"),
    };
    let deadline = expiry
        .min(
            source
                .checked_add(policy::AGE)
                .ok_or_else(|| anyhow::anyhow!("source time overflow"))?,
        )
        .min(
            chain
                .checked_add(policy::AGE)
                .ok_or_else(|| anyhow::anyhow!("chain time overflow"))?,
        );
    if n >= deadline || n < source || n < chain {
        t.rollback().await?;
        barrier(store, &key, "source_or_chain_expired_before_new_processing").await?;
        return Ok(());
    }
    // Never steal an account lease. Durable job stays queued until the actual lease expires.
    if r.get::<bool, _>("leased") {
        sqlx::query("UPDATE devnet_rehearsal_worker_state SET state='waiting_for_live_lease' WHERE account=$1").bind(&key).execute(&mut *t).await?;
        t.commit().await?;
        return Ok(());
    }
    let close = u64::try_from(r.get::<i64, _>("arrival_second"))?
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("arrival second overflow"))?;
    if n / 1_000_000_000 < close {
        t.commit().await?;
        return Ok(());
    }
    if r.get::<Option<i64>, _>("drain_input_seq").is_none() {
        let nonce: i64 = r.get("nonce");
        let tick = Store::append_in(
            &mut t,
            &key,
            &format!("devnet:tick:{nonce}"),
            &Input::Tick {
                now: i64::try_from(close)?,
            },
        )
        .await?;
        let drain = Store::append_in(
            &mut t,
            &key,
            &format!("devnet:drain:{nonce}"),
            &Input::Drain {
                policy: DrainPolicy::default(),
            },
        )
        .await?;
        sqlx::query("INSERT INTO devnet_rehearsal_drains(account,nonce,tick_input_seq,drain_input_seq) VALUES($1,$2,$3,$4)").bind(&key).bind(nonce).bind(tick.input_seq).bind(drain.input_seq).execute(&mut *t).await?;
    }
    let preflight_id = r
        .get::<Option<String>, _>("preflight_id")
        .ok_or_else(|| anyhow::anyhow!("validated preflight evidence missing"))?;
    let p=sqlx::query("SELECT evidence_bytes,evidence_sha256,validated FROM devnet_rehearsal_preflights WHERE id=$1 AND account=$2").bind(preflight_id).bind(&key).fetch_one(&mut *t).await?;
    let bytes: Vec<u8> = p.get("evidence_bytes");
    anyhow::ensure!(
        p.get::<bool, _>("validated") && digest(&bytes) == p.get::<String, _>("evidence_sha256"),
        "preflight evidence mismatch"
    );
    let advisory: super::preflight::Advisory = serde_json::from_slice(&bytes)?;
    let sample_seq: i64 = r.get("sample_input_seq");
    anyhow::ensure!(
        advisory.results.len() == 5 && sample_seq == advisory.prefix_through + 1,
        "preflight sequence mismatch"
    );
    let actual:Option<(i64,i64)>=sqlx::query_as("SELECT tick_input_seq,drain_input_seq FROM devnet_rehearsal_drains WHERE account=$1 AND nonce=$2").bind(&key).bind(r.get::<i64,_>("nonce")).fetch_optional(&mut *t).await?;
    anyhow::ensure!(
        actual == Some((sample_seq + 3, sample_seq + 4)),
        "unexpected input interposed in finite job"
    );
    let expected = advisory
        .results
        .into_iter()
        .enumerate()
        .map(|(i, p)| (sample_seq + i as i64, p))
        .collect();
    sqlx::query("UPDATE devnet_rehearsal_worker_state SET state='processing',last_error=NULL WHERE account=$1").bind(&key).execute(&mut *t).await?;
    t.commit().await?;
    let result = setl8_execution::run_recorded_validated_once(
        store.clone(),
        key.clone(),
        format!("devnet-local-{}", std::process::id()),
        5_000,
        deadline,
        expected,
    )
    .await;
    match result {
        Ok(_) => {
            sqlx::query("UPDATE devnet_rehearsal_worker_state SET state='idle',last_error=NULL WHERE account=$1").bind(&key).execute(store.pool()).await?;
        }
        Err(e) => {
            // A competing live lease or DB transport failure is retried from persisted history.
            // Runtime/canonical/replay failures become permanent reconciliation barriers.
            if e.chain().any(|cause| cause.is::<sqlx::Error>())
                || e.to_string().contains("account lease held")
            {
                sqlx::query("UPDATE devnet_rehearsal_worker_state SET state='retry_wait',last_error=$2,retry_after_ns=$3::text::numeric WHERE account=$1").bind(&key).bind(format!("{e:#}")).bind((n+2_000_000_000).to_string()).execute(store.pool()).await?;
            } else {
                barrier(store, &key, &format!("{e:#}")).await?;
            }
        }
    }
    Ok(())
}
/// Installed only by the reviewed dedicated-profile activation. Absent extension -> no work.
/// This task cannot construct origins, import sources, sign messages or submit transactions.
pub fn worker(store: Store, stopping: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            let valid_profile = dev3000::guard(&store).await.is_ok();
            let extension: Option<String> =
                if valid_profile && installed(&store).await.unwrap_or(false) {
                    sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
                        .fetch_optional(store.pool())
                        .await
                        .unwrap_or(None)
                } else {
                    None
                };
            if extension.as_deref() == Some(digest(EXTENSION.as_bytes()).as_str()) {
                if let Err(e) = super::pipeline::step(&store).await {
                    eprintln!("devnet purchase pipeline deferred: {e:#}");
                }
                if let Err(e) = super::signer_transport::step(&store).await {
                    eprintln!("devnet fixed signer transport deferred: {e:#}");
                }
                if let Err(e) = super::broadcaster::step(&store).await {
                    eprintln!("devnet original-packet broadcaster deferred: {e:#}");
                }
                if let Err(e) = super::publication::step(&store).await {
                    eprintln!("devnet finality observer deferred: {e:#}");
                }
                if let Err(e) = super::publisher::step(&store).await {
                    eprintln!("devnet unsigned producer deferred: {e:#}");
                }
                if let Err(e) = step(&store).await {
                    eprintln!("devnet durable worker deferred: {e:#}");
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signer;
    #[tokio::test]
    #[ignore = "owned disposable55460 fixture only; fabricated config, not genuine chain evidence"]
    async fn durable_finite_job_lease_replay_and_expiry() {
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
        let (mut config, key, _) = super::super::policy::tests::fixture();
        let n = store.host_time_ns().await.unwrap();
        let second = n / 1_000_000_000;
        config.params.size_micro = 2_500_000_000;
        config.params.tier_index = 0;
        config.rules.markets[0].qty_step = 200;
        config.rules.markets[0].qty_min = 200;
        config.params.opened_time = i64::try_from(second - 5).unwrap();
        let account = hex::encode(config.params.account);
        store.register(&config).await.unwrap();
        sqlx::query("INSERT INTO devnet_rehearsal_accounts(singleton,account,wallet,account_address,genesis_proof_sha256,configuration_sha256,origin_evidence_ref,sdk_source_sha256,descriptor_sha256,registered_ns) VALUES(true,$1,$2,$3,$4,$4,$4,$5,$6,$7::text::numeric)").bind(&account).bind(hex::encode(config.params.trader)).bind(bs58::encode(config.params.account).into_string()).bind("11".repeat(32)).bind(SOURCE_SHA).bind(DESCRIPTOR_SHA).bind(n.to_string()).execute(store.pool()).await.unwrap();
        sqlx::query("INSERT INTO devnet_rehearsal_worker_state(account,state) VALUES($1,'idle')")
            .bind(&account)
            .execute(store.pool())
            .await
            .unwrap();
        let make_intent = |nonce, kind, qty, time| {
            let order = setl8_sdk::encode_order(&setl8_sdk::OrderIntent {
                kind,
                market: 0,
                side: 0,
                qty,
                price_e12: 0,
                sl_e12: 0,
                tp_e12: 0,
                target_nonce: 0,
                client_time: time,
            })
            .unwrap();
            let msg = setl8_sdk::signing_message(&config.params.account, nonce, &order).unwrap();
            SignedIntent {
                nonce,
                order,
                signature: key.sign(&msg).to_bytes(),
            }
        };
        let intent = make_intent(1, setl8_sdk::IntentKind::Market, 10_000, second as i64);
        let insufficient = Input::Sample {
            market: 0,
            ts_ns: (second - 3) * 1_000_000_000,
            value: 2_000_000_000_000_000_000_000_000,
            recv_ns: n,
            digest: [0; 32],
        };
        let no_execution = super::super::preflight::evaluate(
            store.clone(),
            account.clone(),
            insufficient.clone(),
            second as i64,
            intent.clone(),
            10_000,
        )
        .await
        .unwrap();
        assert!(
            !no_execution.validated,
            "insufficient-margin scenario must not be admitted without matching execution"
        );
        super::super::preflight::record(&store, &account, &intent, &insufficient, n, &no_execution)
            .await
            .unwrap();
        assert!(store.inputs(&account).await.unwrap().is_empty());
        assert_eq!(
            store.status(&account).await.unwrap()["processed_through"],
            "0"
        );
        let admitted: i64 =
            sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_intents WHERE account=$1")
                .bind(&account)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(admitted, 0);
        inject(
            &store,
            &account,
            "market",
            (second - 3) * 1_000_000_000,
            n,
            &intent,
        )
        .await;
        let lease = store
            .acquire(&account, "fixture-owner", 5_000)
            .await
            .unwrap();
        step(&store).await.unwrap();
        let state: String =
            sqlx::query_scalar("SELECT state FROM devnet_rehearsal_worker_state WHERE account=$1")
                .bind(&account)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(state, "waiting_for_live_lease");
        assert_eq!(store.inputs(&account).await.unwrap().len(), 3);
        store.release(&lease).await.unwrap();
        let current = store.host_time_ns().await.unwrap();
        let close_at = (second + 1) * 1_000_000_000;
        if current < close_at {
            tokio::time::sleep(Duration::from_nanos(close_at - current + 1_000_000)).await;
        }
        step(&store).await.unwrap();
        let status = store.status(&account).await.unwrap();
        assert_eq!(status["processed_through"], "5");
        let before = setl8_execution::verify_recovery(store.clone(), account.clone())
            .await
            .unwrap();
        assert_eq!(before["positions"].as_array().unwrap().len(), 1);
        assert_ne!(before["journal_seq"], "0");
        let inputs = store.inputs(&account).await.unwrap();
        assert!(
            matches!(inputs[0].event,Input::Sample{ts_ns,recv_ns,value,..} if ts_ns==(second-3)*1_000_000_000 && recv_ns==n && value==100_000_000_000_000_000_000_000)
        );
        assert_eq!(inputs[1].event, Input::Tick { now: second as i64 });
        assert_eq!(
            inputs[3].event,
            Input::Tick {
                now: (second + 1) as i64
            }
        );
        let j: Value = sqlx::query_scalar(
            "SELECT payload FROM journal_work WHERE account=$1 ORDER BY work_id LIMIT 1",
        )
        .bind(&account)
        .fetch_one(store.pool())
        .await
        .unwrap();
        let rows =
            setl8_execution::journal_event_rows(&serde_json::from_value(j).unwrap()).unwrap();
        let arrival_text = second.to_string();
        assert!(rows.iter().any(
            |r| r["kind"] == "fill" && r["time_unix_s"].as_str() == Some(arrival_text.as_str())
        ));
        let replay = setl8_execution::run_recorded_once(
            store.clone(),
            account.clone(),
            "fixture-committed-replay".into(),
            5_000,
            1,
        )
        .await
        .unwrap();
        assert_eq!(before, replay);
        step(&store).await.unwrap();
        assert_eq!(store.inputs(&account).await.unwrap().len(), 5);
        let original = store
            .append(
                &account,
                "",
                &Input::Intent {
                    intent: intent.clone(),
                },
            )
            .await
            .unwrap();
        assert!(original.duplicate);
        assert_eq!(original.input_seq, 3);
        let changed = make_intent(1, setl8_sdk::IntentKind::Market, 20_000, second as i64);
        assert!(store
            .append(&account, "", &Input::Intent { intent: changed })
            .await
            .unwrap_err()
            .to_string()
            .contains("idempotency conflict"));
        let expired_n = store.host_time_ns().await.unwrap();
        let stale_source = (expired_n - policy::AGE - 2_000_000) / 1_000_000 * 1_000_000;
        let close = make_intent(
            2,
            setl8_sdk::IntentKind::Close,
            0,
            (stale_source / 1_000_000_000) as i64,
        );
        inject(
            &store,
            &account,
            "whole_close",
            stale_source,
            expired_n - policy::AGE,
            &close,
        )
        .await;
        step(&store).await.unwrap();
        let state: String =
            sqlx::query_scalar("SELECT state FROM devnet_rehearsal_worker_state WHERE account=$1")
                .bind(&account)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(state, "blocked");
        assert_eq!(store.inputs(&account).await.unwrap().len(), 8);
        assert_eq!(
            store.status(&account).await.unwrap()["processed_through"],
            "5"
        );
        assert_eq!(
            setl8_execution::verify_recovery(store.clone(), account.clone())
                .await
                .unwrap(),
            before
        );
        assert!(setl8_execution::run_recorded_once(
            store.clone(),
            account.clone(),
            "fixture-expired-new".into(),
            5_000,
            1
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("recorded source expired"));
        assert_eq!(
            store.status(&account).await.unwrap()["processed_through"],
            "5"
        );
    }
    #[tokio::test]
    #[ignore = "owned disposable55460 fixture after finite worker test"]
    async fn prepared_message_rolls_back_with_work_context() {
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
        let (work, account): (i64, String) = sqlx::query_as(
            "SELECT work_id,account FROM journal_work WHERE publication_state='pending' ORDER BY work_id LIMIT 1",
        ).fetch_one(store.pool()).await.unwrap();
        let lease = store
            .acquire(&account, "fixture-unsigned-atomicity", 5_000)
            .await
            .unwrap();
        let mut tx = store.pool().begin().await.unwrap();
        let message = b"disposable original message";
        let attempt =
            Store::prepare_message_in(&mut tx, &lease, work, message, &json!({"fixture":true}))
                .await
                .unwrap();
        let retained: Vec<u8> =
            sqlx::query_scalar("SELECT message FROM publication_attempts WHERE attempt_id=$1")
                .bind(attempt)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(retained, message);
        assert!(sqlx::query(
            "INSERT INTO devnet_rehearsal_work_contexts(work_evidence_id,work_evidence_sha256,account,
              work_id,attempt_id,reference,trusted_work_bytes,work_evidence_bytes,work_payload_bytes)
             VALUES('fixture','fixture',$1,$2,$3,'{}',$4,''::bytea,''::bytea)",
        ).bind(&account).bind(work).bind(attempt).bind(vec![0u8;65537])
          .execute(&mut *tx).await.is_err());
        tx.rollback().await.unwrap();
        let state: String =
            sqlx::query_scalar("SELECT publication_state FROM journal_work WHERE work_id=$1")
                .bind(work)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(state, "pending");
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM publication_attempts WHERE attempt_id=$1)",
        )
        .bind(attempt)
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert!(!exists);
        store.release(&lease).await.unwrap();
    }
    async fn inject(
        store: &Store,
        account: &str,
        stage: &str,
        source: u64,
        received: u64,
        intent: &SignedIntent,
    ) {
        // Privileged fixture setup ONLY; no trusted origin/source factory is exposed by production.
        let id = auth::random_hex().unwrap();
        let input = Input::Sample {
            market: 0,
            ts_ns: source,
            value: 100_000_000_000_000_000_000_000,
            recv_ns: received,
            digest: [0; 32],
        };
        let created = source;
        let expires = source + policy::AGE;
        let preflight_id = if source + policy::AGE > store.host_time_ns().await.unwrap() {
            let quantity = setl8_sdk::decode_order(&intent.order).unwrap().qty;
            let advisory = super::super::preflight::evaluate(
                store.clone(),
                account.to_string(),
                input.clone(),
                (received / 1_000_000_000) as i64,
                intent.clone(),
                quantity,
            )
            .await
            .unwrap();
            assert!(advisory.validated);
            Some(
                super::super::preflight::record(
                    store, account, intent, &input, received, &advisory,
                )
                .await
                .unwrap(),
            )
        } else {
            None
        };
        let mut t = store.pool().begin().await.unwrap();
        sqlx::query("INSERT INTO devnet_rehearsal_go(id,account,stage,source_stream,source_capture_ref,verifier_receive_ns,backend_receive_ns,observation,observation_sha256,chain_snapshot_ref,chain_received_ns,configuration_sha256,created_ns,expires_ns,source_input) VALUES($1,$2,$3,'offline-fixture',$1,$4::text::numeric,$4::text::numeric,$5,$6,$6,$4::text::numeric,$6,$7::text::numeric,$8::text::numeric,$9)").bind(&id).bind(account).bind(stage).bind(received.to_string()).bind(json!({"fixture":true})).bind("11".repeat(32)).bind(created.to_string()).bind(expires.to_string()).bind(serde_json::to_value(&input).unwrap()).execute(&mut *t).await.unwrap();
        let sample = Store::append_in(&mut t, account, &format!("fixture-source-{id}"), &input)
            .await
            .unwrap();
        let arrival = Store::append_in(
            &mut t,
            account,
            &format!("fixture-arrival-{id}"),
            &Input::Tick {
                now: (received / 1_000_000_000) as i64,
            },
        )
        .await
        .unwrap();
        let receipt = Store::append_in(
            &mut t,
            account,
            "",
            &Input::Intent {
                intent: intent.clone(),
            },
        )
        .await
        .unwrap();
        sqlx::query("INSERT INTO devnet_rehearsal_intents(account,nonce,kind,sample_input_seq,arrival_tick_input_seq,input_seq,admitted_ns,arrival_second,go_id,signed_intent_json_sha256,preflight_id) VALUES($1,$2,$3,$4,$5,$6,$7::text::numeric,$8,$9,$10,$11)").bind(account).bind(i64::from(intent.nonce)).bind(stage).bind(sample.input_seq).bind(arrival.input_seq).bind(receipt.input_seq).bind(received.to_string()).bind((received/1_000_000_000)as i64).bind(id).bind(digest(&serde_json::to_vec(intent).unwrap())).bind(preflight_id).execute(&mut *t).await.unwrap();
        t.commit().await.unwrap();
    }
}
