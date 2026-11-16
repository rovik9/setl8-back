//! Read-only fixed-local resolver. A snapshot, not a lock held across signer network calls.
use super::*;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SigningWorkRef {
    pub format: String,
    pub run_id: String,
    pub stage: String,
    pub account: String,
    pub work_id: String,
    pub attempt_id: String,
    pub holder: String,
    pub lease_epoch: String,
    pub message_sha256: String,
    pub work_evidence_id: String,
    pub work_evidence_sha256: String,
}
fn hex_bytes(value: &Value, key: &str, max: usize) -> Result<Vec<u8>> {
    let s = value[key]
        .as_str()
        .with_context(|| format!("missing {key}"))?;
    ensure!(
        s.len() <= max * 2
            && s.len() % 2 == 0
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "invalid bounded lowercase hex {key}"
    );
    Ok(hex::decode(s)?)
}
fn sha(value: &Value, key: &str) -> Result<String> {
    let b = hex_bytes(value, key, 32)?;
    ensure!(b.len() == 32, "expected sha256 {key}");
    Ok(hex::encode(b))
}
fn ns(value: &Value, key: &str) -> Result<u64> {
    let s = value[key]
        .as_str()
        .with_context(|| format!("missing {key}"))?;
    ensure!(
        !s.is_empty()
            && (s == "0" || !s.starts_with('0'))
            && s.len() <= 20
            && s.bytes().all(|b| b.is_ascii_digit()),
        "exact decimal {key}"
    );
    Ok(s.parse()?)
}
fn checked_blob(v: &Value, bytes: &str, hash: &str, max: usize) -> Result<Vec<u8>> {
    let b = hex_bytes(v, bytes, max)?;
    ensure!(digest(&b) == sha(v, hash)?, "{hash} mismatch");
    Ok(b)
}
pub fn fence_id(
    account: &[u8],
    work: u64,
    attempt: u64,
    epoch: u64,
    holder: &str,
    message_sha: &[u8],
) -> Result<String> {
    ensure!(
        account.len() == 32 && message_sha.len() == 32 && holder.len() <= 200,
        "fence dimensions"
    );
    let mut b = b"setl8-devnet-fence-v1\0".to_vec();
    b.extend(account);
    for n in [work, attempt, epoch] {
        b.extend(n.to_le_bytes());
    }
    b.extend(u32::try_from(holder.len())?.to_le_bytes());
    b.extend(holder.as_bytes());
    b.extend(message_sha);
    Ok(digest(&b))
}
/// Every call freshly checks the live lease/prepared fence in the fixed marked store.
/// No authority, reservation, lease renewal or record creation is performed here.
pub async fn resolve(store: &Store, reference: &SigningWorkRef) -> Result<Value> {
    dev3000::guard(store).await?;
    ensure!(
        installed(store)
            .await
            .map_err(|_| anyhow::anyhow!("extension unavailable"))?,
        "extension unavailable"
    );
    let ext: String =
        sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
            .fetch_one(store.pool())
            .await?;
    ensure!(ext == digest(EXTENSION.as_bytes()), "extension drift");
    ensure!(
        reference.format == "setl8-devnet-signing-work-ref-v1"
            && ["Market", "Close"].contains(&reference.stage.as_str()),
        "unsupported reference"
    );
    let rv = serde_json::to_value(reference)?;
    for k in [
        "run_id",
        "account",
        "message_sha256",
        "work_evidence_id",
        "work_evidence_sha256",
    ] {
        sha(&rv, k)?;
    }
    ensure!(
        reference.holder.len() <= 200 && !reference.holder.is_empty(),
        "holder bound"
    );
    let work = i64::try_from(ns(&rv, "work_id")?)?;
    let attempt = i64::try_from(ns(&rv, "attempt_id")?)?;
    let epoch = i64::try_from(ns(&rv, "lease_epoch")?)?;
    let mut tx = store.pool().begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *tx)
        .await?;
    let r=sqlx::query("SELECT c.reference,c.trusted_work_bytes,c.work_evidence_bytes,c.work_payload_bytes,c.work_evidence_sha256,r.origin_evidence_ref,r.configuration_sha256,r.wallet,r.account_address,a.lease_holder,a.lease_epoch,floor(extract(epoch FROM a.lease_until)*1000000000)::numeric::text AS lease_ns,COALESCE(a.lease_until>clock_timestamp(),false) AS live,p.message,p.message_sha256,p.context,j.payload,j.publication_state,j.input_seq,pr.result FROM devnet_rehearsal_work_contexts c JOIN devnet_rehearsal_accounts r USING(account) JOIN accounts a USING(account) JOIN journal_work j ON j.work_id=c.work_id AND j.account=c.account JOIN publication_attempts p ON p.attempt_id=c.attempt_id AND p.work_id=c.work_id JOIN processing_results pr ON pr.account=j.account AND pr.input_seq=j.input_seq WHERE c.work_evidence_id=$1 AND c.account=$2 AND c.work_id=$3 AND c.attempt_id=$4 AND p.lease_epoch=$5")
 .bind(&reference.work_evidence_id).bind(&reference.account).bind(work).bind(attempt).bind(epoch).fetch_optional(&mut *tx).await?.context("trusted prepared work unavailable; reviewed producer has not installed this work")?;
    ensure!(
        r.get::<Value, _>("reference") == rv,
        "persisted reference mismatch"
    );
    let bytes: Vec<u8> = r.get("trusted_work_bytes");
    ensure!(bytes.len() <= 65_536, "work bound");
    let v: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        v["format"] == "setl8-devnet-signing-work-v1",
        "work version"
    );
    // Strict exact wire; additions require another review rather than caller-supplied defaults.
    let keys = [
        "format",
        "run_id",
        "stage",
        "run_created_unix_ns",
        "run_expires_unix_ns",
        "backend_instance",
        "account",
        "account_address",
        "trader",
        "work_id",
        "attempt_id",
        "holder",
        "lease_epoch",
        "fence_id",
        "lease_valid_until_unix_ns",
        "context_expires_unix_ns",
        "message_hex",
        "message_sha256",
        "canonical_batch_hex",
        "canonical_batch_sha256",
        "start_seq",
        "start_journal_hash",
        "end_seq",
        "end_journal_hash",
        "work_payload_sha256",
        "work_evidence_id",
        "work_evidence_sha256",
        "runtime_fingerprint",
        "wallet_signing_message_hex",
        "wallet_signature_hex",
        "wallet_intent_sha256",
        "ordered_input_json_utf8_hex",
        "ordered_input_sha256",
        "verifier_evidence_sha256",
        "canonical_state_json_utf8_hex",
        "canonical_state_sha256",
        "account_state_bytes_hex",
        "account_state_sha256",
        "compute_units",
        "provenance",
        "source_proof_refs",
        "genuine_origin_ref",
        "genuine_origin_evidence",
        "configuration_sha256",
        "origin_sha256",
        "source_profile_sha256",
        "database_marker_sha256",
        "source_policy_sha256",
        "prepared_compile_context",
        "chain_profile",
        "action",
        "publication_state",
    ];
    let obj = v.as_object().context("trusted work object")?;
    ensure!(
        obj.len() == keys.len() && obj.keys().all(|k| keys.contains(&k.as_str())),
        "work wire fields differ"
    );
    for k in [
        "account",
        "message_sha256",
        "canonical_batch_sha256",
        "start_journal_hash",
        "end_journal_hash",
        "work_payload_sha256",
        "work_evidence_id",
        "work_evidence_sha256",
        "runtime_fingerprint",
        "wallet_intent_sha256",
        "ordered_input_sha256",
        "verifier_evidence_sha256",
        "canonical_state_sha256",
        "account_state_sha256",
        "genuine_origin_ref",
        "configuration_sha256",
        "origin_sha256",
        "source_profile_sha256",
        "database_marker_sha256",
        "source_policy_sha256",
        "fence_id",
    ] {
        sha(&v, k)?;
    }
    ensure!(
        v["backend_instance"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 200),
        "backend instance bound"
    );
    let chain = &v["chain_profile"];
    ensure!(
        chain["genesis_hash"] == "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG"
            && chain["lev_program"] == "HmkvQfgCMnihGzdZE1FTKVacZN76JS9bfEu2QBJBAdvY"
            && chain["vault_program"] == "qmeDsSeK7eFSU8aNoqLFJxZstoMA3EgMrcsuMFjsF2Z"
            && chain["configured_evaluator"] == "9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7",
        "fixed actual devnet chain profile mismatch"
    );
    ensure!(
        chain["sdk_artifact_sha256"] == adapter::SOURCE
            && chain["descriptor_sha256"] == adapter::DESCRIPTOR
            && chain["review_sha256"] == adapter::REVIEW
            && chain["sdk_profile"] == adapter::PROFILE
            && chain["approved_npm_artifact_sha256"]
                == "ac7067ccd66c3462456c7daaf6e357c81ef086dec9ad761fd6a564d00bec62db",
        "exact source/npm/descriptor/review mapping"
    );
    sha(chain, "sdk_artifact_sha256")?;
    sha(chain, "review_sha256")?;
    let observed = ns(&v["provenance"], "observed_unix_ns")?;
    ensure!(
        observed <= ns(&v, "context_expires_unix_ns")?,
        "provenance timestamp outside context"
    );
    for k in [
        "run_id",
        "stage",
        "account",
        "work_id",
        "attempt_id",
        "holder",
        "lease_epoch",
        "message_sha256",
        "work_evidence_id",
        "work_evidence_sha256",
    ] {
        ensure!(v[k] == rv[k], "work/reference mismatch {k}");
    }
    let n = now(&mut tx).await.map_err(|_| anyhow::anyhow!("clock"))?;
    ensure!(
        r.get::<bool, _>("live")
            && r.get::<Option<String>, _>("lease_holder").as_deref() == Some(&reference.holder)
            && r.get::<i64, _>("lease_epoch") == epoch,
        "live fence mismatch"
    );
    ensure!(
        v["lease_valid_until_unix_ns"]
            == r.get::<Option<String>, _>("lease_ns")
                .map(Value::String)
                .unwrap_or(Value::Null),
        "lease deadline mismatch"
    );
    ensure!(
        ns(&v, "run_created_unix_ns")? <= n
            && n < ns(&v, "run_expires_unix_ns")?
            && n < ns(&v, "context_expires_unix_ns")?
            && n < ns(&v, "lease_valid_until_unix_ns")?,
        "expired run/context/lease"
    );
    ensure!(
        v["action"] == "post_journal"
            && v["publication_state"] == "prepared"
            && r.get::<String, _>("publication_state") == "prepared",
        "work not prepared"
    );
    let unresolved:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM (SELECT DISTINCT ON(work_id) state FROM devnet_rehearsal_publication_attempts WHERE account=$1 ORDER BY work_id,recorded_ns DESC,id DESC) s WHERE state IN ('unknown','blocked','reported'))").bind(&reference.account).fetch_one(&mut *tx).await?;
    ensure!(
        !unresolved,
        "unknown/reported publication requires reconciliation"
    );
    let account = hex_bytes(&v, "account", 32)?;
    ensure!(
        account.len() == 32
            && bs58::decode(v["account_address"].as_str().context("address")?).into_vec()?
                == account
            && v["account_address"] == r.get::<String, _>("account_address"),
        "actual account bytes/address mismatch"
    );
    let config = store.config(&reference.account).await?;
    ensure!(
        config.params.account.as_slice() == account
            && hex::encode(config.params.trader) == r.get::<String, _>("wallet")
            && bs58::decode(v["trader"].as_str().context("trader")?).into_vec()?
                == config.params.trader,
        "actual trader mismatch"
    );
    ensure!(
        v["configuration_sha256"] == r.get::<String, _>("configuration_sha256")
            && v["genuine_origin_ref"] == r.get::<String, _>("origin_evidence_ref")
            && v["origin_sha256"] == v["genuine_origin_ref"],
        "origin/config mismatch"
    );
    ensure!(
        v["database_marker_sha256"] == digest(dev3000::PROFILE.as_bytes()),
        "database marker fingerprint"
    );
    ensure!(
        v["runtime_fingerprint"]
            == digest(include_bytes!("../../../../interfaces/runtime-pin.json")),
        "runtime fingerprint mismatch"
    );
    let message = checked_blob(&v, "message_hex", "message_sha256", 1232)?;
    ensure!(
        message == r.get::<Vec<u8>, _>("message")
            && v["message_sha256"] == r.get::<String, _>("message_sha256")
            && v["prepared_compile_context"] == r.get::<Value, _>("context"),
        "persisted exact compile context mismatch"
    );
    ensure!(
        v["fence_id"]
            == fence_id(
                &account,
                work.try_into()?,
                attempt.try_into()?,
                epoch.try_into()?,
                &reference.holder,
                &hex::decode(&reference.message_sha256)?
            )?,
        "fence identity mismatch"
    );
    let evidence: Vec<u8> = r.get("work_evidence_bytes");
    ensure!(
        digest(&evidence) == reference.work_evidence_sha256
            && r.get::<String, _>("work_evidence_sha256") == reference.work_evidence_sha256,
        "work evidence bytes mismatch"
    );
    let payload: Vec<u8> = r.get("work_payload_bytes");
    ensure!(
        digest(&payload) == sha(&v, "work_payload_sha256")?
            && serde_json::from_slice::<Value>(&payload)? == r.get::<Value, _>("payload"),
        "immutable work payload mismatch"
    );
    let journal: setl8_common::JournalWork = serde_json::from_slice(&payload)?;
    let raw = checked_blob(&v, "canonical_batch_hex", "canonical_batch_sha256", 1232)?;
    ensure!(
        raw == hex::decode(&journal.encoded_hex)?,
        "canonical batch bytes mismatch"
    );
    let batch = setl8_sdk::journal::JournalBatch::decode(&raw)
        .map_err(|e| anyhow::anyhow!("canonical batch decode: {e:?}"))?;
    let (head, seq) = setl8_sdk::journal::apply_batch(
        &setl8_sdk::journal::NativeSha256,
        &batch.prev_hash,
        batch.first_seq,
        &batch,
    )
    .map_err(|e| anyhow::anyhow!("canonical batch chain: {e:?}"))?;
    ensure!(
        ns(&v, "start_seq")?
            == batch
                .first_seq
                .checked_sub(1)
                .context("zero first journal sequence")?
            && v["start_journal_hash"] == hex::encode(batch.prev_hash)
            && ns(&v, "end_seq")? == seq
            && v["end_journal_hash"] == hex::encode(head)
            && journal.seq == seq
            && journal.journal_hash == hex::encode(head),
        "canonical seq/head mismatch"
    );
    ensure!(
        ns(&v, "compute_units")? == journal.cu_limit && journal.cu_limit <= 1_400_000,
        "compute unit mismatch"
    );
    let state = checked_blob(
        &v,
        "canonical_state_json_utf8_hex",
        "canonical_state_sha256",
        16_384,
    )?;
    ensure!(
        serde_json::from_slice::<Value>(&state)? == r.get::<Value, _>("result")["view"],
        "persisted canonical view mismatch"
    );
    checked_blob(&v, "account_state_bytes_hex", "account_state_sha256", 8192)?;
    let original = checked_blob(
        &v,
        "ordered_input_json_utf8_hex",
        "ordered_input_sha256",
        4096,
    )?;
    let input: Input = serde_json::from_slice(&original)?;
    let intent = match input {
        Input::Intent { intent } => intent,
        _ => anyhow::bail!("wallet input required"),
    };
    setl8_evaluator_service::verify_intent(&config, &intent)?;
    let persisted=sqlx::query("SELECT o.input,o.input_sha256 FROM devnet_rehearsal_intents i JOIN ordered_inputs o ON o.account=i.account AND o.input_seq=i.input_seq WHERE i.account=$1 AND i.nonce=$2 AND i.kind=$3 AND i.input_seq<=$4").bind(&reference.account).bind(i64::from(intent.nonce)).bind(if reference.stage=="Market"{"market"}else{"whole_close"}).bind(r.get::<i64,_>("input_seq")).fetch_one(&mut *tx).await?;
    ensure!(
        serde_json::from_slice::<Value>(&original)? == persisted.get::<Value, _>("input")
            && v["ordered_input_sha256"] == persisted.get::<String, _>("input_sha256"),
        "ordered input identity mismatch"
    );
    let signing = setl8_sdk::signing_message(&config.params.account, intent.nonce, &intent.order)?;
    ensure!(
        hex_bytes(&v, "wallet_signing_message_hex", 93)? == signing
            && hex_bytes(&v, "wallet_signature_hex", 64)? == intent.signature,
        "wallet signature bytes mismatch"
    );
    let mut signed = signing.to_vec();
    signed.extend(intent.signature);
    ensure!(
        v["wallet_intent_sha256"] == digest(&signed),
        "wallet signed payload hash mismatch"
    );
    ensure!(
        v["provenance"]["operator"] == "backend"
            && v["provenance"]["evidence_sha256"] == reference.work_evidence_sha256
            && v["source_proof_refs"]
                .as_array()
                .is_some_and(|a| !a.is_empty()),
        "trusted provenance unavailable"
    );
    // Fresh clock/fence test at output. Consumers must repeat this resolver after async RPC.
    let live:bool=sqlx::query_scalar("SELECT lease_holder=$2 AND lease_epoch=$3 AND lease_until>clock_timestamp() AND floor(extract(epoch FROM clock_timestamp())*1000000000)<$4::text::numeric FROM accounts WHERE account=$1").bind(&reference.account).bind(&reference.holder).bind(epoch).bind(ns(&v,"context_expires_unix_ns")?.min(ns(&v,"run_expires_unix_ns")?).to_string()).fetch_one(&mut *tx).await?;
    ensure!(live, "fence expired during resolution");
    tx.commit().await?;
    Ok(v)
}
pub async fn command(store: &Store) -> Result<()> {
    let mut b = Vec::new();
    std::io::stdin().take(8193).read_to_end(&mut b)?;
    ensure!(b.len() <= 8192, "resolver input exceeds8KiB");
    let reference: SigningWorkRef = serde_json::from_slice(&b)?;
    let v = resolve(store, &reference).await?;
    let b = serde_json::to_vec(&v)?;
    ensure!(b.len() <= 65_536, "resolver output exceeds64KiB");
    std::io::stdout().write_all(&b)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_reference_and_exact_fence_dimensions() {
        let v = json!({"format":"setl8-devnet-signing-work-ref-v1","run_id":"00".repeat(32),"stage":"Market","account":"11".repeat(32),"work_id":"1","attempt_id":"2","holder":"worker-a","lease_epoch":"3","message_sha256":"22".repeat(32),"work_evidence_id":"33".repeat(32),"work_evidence_sha256":"44".repeat(32)});
        assert!(serde_json::from_value::<SigningWorkRef>(v.clone()).is_ok());
        let mut bad = v;
        bad["database_uri"] = json!("not-accepted");
        assert!(serde_json::from_value::<SigningWorkRef>(bad).is_err());
        let a = fence_id(&[1; 32], 1, 2, 3, "worker-a", &[2; 32]).unwrap();
        assert_ne!(
            a,
            fence_id(&[1; 32], 1, 2, 4, "worker-a", &[2; 32]).unwrap()
        );
        assert_ne!(
            a,
            fence_id(&[1; 32], 1, 2, 3, "worker-b", &[2; 32]).unwrap()
        );
        assert!(fence_id(&[1; 31], 1, 2, 3, "worker-a", &[2; 32]).is_err());
    }
    #[test]
    fn exact_blob_hash_and_decimal_bounds() {
        let raw = b"{\"price\":\"9007199254740993\"}";
        let v = json!({"raw":hex::encode(raw),"sha":digest(raw),"now":"1793640000000000001"});
        assert_eq!(checked_blob(&v, "raw", "sha", 64).unwrap(), raw);
        assert_eq!(ns(&v, "now").unwrap(), 1_793_640_000_000_000_001);
        assert!(checked_blob(&v, "raw", "sha", 4).is_err());
        for value in [
            json!(1),
            json!("01"),
            json!("18446744073709551616"),
            json!("1e6"),
        ] {
            let mut bad = v.clone();
            bad["now"] = value;
            assert!(ns(&bad, "now").is_err());
        }
    }
}
