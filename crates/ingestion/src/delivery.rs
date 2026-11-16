//! Deterministic local delivery harness. Live market-data admission remains disabled.
use crate::{catalog, Normalization};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_common::{digest, AccountConfig, Input};
use setl8_storage::Store;
use sqlx::Row;

pub async fn register_test_delivery(store: &Store, account: &str, stream: &str) -> Result<()> {
    let policy: Value =
        sqlx::query_scalar("SELECT policy FROM observation_streams WHERE stream=$1")
            .bind(stream)
            .fetch_one(store.pool())
            .await?;
    ensure!(
        policy["purpose"] == "synthetic_test",
        "live admission is disabled pending measured late-data policy"
    );
    let config = store.config(account).await?;
    let origin_hash = digest(&serde_json::to_vec(&config)?);
    sqlx::query("INSERT INTO market_delivery(account,stream,source_second,mode,origin_sha256) VALUES($1,$2,$3,'fail_closed',$4) ON CONFLICT DO NOTHING")
        .bind(account).bind(stream).bind(config.params.opened_time).bind(&origin_hash).execute(store.pool()).await?;
    let row = sqlx::query("SELECT stream,origin_sha256 FROM market_delivery WHERE account=$1")
        .bind(account)
        .fetch_one(store.pool())
        .await?;
    ensure!(
        row.get::<String, _>("stream") == stream
            && row.get::<String, _>("origin_sha256") == origin_hash,
        "delivery origin conflict"
    );
    Ok(())
}
pub async fn deliver_next(store: &Store, account: &str) -> Result<bool> {
    let mut tx = store.pool().begin().await?;
    let row = sqlx::query("SELECT * FROM market_delivery WHERE account=$1 FOR UPDATE")
        .bind(account)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        row.get::<Option<String>, _>("blocked_reason").is_none(),
        "market delivery blocked pending reconciliation"
    );
    ensure!(
        row.get::<String, _>("mode") == "fail_closed",
        "live admission disabled"
    );
    let stream: String = row.get("stream");
    let last: i64 = row.get("last_capture");
    let policy: Value =
        sqlx::query_scalar("SELECT policy FROM observation_streams WHERE stream=$1")
            .bind(&stream)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        policy["purpose"] == "synthetic_test",
        "live admission disabled"
    );
    let Some(result) = sqlx::query_scalar::<_, Value>(
        "SELECT result FROM normalization_results WHERE stream=$1 AND capture_seq=$2",
    )
    .bind(&stream)
    .bind(last + 1)
    .fetch_optional(&mut *tx)
    .await?
    else {
        tx.commit().await?;
        return Ok(false);
    };
    let normalized: Normalization = serde_json::from_value(result)?;
    let origin = sqlx::query(
        "SELECT initial_config,config_sha256,view FROM accounts WHERE account=$1 FOR UPDATE",
    )
    .bind(account)
    .fetch_one(&mut *tx)
    .await?;
    let config: AccountConfig = serde_json::from_value(origin.get("initial_config"))?;
    ensure!(
        digest(&serde_json::to_vec(&config)?) == row.get::<String, _>("origin_sha256"),
        "account origin drift"
    );
    let pending_clock:Option<i64>=sqlx::query_scalar("SELECT max(CASE WHEN input->>'type' IN ('tick','pass_requested') THEN (input->>'now')::bigint WHEN input->>'type'='sample' THEN floor((input->>'ts_ns')::numeric/1000000000)::bigint END) FROM ordered_inputs WHERE account=$1")
        .bind(account).fetch_one(&mut *tx).await?;
    let mut second = row
        .get::<i64, _>("source_second")
        .max(pending_clock.unwrap_or(config.params.opened_time));
    let mut per_market: Value = row.get("per_market");
    let mut blocked = None;
    let relevant_issue = normalized.issues.iter().find(|i| {
        i.market.is_none() || config.rules.markets.iter().any(|m| Some(m.id) == i.market)
    });
    if normalized.transport_gap || relevant_issue.is_some() {
        blocked = Some("transport gap or normalization error requires reconciliation".to_owned());
    }
    let launch = catalog()?;
    for (index, sample) in normalized.samples.iter().enumerate() {
        let Some(m) = config
            .rules
            .markets
            .iter()
            .find(|m| m.id == sample.identity.market)
        else {
            continue;
        };
        let key = format!("market:{stream}:{}:{index}", last + 1);
        let id = m.id.to_string();
        let prior = per_market.get(&id).cloned().unwrap_or(Value::Null);
        let ns = i64::try_from(sample.source_ns / 1_000_000_000)?;
        let reason = if blocked.is_some() {
            Some("blocked_by_prior_evidence")
        } else if m.source != sample.identity.source
            || hex::encode(m.feed_id) != sample.identity.feed_id
            || !launch.iter().any(|l| l == &sample.identity)
        {
            Some("source_config_mismatch")
        } else if prior["source_ns"].as_str() == Some(&sample.source_ns.to_string())
            && prior["value_e18"].as_str() == Some(&sample.value_e18.to_string())
        {
            Some("duplicate")
        } else if prior["source_ns"]
            .as_str()
            .map(|s| s.parse::<u64>())
            .transpose()?
            .is_some_and(|p| sample.source_ns <= p)
        {
            Some("provider_timestamp_regression_or_conflict")
        } else if ns < second {
            Some("late_beyond_admitted_account_second")
        } else if sample.source_ns / 1_000_000_000 > sample.receive_ns / 1_000_000_000 + 5 {
            Some("future_provider_timestamp")
        } else if (sample.receive_ns / 1_000_000_000)
            .saturating_sub(sample.source_ns / 1_000_000_000)
            > u64::from(m.max_age_secs)
        {
            Some("stale_at_receipt")
        } else {
            None
        };
        let input_seq = if reason.is_none() {
            let receipt = Store::append_in(
                &mut tx,
                account,
                &format!("md:{}", digest(key.as_bytes())),
                &sample.input(),
            )
            .await?;
            second = second.max(ns);
            per_market[&id] = json!({"source_ns":sample.source_ns.to_string(),"value_e18":sample.value_e18.to_string()});
            Some(receipt.input_seq)
        } else {
            None
        };
        if let Some(reason) = reason {
            if reason != "duplicate" {
                blocked.get_or_insert(reason.into());
            }
        }
        sqlx::query("INSERT INTO observation_deliveries(account,evidence_key,input_seq,decision) VALUES($1,$2,$3,$4)")
            .bind(account).bind(&key).bind(input_seq).bind(json!({"decision":reason.unwrap_or("admitted"),"normalized":sample})).execute(&mut *tx).await?;
    }
    if let Some(reason) = &blocked {
        // A gap records evidence and never fills missing prices or advances time.
        let capture = setl8_observation::Archive::get_in(&mut tx, &stream, last + 1).await?;
        for m in &config.rules.markets {
            let key = format!("gap:{stream}:{}:{}", last + 1, m.id);
            let from_ns = per_market[&m.id.to_string()]["source_ns"]
                .as_str()
                .map(|s| s.parse())
                .transpose()?
                .unwrap_or(capture.capture.started_ns);
            let input = Input::Gap {
                market: m.id,
                from_ns: from_ns.min(capture.capture.received_ns),
                to_ns: capture.capture.received_ns,
                evidence: format!("raw:{stream}:{}:{reason}", last + 1),
            };
            let receipt = Store::append_in(
                &mut tx,
                account,
                &format!("md:{}", digest(key.as_bytes())),
                &input,
            )
            .await?;
            sqlx::query("INSERT INTO observation_deliveries(account,evidence_key,input_seq,decision) VALUES($1,$2,$3,$4)")
                .bind(account).bind(key).bind(receipt.input_seq).bind(json!({"decision":"gap_and_block","reason":reason})).execute(&mut *tx).await?;
        }
    }
    sqlx::query("UPDATE market_delivery SET last_capture=$2,source_second=$3,per_market=$4,blocked_reason=$5 WHERE account=$1")
        .bind(account).bind(last+1).bind(second).bind(per_market).bind(blocked).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}
