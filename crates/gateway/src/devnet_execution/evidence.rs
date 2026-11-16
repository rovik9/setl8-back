//! Exact typed evidence constructors from private authenticated captures; no request inputs.
use super::*;
use anyhow::{ensure, Context, Result};
pub(super) fn raw(record: &Value) -> Result<Value> {
    let bytes = if let Some(s) = record["data_base64"].as_str() {
        verifier::decode_base64(s, 8192)?
    } else {
        hex::decode(record["data_hex"].as_str().context("raw account bytes")?)?
    };
    ensure!(
        bytes.len() <= 8192 && record["executable"] != true,
        "non-executable bounded account"
    );
    for k in ["address", "owner"] {
        let s = record[k].as_str().context("raw identity")?;
        let b = bs58::decode(s).into_vec()?;
        ensure!(
            b.len() == 32 && bs58::encode(b).into_string() == s,
            "canonical public key"
        );
    }
    Ok(
        json!({"address":record["address"],"owner":record["owner"],"executable":false,"data_hex":hex::encode(&bytes),"data_sha256":digest(&bytes)}),
    )
}
pub(super) fn images(result: &Value, capture: &rpc::Captured) -> Result<Vec<Value>> {
    images_ref(result, &capture.reference()?)
}
pub(super) fn images_ref(result: &Value, capture: &Value) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let rows = result["programs"]
        .as_array()
        .context("authenticated program images")?;
    ensure!(rows.len() == 2, "two authenticated program images");
    for r in rows {
        let mut image = serde_json::Map::new();
        for k in [
            "program",
            "program_data",
            "loader",
            "upgrade_slot",
            "upgrade_authority",
            "image_sha256",
            "image_size",
            "program_data_sha256",
        ] {
            ensure!(!r[k].is_null(), "program image field {k}");
            image.insert(k.into(), r[k].clone());
        }
        image.insert("capture".into(), capture.clone());
        out.push(Value::Object(image));
    }
    Ok(out)
}
pub(super) fn snapshot(
    records: [&Value; 2],
    captures: [&rpc::Captured; 2],
    decoded: [&Value; 2],
) -> Result<Value> {
    snapshot_refs(
        records,
        [captures[0].reference()?, captures[1].reference()?],
        [
            captures[0].response()?["context"]["slot"]
                .as_u64()
                .context("slot")?,
            captures[1].response()?["context"]["slot"]
                .as_u64()
                .context("slot")?,
        ],
        decoded,
    )
}
pub(super) fn snapshot_refs(
    records: [&Value; 2],
    captures: [Value; 2],
    slots: [u64; 2],
    decoded: [&Value; 2],
) -> Result<Value> {
    let mut common = serde_json::Map::new();
    for role in [
        "trading",
        "wallet",
        "config",
        "ruleset",
        "registry",
        "vault",
        "trader_state",
        "market",
    ] {
        let a = raw(&records[0][role])?;
        let b = raw(&records[1][role])?;
        ensure!(a == b, "two-operator snapshot record mismatch {role}");
        common.insert(role.into(), a);
    }
    let market = common.remove("market").context("market")?;
    let mut sources = Vec::new();
    let mut slot = u64::MAX;
    let mut clock = u64::MAX;
    for i in 0..2 {
        let c = &captures[i];
        let s = slots[i];
        let time = decoded[i]["authenticated_clock"]["unix_s"]
            .as_str()
            .context("authenticated Clock")?
            .parse::<u64>()?;
        slot = slot.min(s);
        clock = clock.min(time);
        sources.push(json!({"capture":c,"slot":s.to_string(),"clock":raw(&records[i]["clock"])?,"clock_unix_s":time.to_string()}));
    }
    Ok(
        json!({"records":common,"market":market,"sources":sources,"sdk_observed_slot":slot.to_string(),"sdk_chain_time_unix_s":clock.to_string()}),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceRef {
    format: String,
    kind: String,
    sha256: String,
}
async fn resolve(store: &Store, reference: &EvidenceRef) -> Result<Vec<u8>> {
    ensure!(
        reference.format == "setl8-devnet-chain-evidence-ref-v1"
            && reference.sha256.len() == 64
            && reference
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "strict evidence reference"
    );
    let (query,cap)=match reference.kind.as_str(){
        "origin"=>("SELECT b.body FROM devnet_rehearsal_evidence_blobs b JOIN devnet_rehearsal_accounts a ON a.origin_evidence_ref=b.sha256 WHERE b.sha256=$1",65536),
        "response"=>("SELECT response FROM devnet_rehearsal_rpc_captures WHERE response_sha256=$1 AND error IS NULL AND http_status=200 LIMIT 1",6291456),
        "params"=>("SELECT b.body FROM devnet_rehearsal_evidence_blobs b JOIN devnet_rehearsal_rpc_slots s ON s.params_sha256=b.sha256 WHERE b.sha256=$1 LIMIT 1",8192),
        "capture_record"=>("SELECT capture_record_bytes FROM devnet_rehearsal_rpc_captures WHERE capture_id=$1",65536),
        _=>anyhow::bail!("fixed evidence kind required")};
    let mut tx = store.pool().begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *tx)
        .await?;
    let b: Vec<u8> = sqlx::query_scalar(query)
        .bind(&reference.sha256)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        b.len() <= cap && digest(&b) == reference.sha256,
        "original evidence hash/bound"
    );
    tx.commit().await?;
    Ok(b)
}
/// Fixed marked backend store only. Emits verbatim retained bytes, no JSON wrapper or newline.
pub async fn command(store: &Store) -> Result<()> {
    use std::io::{Read, Write};
    dev3000::guard(store).await?;
    let extension: String =
        sqlx::query_scalar("SELECT sha256 FROM devnet_rehearsal_schema WHERE version=1")
            .fetch_one(store.pool())
            .await?;
    ensure!(extension == digest(EXTENSION.as_bytes()), "extension drift");
    let mut b = Vec::new();
    std::io::stdin().take(1025).read_to_end(&mut b)?;
    ensure!(b.len() <= 1024, "evidence reference1KiB bound");
    let reference: EvidenceRef = serde_json::from_slice(&b)?;
    let b = resolve(store, &reference).await?;
    std::io::stdout().write_all(&b)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "owned disposable55460 fixture; fabricated captures, no provider calls"]
    async fn immutable_evidence_and_attempt_guards() {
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
        let row = sqlx::query(
            "SELECT job_id,run_id FROM devnet_rehearsal_jobs ORDER BY created_ns LIMIT 1",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        let job: String = row.get("job_id");
        let run: String = row.get("run_id");
        let params = b"[]";
        let mut body = br#"{"fixture":""#.to_vec();
        body.extend(vec![b'x'; 3 * 1024 * 1024]);
        body.extend(br#""}"#);
        let record = b"{\"fixture\":\"original capture identity\"}";
        for b in [params.as_slice(), body.as_slice(), record.as_slice()] {
            sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(digest(b)).bind(b).execute(store.pool()).await.unwrap();
        }
        sqlx::query("INSERT INTO devnet_rehearsal_rpc_slots(slot_id,run_id,job_id,operator,method,params,params_sha256,max_bytes,expires_ns) VALUES('fixture-evidence',$1,$2,'solana_public_devnet','getGenesisHash','[]'::jsonb,$3,6291456,1)").bind(&run).bind(&job).bind(digest(params)).execute(store.pool()).await.unwrap();
        sqlx::query(
            "UPDATE devnet_rehearsal_rpc_slots SET claimed_ns=1 WHERE slot_id='fixture-evidence'",
        )
        .execute(store.pool())
        .await
        .unwrap();
        assert!(sqlx::query(
            "UPDATE devnet_rehearsal_rpc_slots SET claimed_ns=2 WHERE slot_id='fixture-evidence'"
        )
        .execute(store.pool())
        .await
        .is_err());
        sqlx::query("INSERT INTO devnet_rehearsal_rpc_captures(slot_id,received_ns,response,response_sha256,http_status,capture_record_bytes,capture_id) VALUES('fixture-evidence',2,$1,$2,200,$3,$4)").bind(&body).bind(digest(&body)).bind(record.as_slice()).bind(digest(record)).execute(store.pool()).await.unwrap();
        for (kind, b) in [
            ("params", params.as_slice()),
            ("response", body.as_slice()),
            ("capture_record", record.as_slice()),
        ] {
            assert_eq!(
                resolve(
                    &store,
                    &EvidenceRef {
                        format: "setl8-devnet-chain-evidence-ref-v1".into(),
                        kind: kind.into(),
                        sha256: digest(b)
                    }
                )
                .await
                .unwrap(),
                b
            );
        }
        for (kind, hash) in [
            ("origin", digest(&body)),
            ("response", "f".repeat(64)),
            ("../file", digest(params)),
            ("response", "A".repeat(64)),
        ] {
            assert!(resolve(
                &store,
                &EvidenceRef {
                    format: "setl8-devnet-chain-evidence-ref-v1".into(),
                    kind: kind.into(),
                    sha256: hash
                }
            )
            .await
            .is_err());
        }
        assert!(serde_json::from_value::<EvidenceRef>(json!({"format":"setl8-devnet-chain-evidence-ref-v1","kind":"response","sha256":"f".repeat(64),"path":"/tmp/no"})).is_err());
        let oversized = vec![b'x'; 8193];
        sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2)")
            .bind(digest(&oversized))
            .bind(&oversized)
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO devnet_rehearsal_rpc_slots(slot_id,run_id,job_id,operator,method,params,params_sha256,max_bytes,expires_ns) VALUES('fixture-oversize-params',$1,$2,'solana_public_devnet','getGenesisHash','[]'::jsonb,$3,1,1)").bind(&run).bind(&job).bind(digest(&oversized)).execute(store.pool()).await.unwrap();
        assert!(resolve(
            &store,
            &EvidenceRef {
                format: "setl8-devnet-chain-evidence-ref-v1".into(),
                kind: "params".into(),
                sha256: digest(&oversized)
            }
        )
        .await
        .is_err());
        assert!(sqlx::query(
            "INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2)"
        )
        .bind("0".repeat(64))
        .bind(b"changed".as_slice())
        .execute(store.pool())
        .await
        .is_err());
        sqlx::query("INSERT INTO devnet_rehearsal_source_attempts(job_id,claimed_ns) VALUES($1,1)")
            .bind(&job)
            .execute(store.pool())
            .await
            .unwrap();
        let receipt = b"{\"fixture\":true}";
        assert!(sqlx::query("UPDATE devnet_rehearsal_source_attempts SET receipt_ns=2,receipt_bytes=$2,receipt_sha256=$3 WHERE job_id=$1").bind(&job).bind(receipt.as_slice()).bind("0".repeat(64)).execute(store.pool()).await.is_err());
        sqlx::query("UPDATE devnet_rehearsal_source_attempts SET receipt_ns=2,receipt_bytes=$2,receipt_sha256=$3 WHERE job_id=$1").bind(&job).bind(receipt.as_slice()).bind(digest(receipt)).execute(store.pool()).await.unwrap();
        assert!(sqlx::query(
            "UPDATE devnet_rehearsal_source_attempts SET error='replace' WHERE job_id=$1"
        )
        .bind(&job)
        .execute(store.pool())
        .await
        .is_err());
        assert!(
            sqlx::query("DELETE FROM devnet_rehearsal_source_attempts WHERE job_id=$1")
                .bind(&job)
                .execute(store.pool())
                .await
                .is_err()
        );
        let mut lock = store.pool().begin().await.unwrap();
        let first: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
            .fetch_one(&mut *lock)
            .await
            .unwrap();
        assert!(first);
        let mut other = store.pool().begin().await.unwrap();
        let second: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
            .fetch_one(&mut *other)
            .await
            .unwrap();
        assert!(!second);
        lock.rollback().await.unwrap();
        let third: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7044009)")
            .fetch_one(&mut *other)
            .await
            .unwrap();
        assert!(third);
        other.rollback().await.unwrap();
    }
}
