//! One-use exact-packet broadcaster, OFF without a distinct reviewed submission grant.
//! Claim precedes network. Restart/timeout never resends or obtains another signature.
use super::*;
use anyhow::{ensure, Context, Result};
use futures_util::StreamExt;
use std::time::Duration;
fn grant(plan: &Value) -> Result<()> {
    ensure!(
        plan["transaction_submission_enabled"] == true,
        "transaction submission is not armed"
    );
    let sha = plan["submission_grant_sha256"]
        .as_str()
        .context("distinct human submission grant")?;
    ensure!(
        sha.len() == 64
            && sha != "0".repeat(64)
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "explicit submission grant hash"
    );
    ensure!(
        plan["submission_policy"]
            == json!({"operator":"solana_public_devnet","max_attempts":"1","encoding":"base64","maxRetries":0,"skipPreflight":false,"preflightCommitment":"finalized"}),
        "reviewed finite original-packet send policy"
    );
    Ok(())
}
async fn send(store: &Store, r: &sqlx::postgres::PgRow, plan: &Value) -> Result<()> {
    grant(plan)?;
    let work: Value = serde_json::from_slice(&r.get::<Vec<u8>, _>("trusted_work_bytes"))?;
    let packet: Vec<u8> = r.get("packet");
    let signature: String = r.get("signature");
    let work_id: i64 = r.get("work_id");
    let account: String = r.get("account");
    ensure!(
        packet.len() <= 1232
            && packet.len() >= 65
            && packet[0] == 1
            && hex::encode(&packet[65..]) == work["message_hex"]
            && bs58::encode(&packet[1..65]).into_string() == signature,
        "original exact persisted packet"
    );
    let request = json!({"jsonrpc":"2.0","id":format!("setl8-original-packet:{work_id}"),"method":"sendTransaction","params":[super::publisher::base64(&packet),{"encoding":"base64","maxRetries":0,"skipPreflight":false,"preflightCommitment":"finalized"}]});
    let request_bytes = serde_json::to_vec(&request)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .build()?;
    let mut tx = store.pool().begin().await?;
    let live:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts a JOIN devnet_rehearsal_runs r ON r.expected_account=a.account WHERE a.account=$1 AND r.run_id=$2 AND a.lease_holder=$3 AND a.lease_epoch=$4 AND a.lease_until>clock_timestamp() AND r.expires_ns>floor(extract(epoch FROM clock_timestamp())*1000000000) AND floor(extract(epoch FROM clock_timestamp())*1000000000)<$5::text::numeric) AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_barriers WHERE account=$1)").bind(&account).bind(work["run_id"].as_str().context("run")?).bind(work["holder"].as_str().context("holder")?).bind(work["lease_epoch"].as_str().context("epoch")?.parse::<i64>()?).bind(work["context_expires_unix_ns"].as_str().context("original context expiry")?).fetch_one(&mut *tx).await?;
    ensure!(
        live,
        "original send context/run/fence expired; reconcile without send"
    );
    let n = now(&mut tx).await.map_err(|_| anyhow::anyhow!("clock"))?;
    sqlx::query("INSERT INTO devnet_rehearsal_send_attempts(work_id,signature,packet_sha256,request_bytes,request_sha256,claimed_ns) VALUES($1,$2,$3,$4,$5,$6::text::numeric)").bind(work_id).bind(&signature).bind(digest(&packet)).bind(&request_bytes).bind(digest(&request_bytes)).bind(n.to_string()).execute(&mut *tx).await?;
    tx.commit().await?;
    let outcome = (async {
        let response = client
            .post("https://api.devnet.solana.com/")
            .header("Accept-Encoding", "identity")
            .header("Content-Type", "application/json")
            .body(request_bytes)
            .send()
            .await?;
        let status = i32::from(response.status().as_u16());
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(p) = stream.next().await {
            let p = p?;
            ensure!(bytes.len() + p.len() <= 65536, "submission response limit");
            bytes.extend(p);
        }
        Ok::<_, anyhow::Error>((status, bytes))
    })
    .await;
    let (status, body, error) = match outcome {
        Ok((status, body)) => {
            let v = serde_json::from_slice::<Value>(&body);
            let valid = status == 200
                && v.as_ref().is_ok_and(|v| {
                    v["jsonrpc"] == "2.0"
                        && v["id"] == request["id"]
                        && v.get("error").is_none()
                        && v["result"] == signature
                });
            (
                Some(status),
                body,
                if valid {
                    None
                } else {
                    Some("submission_response_ambiguous_or_rejected_original_signature_only".into())
                },
            )
        }
        Err(e) => (
            None,
            Vec::new(),
            Some(format!("submission_delivery_unknown: {e:#}")),
        ),
    };
    let n = store.host_time_ns().await?;
    let mut tx = store.pool().begin().await?;
    sqlx::query("INSERT INTO devnet_rehearsal_send_results(work_id,http_status,response,response_sha256,error,received_ns) VALUES($1,$2,$3,$4,$5,$6::text::numeric)").bind(work_id).bind(status).bind(&body).bind(digest(&body)).bind(&error).bind(n.to_string()).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,signature,recorded_ns,evidence) VALUES($1,$2,$3,$4,$5,$6,$7::text::numeric,$8)").bind(digest(format!("setl8-send-outcome:{work_id}:{}",digest(&body)).as_bytes())).bind(account).bind(work_id).bind(if error.is_some(){"unknown"}else{"reported"}).bind(work["message_sha256"].as_str().context("message")?).bind(signature).bind(n.to_string()).bind(json!({"basis":"one_original_packet_submission_attempt","response_sha256":digest(&body),"error":error,"finality":"not_established","resend":false,"replacement":false})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
pub(super) async fn step(store: &Store) -> Result<()> {
    let mut lock = store.pool().begin().await?;
    let owned: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
        .fetch_one(&mut *lock)
        .await?;
    if !owned {
        return Ok(());
    }
    let r=sqlx::query("SELECT s.work_id,s.signature,s.packet,c.account,c.trusted_work_bytes,r.plan_bytes,r.plan_sha256 FROM devnet_rehearsal_signature_reports s JOIN devnet_rehearsal_work_contexts c USING(work_id) JOIN journal_work j USING(work_id) JOIN devnet_rehearsal_runs r ON r.run_id=c.reference->>'run_id' WHERE j.publication_state='prepared' AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_send_attempts a WHERE a.work_id=s.work_id) AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_no_send a WHERE a.work_id=s.work_id) ORDER BY s.work_id LIMIT 1").fetch_optional(store.pool()).await?;
    let Some(r) = r else {
        return Ok(());
    };
    let bytes: Vec<u8> = r.get("plan_bytes");
    ensure!(
        digest(&bytes) == r.get::<String, _>("plan_sha256"),
        "armed plan drift"
    );
    let plan: Value = serde_json::from_slice(&bytes)?;
    if plan["transaction_submission_enabled"] != true {
        return Ok(());
    }
    if let Err(e) = send(store, &r, &plan).await {
        let n = store.host_time_ns().await?;
        sqlx::query("INSERT INTO devnet_rehearsal_no_send(work_id,reason,recorded_ns) VALUES($1,$2,$3::text::numeric) ON CONFLICT DO NOTHING").bind(r.get::<i64,_>("work_id")).bind(format!("original_send_blocked_or_unknown: {e:#}")).bind(n.to_string()).execute(store.pool()).await?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_review_never_grants_submission() {
        assert!(
            grant(&json!({"read_driver_enabled":true,"unsigned_publication_enabled":true}))
                .is_err()
        );
        let mut p = json!({"transaction_submission_enabled":true,"submission_grant_sha256":"a".repeat(64),"submission_policy":{"operator":"solana_public_devnet","max_attempts":"1","encoding":"base64","maxRetries":0,"skipPreflight":false,"preflightCommitment":"finalized"}});
        assert!(grant(&p).is_ok());
        p["submission_policy"]["maxRetries"] = json!(1);
        assert!(grant(&p).is_err());
    }
}
