//! One OS thread owns each evaluator. Database and HTTP code exchange Send data only.
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::Value;
use setl8_common::*;
use setl8_evaluator_service::Runtime;
use setl8_storage::Store;
use tokio::sync::oneshot;

/// Replays the committed prefix, verifies every output, then commits unprocessed
/// inputs one at a time. The runtime is dropped on any failure, including an
/// ambiguous database response. A restart decides from committed SQL evidence.
pub async fn run_once(store: Store, account: String, holder: String, ttl_ms: i64) -> Result<Value> {
    run_with_deadline(store, account, holder, ttl_ms, None, None).await
}
/// Host admission deadline for a finite recorded-source job. Committed replay is
/// independent of today's wall time; only new application/commit checks freshness.
/// Time is never read by the canonical evaluator itself.
pub async fn run_recorded_once(
    store: Store,
    account: String,
    holder: String,
    ttl_ms: i64,
    deadline_ns: u64,
) -> Result<Value> {
    run_with_deadline(store, account, holder, ttl_ms, Some(deadline_ns), None).await
}
/// Compare each finite job result with the advisory run before committing it.
pub async fn run_recorded_validated_once(
    store: Store,
    account: String,
    holder: String,
    ttl_ms: i64,
    deadline_ns: u64,
    expected: Vec<(i64, ProcessingResult)>,
) -> Result<Value> {
    run_with_deadline(
        store,
        account,
        holder,
        ttl_ms,
        Some(deadline_ns),
        Some(expected),
    )
    .await
}
async fn run_with_deadline(
    store: Store,
    account: String,
    holder: String,
    ttl_ms: i64,
    deadline_ns: Option<u64>,
    expected: Option<Vec<(i64, ProcessingResult)>>,
) -> Result<Value> {
    let handle = tokio::runtime::Handle::current();
    let (send, recv) = oneshot::channel();
    std::thread::Builder::new()
        .name(format!(
            "lev-{}",
            account.chars().take(8).collect::<String>()
        ))
        .spawn(move || {
            let result = handle.block_on(async {
                let lease = store.acquire(&account, &holder, ttl_ms).await?;
                let result =
                    process_owned(&store, &lease, ttl_ms, deadline_ns, expected.as_deref()).await;
                if let Err(e) = &result {
                    let _ = store.record_error(&lease, &format!("{e:#}")).await;
                }
                let released = store.release(&lease).await;
                let view = result?;
                released?;
                Ok(view)
            });
            let _ = send.send(result);
        })?;
    recv.await
        .map_err(|_| anyhow!("account worker terminated without a result"))?
}
async fn fresh(store: &Store, deadline_ns: Option<u64>) -> Result<()> {
    if let Some(deadline) = deadline_ns {
        let now = store.host_time_ns().await?;
        ensure!(
            now < deadline,
            "recorded source expired before new processing; reconciliation required"
        );
    }
    Ok(())
}
async fn process_owned(
    store: &Store,
    lease: &Lease,
    ttl_ms: i64,
    deadline_ns: Option<u64>,
    expected: Option<&[(i64, ProcessingResult)]>,
) -> Result<Value> {
    let config = store.config(&lease.account).await?;
    let mut runtime = Runtime::new(&config)?;
    let status = store.status(&lease.account).await?;
    let cursor: i64 = status["processed_through"]
        .as_str()
        .context("cursor missing")?
        .parse()?;
    let inputs = store.inputs(&lease.account).await?;
    let mut expected_seq = 1_i64;
    for input in inputs {
        ensure!(input.seq == expected_seq, "ordered input gap");
        expected_seq = expected_seq
            .checked_add(1)
            .context("input sequence overflow")?;
        store.renew(lease, ttl_ms).await?;
        if input.result.is_none() {
            fresh(store, deadline_ns).await?;
        }
        let result = runtime
            .apply(&input.event)
            .with_context(|| format!("input {} cannot be processed", input.seq))?;
        if let Some((_, advisory)) =
            expected.and_then(|rows| rows.iter().find(|(seq, _)| *seq == input.seq))
        {
            ensure!(
                &result == advisory,
                "worker differs from validated uncommitted preflight at input {}",
                input.seq
            );
        }
        match input.result {
            Some(old) => {
                ensure!(input.seq <= cursor, "result beyond processing cursor");
                ensure!(
                    old == result,
                    "deterministic replay mismatch at input {}",
                    input.seq
                );
            }
            None => {
                ensure!(
                    input.seq > cursor,
                    "committed result missing at input {}",
                    input.seq
                );
                let executed = execution_evidence(&result)?;
                fresh(store, deadline_ns).await?;
                store.commit(lease, input.seq, &result, &executed).await?;
            }
        }
    }
    ensure!(
        cursor < expected_seq,
        "processing cursor ahead of input history"
    );
    Ok(runtime.view())
}
/// Recovery-only verification does no writes and requires no lease. A concurrent
/// writer may append later inputs; the selected committed results stay immutable.
pub async fn verify_recovery(store: Store, account: String) -> Result<Value> {
    let handle = tokio::runtime::Handle::current();
    let (send, recv) = oneshot::channel();
    std::thread::spawn(move || {
        let result = handle.block_on(async {
            let config = store.config(&account).await?;
            let mut runtime = Runtime::new(&config)?;
            let inputs = store.inputs(&account).await?;
            let mut expected = 1;
            let mut pending_seen = false;
            for input in inputs {
                ensure!(input.seq == expected, "ordered input gap");
                expected += 1;
                let Some(old) = input.result else {
                    pending_seen = true;
                    continue;
                };
                ensure!(!pending_seen, "result after unprocessed input");
                let replay = runtime.apply(&input.event)?;
                ensure!(
                    replay == old,
                    "deterministic replay mismatch at input {}",
                    input.seq
                );
            }
            Ok(runtime.view())
        });
        let _ = send.send(result);
    });
    recv.await.map_err(|_| anyhow!("recovery thread failed"))?
}
fn execution_evidence(result: &ProcessingResult) -> Result<Vec<(u32, String)>> {
    let mut ids = Vec::new();
    for j in &result.journals {
        let batch = decode_journal(j)?;
        for e in batch.events {
            if let setl8_sdk::journal::JournalEvent::Fill { intent_id, .. }
            | setl8_sdk::journal::JournalEvent::Close { intent_id, .. } = e
            {
                if intent_id != 0 {
                    ids.push((intent_id, j.seq.to_string()));
                }
            }
        }
    }
    Ok(ids)
}

fn decode_journal(j: &JournalWork) -> Result<setl8_sdk::journal::JournalBatch> {
    setl8_sdk::journal::JournalBatch::decode(&hex::decode(&j.encoded_hex)?)
        .map_err(|e| anyhow!("invalid canonical batch: {e:?}"))
}
/// Public read projection of exactly emitted canonical events; never receipt-derived fills.
pub fn journal_event_rows(j: &JournalWork) -> Result<Vec<Value>> {
    use setl8_sdk::journal::JournalEvent;
    let batch = decode_journal(j)?;
    let wire_hash = digest(&hex::decode(&j.encoded_hex)?);
    let mut rows = Vec::new();
    for (index, event) in batch.events.iter().enumerate() {
        let mut row = match event {
            JournalEvent::Fill {
                market,
                side,
                order_kind,
                qty,
                price_e12,
                time,
                intent_id,
                ..
            } => {
                serde_json::json!({"kind":"fill","market":market.to_string(),"side":if side.as_u8()==0{"long"}else{"short"},"order_kind":order_kind.as_u8().to_string(),"qty":qty.to_string(),"price_e12":price_e12.to_string(),"entry_e12":null,"time_unix_s":time.to_string(),"intent_nonce":intent_id.to_string(),"pnl_micro_usd":null,"credited_micro_usd":null,"fee_micro_usd":null,"quick":null,"close_reason":null})
            }
            JournalEvent::Close {
                market,
                side,
                qty,
                entry_e12,
                exit_e12,
                time,
                pnl,
                quick,
                credited,
                reason,
                intent_id,
                ..
            } => {
                serde_json::json!({"kind":"close","market":market.to_string(),"side":if side.as_u8()==0{"long"}else{"short"},"order_kind":null,"qty":qty.to_string(),"price_e12":exit_e12.to_string(),"entry_e12":entry_e12.to_string(),"time_unix_s":time.to_string(),"intent_nonce":intent_id.to_string(),"pnl_micro_usd":pnl.to_string(),"credited_micro_usd":credited.to_string(),"fee_micro_usd":null,"quick":quick,"close_reason":reason.as_u8().to_string()})
            }
            JournalEvent::Fee {
                kind,
                market,
                amount,
                time,
            } => {
                serde_json::json!({"kind":"fee","market":market.to_string(),"side":null,"order_kind":null,"qty":null,"price_e12":null,"entry_e12":null,"time_unix_s":time.to_string(),"intent_nonce":null,"pnl_micro_usd":null,"credited_micro_usd":null,"fee_micro_usd":amount.to_string(),"fee_kind":kind.as_u8().to_string(),"quick":null,"close_reason":null})
            }
            _ => continue,
        };
        row["id"] = serde_json::json!(format!("{}:{index}", j.journal_hash));
        row["journal_hash"] = serde_json::json!(j.journal_hash);
        row["journal_seq"] = serde_json::json!(j.seq.to_string());
        row["event_index"] = serde_json::json!(index.to_string());
        row["encoded_sha256"] = serde_json::json!(wire_hash);
        row["balance_after_batch_micro_usd"] = j.account_after["b"].clone();
        row["sample_proof"]=event.proof_index().and_then(|i|batch.proofs.get(i)).map(|p|serde_json::json!({"source":p.source.to_string(),"feed_id":hex::encode(p.feed_id),"timestamp_ns":p.timestamp_ns.to_string(),"value_e18":p.quantized_value.to_string()})).unwrap_or(Value::Null);
        rows.push(row);
    }
    Ok(rows)
}
