//! Fixed-local signed-packet reporting and bounded observation. Never signs or broadcasts.
use super::*;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureReport {
    pub(super) format: String,
    pub(super) reference: signing_work::SigningWorkRef,
    pub(super) signature_base58: String,
    pub(super) packet_hex: String,
}
fn verify_packet(message: &[u8], signature: &str, packet: &[u8], public: &[u8; 32]) -> Result<()> {
    let bytes = bs58::decode(signature).into_vec()?;
    ensure!(
        bytes.len() == 64 && bs58::encode(&bytes).into_string() == signature,
        "canonical signature"
    );
    let sig = ed25519_dalek::Signature::from_slice(&bytes)?;
    ed25519_dalek::VerifyingKey::from_bytes(public)?.verify_strict(message, &sig)?;
    let mut expected = vec![1];
    expected.extend(bytes);
    expected.extend(message);
    ensure!(
        packet == expected && packet.len() <= 1232,
        "original exact signed legacy packet"
    );
    Ok(())
}
pub async fn command(store: &Store) -> Result<()> {
    let mut b = Vec::new();
    std::io::stdin().take(8193).read_to_end(&mut b)?;
    ensure!(b.len() <= 8192, "signature report8KiB bound");
    let report: SignatureReport = serde_json::from_slice(&b)?;
    record(store, &report, &b).await?;
    std::io::stdout().write_all(br#"{"state":"signature_recorded","submission":"not_performed","finality":"not_established"}"#)?;
    Ok(())
}
pub(super) async fn record(store: &Store, report: &SignatureReport, bytes: &[u8]) -> Result<()> {
    dev3000::guard(store).await?;
    let extension: String =
        sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
            .fetch_one(store.pool())
            .await?;
    ensure!(
        extension == digest(EXTENSION.as_bytes()),
        "reviewed extension drift"
    );
    ensure!(
        report.format == "setl8-devnet-signature-report-v1",
        "report version"
    );
    let mut t = store.pool().begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7044010)")
        .execute(&mut *t)
        .await?;
    let r=sqlx::query("SELECT c.reference,c.trusted_work_bytes,c.work_id,p.message,p.message_sha256 FROM devnet_rehearsal_work_contexts c JOIN publication_attempts p ON p.attempt_id=c.attempt_id WHERE c.work_evidence_id=$1").bind(&report.reference.work_evidence_id).fetch_one(&mut *t).await?;
    ensure!(
        r.get::<Value, _>("reference") == serde_json::to_value(&report.reference)?,
        "report must reference exact existing prepared work"
    );
    let trusted: Value = serde_json::from_slice(&r.get::<Vec<u8>, _>("trusted_work_bytes"))?;
    let message: Vec<u8> = r.get("message");
    ensure!(
        digest(&message) == report.reference.message_sha256
            && r.get::<String, _>("message_sha256") == report.reference.message_sha256,
        "original message identity"
    );
    ensure!(
        report.packet_hex.len() <= 2464
            && report
                .packet_hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "bounded packet hex"
    );
    let packet = hex::decode(&report.packet_hex)?;
    let public: [u8; 32] = bs58::decode("9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7")
        .into_vec()?
        .try_into()
        .map_err(|_| anyhow::anyhow!("fixed evaluator public key"))?;
    verify_packet(&message, &report.signature_base58, &packet, &public)?;
    let old: Option<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT signature,packet FROM devnet_rehearsal_signature_reports WHERE work_id=$1",
    )
    .bind(r.get::<i64, _>("work_id"))
    .fetch_optional(&mut *t)
    .await?;
    if let Some(old) = old {
        ensure!(
            old == (report.signature_base58.clone(), packet),
            "conflicting signature report requires reconciliation"
        );
        return Ok(());
    }
    let n = now(&mut t).await.map_err(|_| anyhow::anyhow!("clock"))?;
    sqlx::query("INSERT INTO devnet_rehearsal_signature_reports(work_id,work_evidence_id,signature,packet,report_bytes,report_sha256,reported_ns) VALUES($1,$2,$3,$4,$5,$6,$7::text::numeric)").bind(r.get::<i64,_>("work_id")).bind(&report.reference.work_evidence_id).bind(&report.signature_base58).bind(packet).bind(bytes).bind(digest(bytes)).bind(n.to_string()).execute(&mut *t).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,signature,recorded_ns,evidence) VALUES($1,$2,$3,'reported',$4,$5,$6::text::numeric,$7)").bind(digest(bytes)).bind(&report.reference.account).bind(r.get::<i64,_>("work_id")).bind(&report.reference.message_sha256).bind(&report.signature_base58).bind(n.to_string()).bind(json!({"basis":"local_exact_signed_packet_report","report_sha256":digest(bytes),"submission":"not_performed","finality":"not_established","original_context_expires_unix_ns":trusted["context_expires_unix_ns"]})).execute(&mut *t).await?;
    // Late reports remain evidence even after a fence/run expiry. They never authorize a
    // replacement or pretend to prove delivery; a possibly signed original cannot be erased.
    t.commit().await?;
    Ok(())
}
fn dec(v: &Value) -> Result<u64> {
    let s = v.as_str().context("decimal")?;
    ensure!(
        !s.is_empty() && (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit()),
        "exact decimal"
    );
    Ok(s.parse()?)
}
async fn observe(store: &Store, r: &sqlx::postgres::PgRow) -> Result<()> {
    let job: String = r.get("job_id");
    let key: String = r.get("account");
    let plan_bytes: Vec<u8> = r.get("plan_bytes");
    ensure!(
        digest(&plan_bytes) == r.get::<String, _>("plan_sha256"),
        "run plan drift"
    );
    let plan: Value = serde_json::from_slice(&plan_bytes)?;
    ensure!(
        plan["finality_observation_enabled"] == true && plan["read_driver_enabled"] == true,
        "finality read driver not armed"
    );
    let trusted: Value = serde_json::from_slice(&r.get::<Vec<u8>, _>("trusted_work_bytes"))?;
    let stage = trusted["stage"].as_str().context("original stage")?;
    let signature: String = r.get("signature");
    let packet: Vec<u8> = r.get("packet");
    let rounds = plan["publication_finality_rounds"][stage]
        .as_array()
        .context("explicit finality read budget")?;
    let index: i64 =
        sqlx::query_scalar("SELECT count(*) FROM devnet_rehearsal_finality_rounds WHERE job_id=$1")
            .bind(&job)
            .fetch_one(store.pool())
            .await?;
    let index = usize::try_from(index)?;
    ensure!(
        !rounds.is_empty() && rounds.len() <= 3 && index < rounds.len(),
        "finality read budget exhausted; original signature requires reconciliation"
    );
    let round = &rounds[index];
    let delay = dec(&round["not_before_elapsed_ns"])?;
    ensure!(
        delay <= 120_000_000_000,
        "finite finality observation schedule"
    );
    let reported = r.get::<String, _>("reported_ns_text").parse::<u64>()?;
    if store.host_time_ns().await?
        < reported
            .checked_add(delay)
            .context("finality schedule overflow")?
    {
        return Ok(());
    }

    rpc::bind(
        store,
        &job,
        "publication_signature",
        &signature,
        &r.get::<String, _>("report_sha256"),
    )
    .await?;
    let mut sources = Vec::new();
    let mut refs = Vec::new();
    let mut pending = false;
    for operator in ["solana_public_devnet", "onfinality_public_devnet"] {
        let ids = &round["receipt_slots"][operator];
        let tx = rpc::planned(
            store,
            &job,
            &plan,
            ids["transaction"]
                .as_str()
                .context("finality transaction slot")?,
        )
        .await?;
        let status = rpc::planned(
            store,
            &job,
            &plan,
            ids["status"].as_str().context("finality status slot")?,
        )
        .await?;
        ensure!(
            tx.operator == operator
                && tx.method == "getTransaction"
                && tx.params
                    == json!([signature,{"commitment":"finalized","encoding":"json","maxSupportedTransactionVersion":0}])
                && status.operator == operator
                && status.method == "getSignatureStatuses"
                && status.params == json!([[signature],{"searchTransactionHistory":true}]),
            "exact finalized transaction/status scope"
        );
        let transaction = tx.response()?;
        let status_value = status.response()?;
        let s = status_value["value"].as_array().context("one status")?;
        ensure!(s.len() == 1, "one status");
        if !s[0].is_null() {
            ensure!(
                s[0].get("err") == Some(&Value::Null),
                "reported transaction failed; preserve/reconcile"
            );
        }
        pending |=
            transaction.is_null() || s[0].is_null() || s[0]["confirmationStatus"] != "finalized";
        refs.push(json!({"transaction":tx.reference()?,"status":status.reference()?}));
        sources.push(json!({"operator":operator,"transaction":transaction,"status":status_value}));
    }
    if pending {
        let bytes = serde_json::to_vec(
            &json!({"format":"setl8-devnet-finality-wait-v1","job_id":job,"round":index,"signature":signature,"sources":refs,"state":"waiting_for_finality","absence_not_established":true}),
        )?;
        let n = store.host_time_ns().await?;
        sqlx::query("INSERT INTO devnet_rehearsal_finality_rounds(job_id,round,evidence_bytes,evidence_sha256,received_ns) VALUES($1,$2,$3,$4,$5::text::numeric)").bind(job).bind(i32::try_from(index)?).bind(&bytes).bind(digest(&bytes)).bind(n.to_string()).execute(store.pool()).await?;
        return Ok(());
    }
    let checked=adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"verify_post_journal_receipt","message_hex":trusted["message_hex"],"packet_hex":hex::encode(&packet),"signature":signature,"sources":sources})).await?;
    ensure!(
        checked["state"] == "finalized_transaction_observed",
        "verified transaction required"
    );
    let tx_slot = dec(&checked["slot"])?;
    let maxfee = dec(&trusted["prepared_compile_context"]["fees"]["maximum_fee_lamports"])?;
    for source in &sources {
        ensure!(
            source["transaction"]["meta"]["fee"]
                .as_u64()
                .is_some_and(|n| n <= maxfee),
            "actual finalized fee exceeds recorded bound"
        );
    }
    let (mut a, pa, _, sa) = stage::one(
        store,
        &job,
        &round["snapshot_slots"],
        "solana_public_devnet",
        &plan,
        true,
    )
    .await?;
    let (mut b, pb, _, sb) = stage::one(
        store,
        &job,
        &round["snapshot_slots"],
        "onfinality_public_devnet",
        &plan,
        true,
    )
    .await?;
    for records in [&mut a, &mut b] {
        records
            .as_object_mut()
            .context("records")?
            .remove("evaluator");
    }
    ensure!(
        dec(&sa)? >= tx_slot && dec(&sb)? >= tx_slot,
        "finalized state predates transaction"
    );
    let config = store.config(&key).await?;
    let mut decodes = Vec::new();
    for (records, slot) in [(&a, &sa), (&b, &sb)] {
        decodes.push(adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"read_origin","trader":bs58::encode(config.params.trader).into_string(),"challenge_id":config.params.challenge_id.to_string(),"size_micro":config.params.size_micro.to_string(),"records":records,"observed_slot":slot})).await?);
    }
    let payload: Value = r.get("payload");
    let journal: setl8_common::JournalWork = serde_json::from_value(payload)?;
    for decoded in &decodes {
        ensure!(
            decoded["chain"]["account"] == key
                && decoded["configuration_sha256"] == trusted["configuration_sha256"]
                && serde_json::from_value::<AccountConfig>(decoded["account_config"].clone())?
                    == config
                && decoded["chain"]["phase"] == "1"
                && decoded["chain"]["status"] == "0"
                && decoded["chain"]["held"] == "0"
                && decoded["chain"]["pass_pending"] == "0"
                && decoded["account_snapshot"] == journal.account_after,
            "finalized account/configuration/lifecycle barrier or canonical effect mismatch"
        );
    }
    let snapshot = evidence::snapshot_refs(
        [&a, &b],
        [pa["captures"][2].clone(), pb["captures"][2].clone()],
        [dec(&sa)?, dec(&sb)?],
        [&decodes[0], &decodes[1]],
    )?;
    let mut images = evidence::images_ref(&pa["images"], &pa["captures"][1])?;
    images.extend(evidence::images_ref(&pb["images"], &pb["captures"][1])?);
    let bytes = serde_json::to_vec(
        &json!({"format":"setl8-devnet-finalized-publication-observation-v1","job_id":job,"work_id":r.get::<i64,_>("work_id").to_string(),"original_work_evidence_id":trusted["work_evidence_id"],"signature":signature,"packet_sha256":digest(&packet),"checked_transaction":checked,"receipt_sources":refs,"snapshot":snapshot,"program_images":images,"finality_basis":"two_named_operator_finalized_rpc_reports_and_exact_decoded_effects","metadata_cryptographic_proof":false,"operator_infrastructure_independence":"not_established","lifecycle_application":"not_performed"}),
    )?;
    ensure!(bytes.len() <= 65536, "finalized evidence bound");
    let sha = digest(&bytes);
    let n = store.host_time_ns().await?;
    let mut t = store.pool().begin().await?;
    sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(&sha).bind(&bytes).execute(&mut *t).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_finalized_heads(account,seq,journal_hash,slot,evidence_ref) VALUES($1,$2::text::numeric,$3,$4::text::numeric,$5)").bind(&key).bind(journal.seq.to_string()).bind(&journal.journal_hash).bind(tx_slot.to_string()).bind(&sha).execute(&mut *t).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,signature,recorded_ns,evidence) VALUES($1,$2,$3,'finalized',$4,$5,$6::text::numeric,$7)").bind(&sha).bind(&key).bind(r.get::<i64,_>("work_id")).bind(trusted["message_sha256"].as_str().context("message")?).bind(&signature).bind(n.to_string()).bind(json!({"evidence_sha256":sha,"submission":"see_immutable_send_attempts"})).execute(&mut *t).await?;
    sqlx::query("UPDATE journal_work SET publication_state='finalized' WHERE work_id=$1 AND publication_state='prepared'").bind(r.get::<i64,_>("work_id")).execute(&mut *t).await?;
    sqlx::query("UPDATE accounts SET lease_until=NULL,lease_holder=NULL WHERE account=$1 AND lease_holder=$2 AND lease_epoch=$3").bind(&key).bind(trusted["holder"].as_str().context("original holder")?).bind(i64::try_from(dec(&trusted["lease_epoch"])?)?).execute(&mut *t).await?;
    t.commit().await?;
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
    let r=sqlx::query("SELECT s.*,s.reported_ns::text AS reported_ns_text,c.trusted_work_bytes,j.payload,r.plan_bytes,r.plan_sha256,p.job_id,c.account FROM devnet_rehearsal_signature_reports s JOIN devnet_rehearsal_work_contexts c USING(work_id) JOIN journal_work j USING(work_id) JOIN devnet_rehearsal_jobs p ON p.run_id=c.reference->>'run_id' AND p.kind='post_journal' AND p.hint->>'stage'=c.reference->>'stage' JOIN devnet_rehearsal_runs r ON r.run_id=p.run_id WHERE j.publication_state='prepared' AND p.state='prepared_unsigned' ORDER BY s.reported_ns LIMIT 1").fetch_optional(store.pool()).await?;
    let Some(r) = r else {
        return Ok(());
    };
    if let Err(error) = observe(store, &r).await {
        let n = store.host_time_ns().await?;
        let key: String = r.get("account");
        let why = format!("finality_reconciliation_required: {error:#}");
        let mut t = store.pool().begin().await?;
        sqlx::query(
            "UPDATE devnet_rehearsal_jobs SET state='unknown',blocked_reason=$2 WHERE job_id=$1",
        )
        .bind(r.get::<String, _>("job_id"))
        .bind(&why)
        .execute(&mut *t)
        .await?;
        let id = digest(
            format!(
                "setl8-finality-unknown:{}:{why}",
                r.get::<i64, _>("work_id")
            )
            .as_bytes(),
        );
        sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,signature,recorded_ns,evidence) SELECT $1,$2,$3,'unknown',c.reference->>'message_sha256',$4,$5::text::numeric,$6 FROM devnet_rehearsal_work_contexts c WHERE c.work_id=$3").bind(id).bind(key).bind(r.get::<i64,_>("work_id")).bind(r.get::<String,_>("signature")).bind(n.to_string()).bind(json!({"reason":why,"automatic_retry":false,"absence_not_established":true})).execute(&mut *t).await?;
        t.commit().await?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rand_core::OsRng;
    #[test]
    fn signed_packet_is_exact_and_does_not_prove_delivery() {
        let key = SigningKey::generate(&mut OsRng);
        let message = b"fixture original message";
        let sig = key.sign(message).to_bytes();
        let signature = bs58::encode(sig).into_string();
        let mut packet = vec![1];
        packet.extend(sig);
        packet.extend(message);
        assert!(verify_packet(
            message,
            &signature,
            &packet,
            &key.verifying_key().to_bytes()
        )
        .is_ok());
        assert!(verify_packet(
            b"changed",
            &signature,
            &packet,
            &key.verifying_key().to_bytes()
        )
        .is_err());
        packet[0] = 2;
        assert!(verify_packet(
            message,
            &signature,
            &packet,
            &key.verifying_key().to_bytes()
        )
        .is_err());
    }
}
