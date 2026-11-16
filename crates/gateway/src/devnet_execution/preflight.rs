//! Disposable canonical replay after REAL closure. No live lease or canonical storage writes.
use super::*;
use anyhow::{ensure, Context, Result};
use setl8_common::{Outcome, ProcessingResult};
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Advisory {
    pub prefix_through: i64,
    pub prefix_view: Value,
    pub results: Vec<ProcessingResult>,
    pub validated: bool,
}
/// Caller captures actual arrival first and keeps its input identity unchanged.
pub(super) async fn evaluate(
    store: Store,
    key: String,
    source: Input,
    arrival: i64,
    intent: SignedIntent,
    quantity: u64,
) -> Result<Advisory> {
    let close = arrival.checked_add(1).context("arrival overflow")?;
    let close_ns = u64::try_from(close)?
        .checked_mul(1_000_000_000)
        .context("arrival ns overflow")?;
    let current = store.host_time_ns().await?;
    if current < close_ns {
        ensure!(
            close_ns - current <= 1_000_000_000,
            "host clock regression: closure wait exceeds remaining actual second"
        );
        tokio::time::sleep(std::time::Duration::from_nanos(close_ns - current)).await;
    }
    ensure!(
        store.host_time_ns().await? >= close_ns,
        "host clock regressed before real closure"
    );
    let config = store.config(&key).await?;
    let prefix = store.inputs(&key).await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("devnet-advisory".into())
        .spawn(move || {
            let result = (|| -> Result<Advisory> {
                let mut runtime = setl8_evaluator_service::Runtime::new(&config)?;
                let mut prefix_through = 0;
                for input in prefix {
                    ensure!(
                        input.seq == prefix_through + 1,
                        "preflight ordered prefix gap"
                    );
                    let old = input
                        .result
                        .context("preflight cannot overtake unprocessed input")?;
                    let result = runtime.apply(&input.event)?;
                    ensure!(old == result, "preflight immutable prefix replay mismatch");
                    prefix_through = input.seq;
                }
                let prefix_view = runtime.view();
                let nonce = intent.nonce;
                let order = setl8_sdk::decode_order(&intent.order)?;
                let expected = match order.kind {
                    setl8_sdk::IntentKind::Market => "fill",
                    setl8_sdk::IntentKind::Close => "close",
                    _ => anyhow::bail!("finite order required"),
                };
                let candidates = [
                    source,
                    Input::Tick { now: arrival },
                    Input::Intent { intent },
                    Input::Tick { now: close },
                    Input::Drain {
                        policy: DrainPolicy::default(),
                    },
                ];
                let mut results = Vec::new();
                let mut validated = false;
                let mut failed = false;
                for event in candidates {
                    let result = runtime.apply(&event)?;
                    if matches!(result.outcome, Outcome::Refused { .. }) {
                        failed = true;
                    }
                    for journal in &result.journals {
                        let bytes = hex::decode(&journal.encoded_hex)?;
                        let batch = setl8_sdk::journal::JournalBatch::decode(&bytes)
                            .map_err(|e| anyhow::anyhow!("advisory SDK decode: {e:?}"))?;
                        if batch
                            .events
                            .iter()
                            .any(|e| matches!(e, setl8_sdk::journal::JournalEvent::Fail { .. }))
                        {
                            failed = true;
                        }
                        for row in setl8_execution::journal_event_rows(journal)? {
                            if row["intent_nonce"].as_str() == Some(nonce.to_string().as_str())
                                && row["qty"].as_str() == Some(quantity.to_string().as_str())
                                && row["time_unix_s"].as_str() == Some(arrival.to_string().as_str())
                                && row["kind"] == expected
                            {
                                validated = true;
                            }
                        }
                    }
                    results.push(result);
                }
                Ok(Advisory {
                    prefix_through,
                    prefix_view,
                    results,
                    validated: validated && !failed,
                })
            })();
            let _ = tx.send(result);
        })?;
    rx.await.context("advisory thread ended without result")?
}
pub(super) async fn record(
    store: &Store,
    key: &str,
    intent: &SignedIntent,
    source: &Input,
    arrival_ns: u64,
    advisory: &Advisory,
) -> Result<String> {
    let id = auth::random_hex().map_err(|_| anyhow::anyhow!("entropy"))?;
    let bytes = serde_json::to_vec(advisory)?;
    let n = store.host_time_ns().await?;
    sqlx::query("INSERT INTO devnet_rehearsal_preflights(id,account,nonce,signed_intent_sha256,source_input,arrival_ns,completed_ns,validated,evidence_bytes,evidence_sha256) VALUES($1,$2,$3,$4,$5,$6::text::numeric,$7::text::numeric,$8,$9,$10)").bind(&id).bind(key).bind(i64::from(intent.nonce)).bind(digest(&serde_json::to_vec(intent)?)).bind(serde_json::to_value(source)?).bind(arrival_ns.to_string()).bind(n.to_string()).bind(advisory.validated).bind(&bytes).bind(digest(&bytes)).execute(store.pool()).await?;
    Ok(id)
}
