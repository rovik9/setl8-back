//! One-use durable read slots only. No API lets a browser arm slots or choose endpoints/methods.
use super::*;
use anyhow::{ensure, Context, Result};
use futures_util::StreamExt;
use std::time::Duration;
pub struct Captured {
    pub(super) slot_id: String,
    pub(super) capture_id: String,
    pub(super) operator: String,
    pub(super) method: String,
    pub(super) params: Value,
    pub(super) bytes: Vec<u8>,
    pub(super) received_ns: u64,
}
impl Captured {
    pub(super) fn reference(&self) -> Result<Value> {
        Ok(
            json!({"operator":self.operator,"capture_id":self.capture_id,"method":self.method,"params_sha256":digest(&serde_json::to_vec(&self.params)?),"response_sha256":digest(&self.bytes),"received_unix_ns":self.received_ns.to_string(),"http_status":"200"}),
        )
    }
    pub(super) fn response(&self) -> Result<Value> {
        let v: Value = serde_json::from_slice(&self.bytes)?;
        ensure!(
            v.get("error").is_none()
                && v.get("result").is_some()
                && v["jsonrpc"] == "2.0"
                && v["id"] == self.slot_id,
            "provider RPC error"
        );
        Ok(v["result"].clone())
    }
}
fn endpoint(operator: &str) -> Result<&'static str> {
    match operator {
        "solana_public_devnet" => Ok("https://api.devnet.solana.com/"),
        "onfinality_public_devnet" => Ok("https://solana-devnet.api.onfinality.io/public"),
        _ => anyhow::bail!("fixed named operator required"),
    }
}
fn read_method(method: &str) -> bool {
    matches!(
        method,
        "getGenesisHash"
            | "getMultipleAccounts"
            | "getSignatureStatuses"
            | "getTransaction"
            | "getLatestBlockhash"
            | "isBlockhashValid"
            | "getFeeForMessage"
            | "getBlockHeight"
    )
}
pub(super) fn resolve_params(template: &Value, hint: &Value) -> Result<Value> {
    match template {
        Value::String(s) if s == "$PURCHASE_SIGNATURE" => Ok(json!(hint["signature"]
            .as_str()
            .context("purchase signature hint")?)),
        Value::String(s)
            if s == "$CHOSEN_BLOCKHASH"
                || s == "$COMPILED_MESSAGE_BASE64"
                || s == "$PUBLICATION_SIGNATURE" =>
        {
            let key = if s == "$PUBLICATION_SIGNATURE" {
                "publication_signature"
            } else if s == "$CHOSEN_BLOCKHASH" {
                "chosen_blockhash"
            } else {
                "compiled_message_base64"
            };
            Ok(json!(hint[key]
                .as_str()
                .context("trusted publication binding absent")?))
        }
        Value::String(s) if s.starts_with('$') => anyhow::bail!("unsupported RPC template binding"),
        Value::Array(rows) => Ok(Value::Array(
            rows.iter()
                .map(|v| resolve_params(v, hint))
                .collect::<Result<_>>()?,
        )),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(k.clone(), resolve_params(v, hint)?);
            }
            Ok(Value::Object(out))
        }
        _ => Ok(template.clone()),
    }
}
pub(super) async fn bindings(store: &Store, job: &str, hint: &Value) -> Result<Value> {
    let mut out = hint.clone();
    for r in sqlx::query(
        "SELECT name,value_bytes,value_sha256 FROM devnet_rehearsal_rpc_bindings WHERE job_id=$1",
    )
    .bind(job)
    .fetch_all(store.pool())
    .await?
    {
        let b: Vec<u8> = r.get("value_bytes");
        ensure!(
            digest(&b) == r.get::<String, _>("value_sha256"),
            "publication binding hash"
        );
        let key: String = r.get("name");
        ensure!(out.get(&key).is_none(), "binding/hint collision");
        out[key] = serde_json::from_slice(&b)?;
    }
    Ok(out)
}
pub(super) async fn bind(
    store: &Store,
    job: &str,
    name: &str,
    value: &str,
    source_ref: &str,
) -> Result<()> {
    ensure!(
        [
            "chosen_blockhash",
            "compiled_message_base64",
            "publication_signature"
        ]
        .contains(&name),
        "fixed trusted binding name"
    );
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= 4096, "binding bound");
    sqlx::query("INSERT INTO devnet_rehearsal_rpc_bindings(job_id,name,value_bytes,value_sha256,source_ref) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING").bind(job).bind(name).bind(&bytes).bind(digest(&bytes)).bind(source_ref).execute(store.pool()).await?;
    let old:(Vec<u8>,String)=sqlx::query_as("SELECT value_bytes,source_ref FROM devnet_rehearsal_rpc_bindings WHERE job_id=$1 AND name=$2").bind(job).bind(name).fetch_one(store.pool()).await?;
    ensure!(
        old == (bytes, source_ref.into()),
        "trusted binding conflict"
    );
    Ok(())
}
pub(super) async fn planned(
    store: &Store,
    job: &str,
    plan: &Value,
    slot_id: &str,
) -> Result<Captured> {
    let slots = plan["rpc_slots"].as_array().context("read slot plan")?;
    ensure!(slots.len() <= 128, "finite read budget");
    let s = slots
        .iter()
        .find(|s| s["job_id"] == job && s["slot_id"] == slot_id)
        .context("planned slot absent")?;
    let r = sqlx::query("SELECT run_id,hint FROM devnet_rehearsal_jobs WHERE job_id=$1")
        .bind(job)
        .fetch_one(store.pool())
        .await?;
    let hint = bindings(store, job, &r.get::<Value, _>("hint")).await?;
    let params = resolve_params(&s["params"], &hint)?;
    sqlx::query("INSERT INTO devnet_rehearsal_rpc_slots(slot_id,run_id,job_id,operator,method,params,params_sha256,max_bytes,expires_ns) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9::text::numeric) ON CONFLICT DO NOTHING").bind(slot_id).bind(r.get::<String,_>("run_id")).bind(job).bind(s["operator"].as_str().context("operator")?).bind(s["method"].as_str().context("method")?).bind(&params).bind(digest(&serde_json::to_vec(&params)?)).bind(i32::try_from(s["max_bytes"].as_u64().context("cap")?)?).bind(s["expires_unix_ns"].as_str().context("expiry")?).execute(store.pool()).await?;
    capture(store, job, slot_id).await
}
/// A prior durable capture is reused without a request. A claimed slot with no capture
/// is ambiguous and never reacquired automatically, including after TTL or process restart.
pub(super) async fn capture(store: &Store, job: &str, slot: &str) -> Result<Captured> {
    dev3000::guard(store).await?;
    let mut t = write(store)
        .await
        .map_err(|_| anyhow::anyhow!("read grant unavailable"))?;
    let r=sqlx::query("SELECT s.*,s.claimed_ns::text AS claimed_ns_text,r.plan_bytes,r.plan_sha256,j.hint,r.expires_ns::text AS run_expiry,s.expires_ns::text AS slot_expiry,j.state FROM devnet_rehearsal_rpc_slots s JOIN devnet_rehearsal_runs r USING(run_id) JOIN devnet_rehearsal_jobs j ON j.job_id=s.job_id AND j.run_id=s.run_id WHERE s.slot_id=$1 AND s.job_id=$2 FOR UPDATE OF s").bind(slot).bind(job).fetch_optional(&mut *t).await?.context("no armed one-use read slot")?;
    let operator: String = r.get("operator");
    let method: String = r.get("method");
    let params: Value = r.get("params");
    ensure!(
        read_method(&method)
            && digest(&serde_json::to_vec(&params)?) == r.get::<String, _>("params_sha256"),
        "read-method/params drift"
    );
    let old=sqlx::query("SELECT response,response_sha256,received_ns::text AS received,http_status,error,capture_record_bytes,capture_id FROM devnet_rehearsal_rpc_captures WHERE slot_id=$1").bind(slot).fetch_optional(&mut *t).await?;
    if let Some(old) = old {
        let bytes: Vec<u8> = old.get("response");
        ensure!(
            digest(&old.get::<Vec<u8>, _>("capture_record_bytes"))
                == old.get::<String, _>("capture_id")
                && digest(&bytes) == old.get::<String, _>("response_sha256")
                && old.get::<Option<String>, _>("error").is_none()
                && old.get::<Option<i32>, _>("http_status") == Some(200),
            "recorded failed/incomplete capture requires reconciliation"
        );
        return Ok(Captured {
            slot_id: slot.into(),
            capture_id: old.get("capture_id"),
            operator,
            method,
            params,
            bytes,
            received_ns: old.get::<String, _>("received").parse()?,
        });
    }
    ensure!(
        r.get::<Option<String>, _>("claimed_ns_text").is_none(),
        "claimed capture unavailable; do not retry"
    );
    let n = now(&mut t)
        .await
        .map_err(|_| anyhow::anyhow!("host clock"))?;
    let live = n < r.get::<String, _>("run_expiry").parse::<u64>()?
        && n < r.get::<String, _>("slot_expiry").parse::<u64>()?;
    let plan: Vec<u8> = r.get("plan_bytes");
    ensure!(
        live && digest(&plan) == r.get::<String, _>("plan_sha256"),
        "expired/drifted run read grant"
    );
    let plan: Value = serde_json::from_slice(&plan)?;
    ensure!(
        plan["format"] == "setl8-devnet-armed-run-v1"
            && plan["read_driver_enabled"] == true
            && [
                "queued",
                "observing",
                "waiting_for_finality",
                "waiting_for_finalized_clock",
                "prepared_unsigned"
            ]
            .contains(&r.get::<String, _>("state").as_str()),
        "read driver not armed for this job"
    );
    // The reviewed plan includes the exact fixed slots; SQL possession alone is not a request permission.
    let hint = bindings(store, job, &r.get::<Value, _>("hint")).await?;
    let expected = plan["rpc_slots"]
        .as_array()
        .context("read plan slots")?
        .iter()
        .find(|x| x["slot_id"] == slot && x["job_id"] == job)
        .context("slot absent from immutable reviewed plan")?;
    ensure!(
        expected["max_bytes"].as_i64() == Some(i64::from(r.get::<i32, _>("max_bytes")))
            && expected["expires_unix_ns"] == r.get::<String, _>("slot_expiry")
            && expected["operator"] == operator
            && expected["method"] == method
            && digest(&serde_json::to_vec(&resolve_params(
                &expected["params"],
                &hint
            )?)?)
                == r.get::<String, _>("params_sha256"),
        "slot/run binding mismatch"
    );
    let failed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_rpc_captures c JOIN devnet_rehearsal_rpc_slots s USING(slot_id) WHERE s.run_id=$1 AND c.error IS NOT NULL) OR EXISTS(SELECT 1 FROM devnet_rehearsal_rpc_slots s LEFT JOIN devnet_rehearsal_rpc_captures c USING(slot_id) WHERE s.run_id=$1 AND s.claimed_ns IS NOT NULL AND c.slot_id IS NULL)").bind(r.get::<String,_>("run_id")).fetch_one(&mut *t).await?;
    ensure!(
        !failed,
        "prior denied/incomplete read blocks further run calls"
    );
    let cap = usize::try_from(r.get::<i32, _>("max_bytes"))?;
    let url = endpoint(&operator)?;
    sqlx::query("UPDATE devnet_rehearsal_rpc_slots SET claimed_ns=$2::text::numeric WHERE slot_id=$1 AND claimed_ns IS NULL").bind(slot).bind(n.to_string()).execute(&mut *t).await?;
    t.commit().await?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .build()?;
    let response = client
        .post(url)
        .header("Accept-Encoding", "identity")
        .json(&json!({"jsonrpc":"2.0","id":slot,"method":method,"params":params}))
        .send()
        .await;
    let (http_status, bytes, headers, mut error) = match response {
        Ok(response) => {
            let status = i32::from(response.status().as_u16());
            let headers: Vec<Value> = response
                .headers()
                .iter()
                .map(|(k, v)| json!([k.as_str(), hex::encode(v.as_bytes())]))
                .collect();
            let unsupported = response
                .headers()
                .get("content-encoding")
                .is_some_and(|v| v.as_bytes() != b"identity");
            if serde_json::to_vec(&headers)?.len() > 32768 {
                anyhow::bail!("response header limit; claimed slot remains uncertain");
            }
            let mut b = Vec::new();
            let mut stream = response.bytes_stream();
            let mut error = if unsupported {
                Some("unsupported_content_encoding".to_string())
            } else {
                None
            };
            while let Some(part) = stream.next().await {
                match part {
                    Ok(p) => {
                        if b.len() + p.len() > cap {
                            error = Some("response_limit".to_string());
                            break;
                        }
                        b.extend_from_slice(&p);
                    }
                    Err(_) => {
                        error = Some("incomplete_response".to_string());
                        break;
                    }
                }
            }
            if status != 200 {
                error = Some(format!("http_{status}"));
            }
            (Some(status), b, headers, error)
        }
        Err(_) => (
            None,
            vec![],
            vec![],
            Some("transport_failure_or_unknown".to_string()),
        ),
    };
    if error.is_none() {
        let valid = serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| {
            v["jsonrpc"] == "2.0"
                && v["id"] == slot
                && v.get("error").is_none()
                && v.get("result").is_some()
        });
        if !valid {
            error = Some("rpc_error_or_malformed_response".into());
        }
    }
    let received_ns = store.host_time_ns().await?;
    let capture_record = serde_json::to_vec(
        &json!({"format":"setl8-devnet-rpc-capture-v1","slot_id":slot,"job_id":job,"operator":operator,"endpoint":url,"method":method,"params":params,"params_sha256":digest(&serde_json::to_vec(&params)?),"response_sha256":digest(&bytes),"received_unix_ns":received_ns.to_string(),"http_status":http_status,"headers":headers,"error":error}),
    )?;
    ensure!(capture_record.len() <= 65536, "capture record bound");
    let capture_id = digest(&capture_record);
    let mut capture_tx = store.pool().begin().await?;
    for b in [
        bytes.clone(),
        serde_json::to_vec(&params)?,
        capture_record.clone(),
    ] {
        sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(digest(&b)).bind(b).execute(&mut *capture_tx).await?;
    }
    sqlx::query("INSERT INTO devnet_rehearsal_rpc_captures(slot_id,received_ns,response,response_sha256,http_status,error,capture_record_bytes,capture_id) VALUES($1,$2::text::numeric,$3,$4,$5,$6,$7,$8)").bind(slot).bind(received_ns.to_string()).bind(&bytes).bind(digest(&bytes)).bind(http_status).bind(&error).bind(capture_record).bind(&capture_id).execute(&mut *capture_tx).await?;
    capture_tx.commit().await?;
    ensure!(error.is_none(), "bounded read failed; no automatic retry");
    Ok(Captured {
        slot_id: slot.into(),
        capture_id,
        operator,
        method,
        params,
        bytes,
        received_ns,
    })
}
