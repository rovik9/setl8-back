//! Fixed reviewed signer CLI transport. All authority flags default OFF. A release
//! claim is durable before spawn; neither lost output nor a restart re-enters release.
use super::*;
use anyhow::{ensure, Context, Result};
use std::{path::PathBuf, process::Stdio};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const SIGN: &str = "/Users/rovik/Documents/setl8-sign";
const NODE: &str = "/Users/rovik/.hermes/node/bin/node";
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("root")
}
fn read(path: &std::path::Path, cap: u64) -> Result<Vec<u8>> {
    let m = std::fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && !m.file_type().is_symlink() && m.len() <= cap,
        "regular public transport file"
    );
    Ok(std::fs::read(path)?)
}
fn executable(plan: &Value) -> Result<(String, String)> {
    let b = read(
        &root().join(".local/devnet-bridge/signer-transport-build.json"),
        65536,
    )?;
    ensure!(
        digest(&b) == plan["signer_transport_build_sha256"],
        "signer transport not bound to reviewed armed plan"
    );
    let record: Value = serde_json::from_slice(&b)?;
    let entry = format!("{SIGN}/p30-actions/bridge/cli.mjs");
    ensure!(
        record["format"] == "setl8-devnet-signer-transport-build-v1"
            && record["signer_root"] == SIGN
            && record["entrypoint"] == entry
            && record["node"] == NODE,
        "fixed signer transport identity"
    );
    ensure!(
        digest(&read(std::path::Path::new(NODE), 256 * 1024 * 1024)?) == record["node_sha256"],
        "Node binary drift"
    );
    let files = record["files"]
        .as_object()
        .context("public signer code inventory")?;
    ensure!(
        !files.is_empty() && files.len() <= 256,
        "bounded signer inventory"
    );
    for (name, sha) in files {
        let p = std::path::Path::new(name);
        ensure!(
            !p.is_absolute()
                && !p
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                && !name
                    .split('/')
                    .any(|c| ["data", "evidence-inputs", "node_modules"].contains(&c))
                && (name.ends_with(".mjs")
                    || name.ends_with(".js")
                    || name.ends_with(".json")
                    || name.ends_with(".ts")),
            "public source path only"
        );
        ensure!(
            digest(&read(&PathBuf::from(SIGN).join(p), 6 * 1024 * 1024)?) == *sha,
            "reviewed signer source drift"
        );
    }
    ensure!(
        files.contains_key("p30-actions/bridge/cli.mjs")
            && files.contains_key("p30-actions/bridge/custody.mjs")
            && files.contains_key("p30-actions/bridge/reviewed-adapters.json"),
        "missing fixed signer sources"
    );
    Ok((NODE.into(), entry))
}
pub(super) fn envelope(reference: &Value, work: &Value) -> Result<(Value, String)> {
    ensure!(
        work["format"] == "setl8-devnet-signing-work-v1",
        "trusted work version"
    );
    let message = hex::decode(work["message_hex"].as_str().context("message bytes")?)?;
    let req = json!({"version":"setl8-sign-request-v1","backend_instance":work["backend_instance"],"account":work["account"],"work_id":work["work_id"],"attempt_id":work["attempt_id"],"lease_epoch":work["lease_epoch"],"holder":work["holder"],"message_base64":super::publisher::base64(&message),"message_sha256":work["message_sha256"],"last_valid_block_height":work["prepared_compile_context"]["blockhash"]["last_valid_block_height"]});
    let identity = digest(&serde_json::to_vec(
        &json!({"domain":"setl8-sign-identity-v1","backend_instance":req["backend_instance"],"account":req["account"],"work_id":req["work_id"],"attempt_id":req["attempt_id"]}),
    )?);
    Ok((
        json!({"version":"p30-devnet-journal-prepare-v1","run_id":reference["run_id"],"stage":reference["stage"],"trusted_work_id":reference["work_evidence_id"],"work_evidence_sha256":reference["work_evidence_sha256"],"sign_request":req}),
        identity,
    ))
}
async fn call(
    store: &Store,
    job: &str,
    command: &str,
    input: &Value,
    plan: &Value,
) -> Result<Value> {
    ensure!(
        [
            "prepare",
            "release",
            "recover-signature",
            "reconcile",
            "reconcile-recover"
        ]
        .contains(&command),
        "fixed signer operation"
    );
    // Never invoke real authority by inference from source/readiness approval.
    let flag = match command {
        "prepare" => "signer_prepare_enabled",
        "release" => "authority_release_enabled",
        "reconcile" => "signer_finality_reconciliation_enabled",
        "reconcile-recover" => "signer_finality_recovery_enabled",
        _ => "signature_recovery_enabled",
    };
    ensure!(plan[flag] == true, "specific signer operation not armed");
    if command == "release" {
        ensure!(
            input["grant_sha256"].as_str().is_some_and(grant_digest)
                && input["expires_at_ms"]
                    .as_u64()
                    .is_some_and(|deadline| deadline <= 9_007_199_254_740_991),
            "exact staged release grant binding required"
        );
        ensure!(
            store.host_time_ns().await? / 1_000_000 < input["expires_at_ms"].as_u64().unwrap(),
            "staged grant expired before release claim"
        );
    }
    let executable = executable(plan)?;
    let bytes = serde_json::to_vec(input)?;
    recorded_call(store, job, command, &bytes, || {
        invoke(executable, command, &bytes, 60)
    })
    .await
}

async fn invoke(
    (node, script): (String, String),
    command: &str,
    bytes: &[u8],
    timeout_secs: u64,
) -> Result<(Vec<u8>, Vec<u8>, Option<i32>)> {
    ensure!(bytes.len() <= 65536, "signer request bound");
    let mut child = tokio::process::Command::new(node)
        .arg(script)
        .arg(if command == "reconcile-recover" {
            "reconcile"
        } else {
            command
        })
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().context("signer stdin")?;
    let stdout = child.stdout.take().context("signer stdout")?;
    let stderr = child.stderr.take().context("signer stderr")?;
    tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), async {
        stdin.write_all(bytes).await?;
        stdin.shutdown().await?;
        drop(stdin);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut stdout = stdout.take(65537);
        let mut stderr = stderr.take(65537);
        let (a, b) = tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err));
        a?;
        b?;
        ensure!(
            out.len() + err.len() <= 65536,
            "signer result bound; release outcome may be unknown"
        );
        let status = child.wait().await?;
        Ok::<_, anyhow::Error>((out, err, status.code()))
    })
    .await
    .context("signer transport timed out")?
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StageGrant {
    pub grant_sha256: String,
    pub expires_at_ms: u64,
}

fn grant_digest(s: &str) -> bool {
    s.len() == 64
        && s != "0".repeat(64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse_readiness(
    response: &Value,
    stage: &str,
    prepared: Option<(&str, &Value)>,
    now_ms: u64,
) -> Result<Option<StageGrant>> {
    ensure!(
        response["version"] == "p30-stage-grant-readiness-v1"
            && response["stage"] == stage
            && response["reasons"]
                .as_array()
                .is_some_and(|r| r.iter().all(Value::is_string)),
        "unexpected stage readiness response"
    );
    if let Some((identity, message)) = prepared {
        ensure!(
            response["identity"] == identity && response["message_sha256"] == *message,
            "stage readiness prepared identity mismatch"
        );
    }
    match response["status"].as_str() {
        Some("absent" | "expired" | "mismatch") => Ok(None),
        Some("ready") => {
            let grant_sha256 = response["grant_sha256"]
                .as_str()
                .filter(|s| grant_digest(s))
                .context("readiness grant hash")?
                .to_owned();
            let expires_at_ms = response["expires_at_ms"]
                .as_u64()
                .context("stage grant deadline")?;
            ensure!(
                expires_at_ms > now_ms && expires_at_ms <= 9_007_199_254_740_991,
                "stage grant is expired or outside exact integer range"
            );
            Ok(Some(StageGrant {
                grant_sha256,
                expires_at_ms,
            }))
        }
        _ => anyhow::bail!("unknown stage readiness status"),
    }
}

pub(super) async fn readiness(
    store: &Store,
    plan: &Value,
    request: &Value,
    stage: &str,
    prepared: Option<(&str, &Value)>,
) -> Result<Option<StageGrant>> {
    ensure!(
        plan["signer_prepare_enabled"] == true && plan["authority_release_enabled"] == true,
        "staged authority path disabled"
    );
    let command = if prepared.is_some() {
        "grant-readiness"
    } else {
        "stage-grant-readiness"
    };
    let input = serde_json::to_vec(request)?;
    let (stdout, _, exit) = invoke(executable(plan)?, command, &input, 4).await?;
    ensure!(exit == Some(0), "read-only grant readiness unavailable");
    parse_readiness(
        &serde_json::from_slice(&stdout)?,
        stage,
        prepared,
        store.host_time_ns().await? / 1_000_000,
    )
}

/// Durable once-only boundary, independently exercised with disposable process fixtures.
/// A claim without a result is uncertain and cannot invoke the provided runner again.
async fn recorded_call<F, Fut>(
    store: &Store,
    job: &str,
    command: &str,
    bytes: &[u8],
    runner: F,
) -> Result<Value>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(Vec<u8>, Vec<u8>, Option<i32>)>>,
{
    ensure!(bytes.len() <= 65536, "signer input bound");
    let old=sqlx::query("SELECT r.stdout,r.stderr,r.error,r.exit_code,c.request_sha256 FROM devnet_rehearsal_signer_results r JOIN devnet_rehearsal_signer_calls c USING(job_id,command) WHERE r.job_id=$1 AND r.command=$2").bind(job).bind(command).fetch_optional(store.pool()).await?;
    if let Some(r) = old {
        ensure!(
            r.get::<String, _>("request_sha256") == digest(bytes)
                && r.get::<Option<String>, _>("error").is_none()
                && r.get::<Option<i32>, _>("exit_code") == Some(0),
            "previous signer call uncertain/conflicting; never repeat"
        );
        return Ok(serde_json::from_slice(&r.get::<Vec<u8>, _>("stdout"))?);
    }
    let n = store.host_time_ns().await?;
    sqlx::query("INSERT INTO devnet_rehearsal_signer_calls(job_id,command,request_bytes,request_sha256,claimed_ns) VALUES($1,$2,$3,$4,$5::text::numeric)").bind(job).bind(command).bind(bytes).bind(digest(bytes)).bind(n.to_string()).execute(store.pool()).await?;
    let result = runner().await.and_then(|(o, e, c)| {
        ensure!(
            o.len() + e.len() <= 65536,
            "signer output bound; consumed attempt"
        );
        Ok((o, e, c))
    });
    let n = store.host_time_ns().await?;
    let (stdout, stderr, exit, error) = match result {
        Ok((o, e, c)) => (o, e, c, None),
        Err(e) => (vec![], vec![], None, Some(format!("{e:#}"))),
    };
    sqlx::query("INSERT INTO devnet_rehearsal_signer_results(job_id,command,stdout,stderr,exit_code,error,received_ns) VALUES($1,$2,$3,$4,$5,$6,$7::text::numeric)").bind(job).bind(command).bind(&stdout).bind(stderr).bind(exit).bind(&error).bind(n.to_string()).execute(store.pool()).await?;
    ensure!(
        error.is_none() && exit == Some(0),
        "signer result unknown/blocked; original identity retained"
    );
    Ok(serde_json::from_slice(&stdout)?)
}
async fn report_signature(
    store: &Store,
    reference: &Value,
    work: &Value,
    result: &Value,
    identity: &str,
) -> Result<()> {
    ensure!(
        ["signature_stored", "signature_recovered"]
            .iter()
            .any(|s| result["status"] == *s),
        "signature not durably recovered"
    );
    if let Some(actual) = result.get("identity") {
        ensure!(actual == identity, "recovered signer identity mismatch");
    }
    let value = &result["signature"];
    let pubkey =
        hex::encode(bs58::decode("9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7").into_vec()?);
    ensure!(
        value["public_key"] == pubkey && value["message_hash"] == work["message_sha256"],
        "signature signer/message mismatch"
    );
    let signature = hex::decode(
        value["signature"]
            .as_str()
            .context("durable signature bytes")?,
    )?;
    ensure!(signature.len() == 64, "signature length");
    let mut packet = vec![1];
    packet.extend(&signature);
    packet.extend(hex::decode(
        work["message_hex"].as_str().context("message")?,
    )?);
    match result["version"].as_str() {
        Some("p30-devnet-journal-release-v1") => ensure!(
            ["not_performed", "unknown"]
                .iter()
                .any(|v| result["submission"] == *v),
            "release delivery classification"
        ),
        Some("p30-devnet-journal-recover-signature-v1") => {
            ensure!(
                result["identity"] == identity
                    && result["message_sha256"] == work["message_sha256"]
                    && result["message_base64"] == super::publisher::base64(&packet[65..])
                    && result["packet_base64"] == super::publisher::base64(&packet)
                    && result["packet_sha256"] == digest(&packet)
                    && ["SIGNED", "FINALIZED"]
                        .iter()
                        .any(|s| result["reservation_state"] == *s)
                    && result["automatic_resign"] == false,
                "original recovered packet/message/state mismatch"
            );
        }
        _ => anyhow::bail!("unexpected signer result version"),
    }
    let report: publication::SignatureReport = serde_json::from_value(
        json!({"format":"setl8-devnet-signature-report-v1","reference":reference,"signature_base58":bs58::encode(signature).into_string(),"packet_hex":hex::encode(packet)}),
    )?;
    let b = serde_json::to_vec(&report)?;
    publication::record(store, &report, &b).await
}
/// The signer retains its own two-job reservation ledger. After backend effect finality,
/// automatically reconcile that original identity before presenting Market as a Close prerequisite.
async fn acknowledge_finality(store: &Store) -> Result<()> {
    let r=sqlx::query("SELECT c.work_id,c.reference,c.trusted_work_bytes,j.job_id,r.plan_bytes,r.plan_sha256 FROM devnet_rehearsal_work_contexts c JOIN journal_work w USING(work_id) JOIN devnet_rehearsal_jobs j ON j.run_id=c.reference->>'run_id' AND j.kind='post_journal' AND j.hint->>'stage'=c.reference->>'stage' JOIN devnet_rehearsal_runs r ON r.run_id=j.run_id WHERE w.publication_state='finalized' AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_signer_finality_acks a WHERE a.work_id=c.work_id) AND (NOT EXISTS(SELECT 1 FROM devnet_rehearsal_signer_calls a WHERE a.job_id=j.job_id AND a.command='reconcile-recover') OR EXISTS(SELECT 1 FROM devnet_rehearsal_signer_results a WHERE a.job_id=j.job_id AND a.command='reconcile-recover' AND a.error IS NULL AND a.exit_code=0)) ORDER BY c.work_id LIMIT 1").fetch_optional(store.pool()).await?;
    let Some(r) = r else {
        return Ok(());
    };
    let b: Vec<u8> = r.get("plan_bytes");
    ensure!(digest(&b) == r.get::<String, _>("plan_sha256"), "run drift");
    let plan: Value = serde_json::from_slice(&b)?;
    if plan["signer_finality_reconciliation_enabled"] != true {
        return Ok(());
    }
    let reference: Value = r.get("reference");
    let work: Value = serde_json::from_slice(&r.get::<Vec<u8>, _>("trusted_work_bytes"))?;
    let (_, identity) = envelope(&reference, &work)?;
    let job: String = r.get("job_id");
    let initial:Option<Vec<u8>>=sqlx::query_scalar("SELECT stdout FROM devnet_rehearsal_signer_results WHERE job_id=$1 AND command='reconcile' AND error IS NULL AND exit_code=0").bind(&job).fetch_optional(store.pool()).await?;
    let claimed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_signer_calls WHERE job_id=$1 AND command='reconcile')").bind(&job).fetch_one(store.pool()).await?;
    let initial_ok = initial
        .as_ref()
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .is_some_and(|v| v["state"] == "FINALIZED");
    let command = if claimed && !initial_ok {
        "reconcile-recover"
    } else {
        "reconcile"
    };
    let result = call(store, &job, command, &json!({"identity":identity}), &plan).await?;
    ensure!(
        result["state"] == "FINALIZED",
        "signer reservation finality not reconciled"
    );
    if let Some(id) = result.get("identity") {
        ensure!(id == &identity, "signer finality identity");
    }
    if let Some(h) = result.get("message_sha256") {
        ensure!(*h == work["message_sha256"], "signer finalized message");
    }
    let b:Vec<u8>=sqlx::query_scalar("SELECT stdout FROM devnet_rehearsal_signer_results WHERE job_id=$1 AND command=$2 AND error IS NULL AND exit_code=0").bind(&job).bind(command).fetch_one(store.pool()).await?;
    sqlx::query("INSERT INTO devnet_rehearsal_signer_finality_acks(work_id,job_id,identity,evidence_bytes,evidence_sha256) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING").bind(r.get::<i64,_>("work_id")).bind(job).bind(identity).bind(&b).bind(digest(&b)).execute(store.pool()).await?;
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
    acknowledge_finality(store).await?;
    let row=sqlx::query("SELECT c.*,j.job_id,j.state,r.plan_bytes,r.plan_sha256 FROM devnet_rehearsal_work_contexts c JOIN devnet_rehearsal_jobs j ON j.run_id=c.reference->>'run_id' AND j.kind='post_journal' AND j.hint->>'stage'=c.reference->>'stage' JOIN devnet_rehearsal_runs r ON r.run_id=j.run_id WHERE j.state IN ('prepared_unsigned','unknown') AND NOT EXISTS(SELECT 1 FROM devnet_rehearsal_signature_reports s WHERE s.work_id=c.work_id) ORDER BY c.work_id LIMIT 1").fetch_optional(store.pool()).await?;
    let Some(r) = row else {
        return Ok(());
    };
    let bytes: Vec<u8> = r.get("plan_bytes");
    ensure!(
        digest(&bytes) == r.get::<String, _>("plan_sha256"),
        "run plan drift"
    );
    let plan: Value = serde_json::from_slice(&bytes)?;
    if plan["signer_prepare_enabled"] != true {
        return Ok(());
    } // OFF means no claim, process or store creation.
    let job: String = r.get("job_id");
    let reference: Value = r.get("reference");
    let work: Value = serde_json::from_slice(&r.get::<Vec<u8>, _>("trusted_work_bytes"))?;
    let (input, identity) = envelope(&reference, &work)?;
    let release_claimed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devnet_rehearsal_signer_calls WHERE job_id=$1 AND command='release')").bind(&job).fetch_one(store.pool()).await?;
    if r.get::<String, _>("state") == "unknown" && !release_claimed {
        return Ok(());
    }
    let result=(async{
        if release_claimed {
            // Reconsume a successful original reply without another process. Missing/failed
            // stdout permits only one separately armed keyless original-signature recovery.
            let saved:Option<Vec<u8>>=sqlx::query_scalar("SELECT stdout FROM devnet_rehearsal_signer_results WHERE job_id=$1 AND command='release' AND error IS NULL AND exit_code=0").bind(&job).fetch_optional(store.pool()).await?;
            let output=if let Some(saved)=saved {match serde_json::from_slice::<Value>(&saved){Ok(v) if ["signature_stored","signature_recovered"].iter().any(|s|v["status"]==*s)=>v,_=>call(store,&job,"recover-signature",&json!({"identity":identity}),&plan).await?}}else{call(store,&job,"recover-signature",&json!({"identity":identity}),&plan).await?};
            report_signature(store,&reference,&work,&output,&identity).await?;
        } else {
            let ref_typed:signing_work::SigningWorkRef=serde_json::from_value(reference.clone())?;
            ensure!(signing_work::resolve(store,&ref_typed).await?==work,"fresh original prepared work required");
            let prepared=call(store,&job,"prepare",&input,&plan).await?;
            ensure!(prepared["version"]=="p30-devnet-journal-result-v1"&&prepared["status"]=="prepared_unsigned"&&prepared["identity"]==identity&&prepared["message_sha256"]==work["message_sha256"]&&prepared["submission"]=="not_performed"&&prepared["authority"]=="none","signer unsigned preparation unavailable");
            if plan["authority_release_enabled"]!=true {return Ok(());}
            let expected: StageGrant = serde_json::from_value(r.get::<Option<Value>,_>("stage_grant")
                .context("missing precompile stage grant binding")?)?;
            let stage=reference["stage"].as_str().context("prepared stage")?;
            let ready=readiness(store,&plan,&input,stage,Some((&identity,&work["message_sha256"]))).await?;
            if ready.as_ref()!=Some(&expected) {
                // No durable release claim until the signer confirms the same detached grant.
                return Ok(());
            }
            ensure!(signing_work::resolve(store,&ref_typed).await?==work,"fresh original fence required immediately before release");
            let request=json!({"prepare":input,"grant_sha256":expected.grant_sha256,"expires_at_ms":expected.expires_at_ms});
            let released=call(store,&job,"release",&request,&plan).await?;
            report_signature(store,&reference,&work,&released,&identity).await?;
        }
        sqlx::query("UPDATE devnet_rehearsal_jobs SET state='prepared_unsigned',blocked_reason=NULL WHERE job_id=$1").bind(&job).execute(store.pool()).await?;Ok::<_,anyhow::Error>(())
    }).await;
    if let Err(error) = result {
        let n = store.host_time_ns().await?;
        let why = format!("signer_transport_reconciliation_required: {error:#}");
        let mut t = store.pool().begin().await?;
        sqlx::query(
            "UPDATE devnet_rehearsal_jobs SET state='unknown',blocked_reason=$2 WHERE job_id=$1",
        )
        .bind(&job)
        .bind(&why)
        .execute(&mut *t)
        .await?;
        sqlx::query("INSERT INTO devnet_rehearsal_publication_attempts(id,account,work_id,state,message_sha256,recorded_ns,evidence) VALUES($1,$2,$3,'unknown',$4,$5::text::numeric,$6) ON CONFLICT DO NOTHING").bind(digest(format!("{job}:{why}").as_bytes())).bind(r.get::<String,_>("account")).bind(r.get::<i64,_>("work_id")).bind(work["message_sha256"].as_str().context("message hash")?).bind(n.to_string()).bind(json!({"reason":why,"original_identity":identity,"release_retry":false})).execute(&mut *t).await?;
        t.commit().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_readiness_requires_exact_identity_digest_and_live_deadline() {
        let identity = "11".repeat(32);
        let message = json!("22".repeat(32));
        let mut result = json!({
            "version":"p30-stage-grant-readiness-v1", "status":"absent", "stage":"Close",
            "grant_sha256":null, "expires_at_ms":null, "reasons":["grant unavailable"],
            "identity":identity, "message_sha256":message,
        });
        let prepared = Some((identity.as_str(), &message));
        assert!(parse_readiness(&result, "Close", prepared, 100)
            .unwrap()
            .is_none());
        result["status"] = json!("ready");
        result["grant_sha256"] = json!("33".repeat(32));
        result["expires_at_ms"] = json!(110);
        let grant = parse_readiness(&result, "Close", prepared, 100)
            .unwrap()
            .unwrap();
        assert_eq!(grant.expires_at_ms, 110);
        assert_eq!(grant.grant_sha256, "33".repeat(32));
        assert!(parse_readiness(&result, "Close", prepared, 110).is_err());
        assert!(parse_readiness(&result, "Market", prepared, 100).is_err());
        result["message_sha256"] = json!("44".repeat(32));
        assert!(parse_readiness(&result, "Close", prepared, 100).is_err());
        result["grant_sha256"] = json!("0".repeat(64));
        assert!(parse_readiness(&result, "Close", None, 100).is_err());
    }

    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    #[tokio::test]
    #[ignore = "owned disposable55460 fixture; mock process results only, never invokes signer"]
    async fn lost_output_restart_cancel_and_race_never_repeat_release() {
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
        let existing=sqlx::query("SELECT job_id,run_id,wallet FROM devnet_rehearsal_jobs WHERE kind='purchase_origin' LIMIT 1").fetch_one(store.pool()).await.unwrap();
        let mut jobs = vec![existing.get::<String, _>("job_id")];
        for (i, (kind, stage)) in [
            ("market_source", "Market"),
            ("whole_close_source", "Close"),
            ("post_journal", "Market"),
            ("post_journal", "Close"),
        ]
        .iter()
        .enumerate()
        {
            let id = digest(format!("mock-process-job:{i}").as_bytes());
            let hint = json!({"stage":stage,"fixture":"mock_process_only"});
            sqlx::query("INSERT INTO devnet_rehearsal_jobs(job_id,run_id,wallet,kind,hint,hint_sha256,request_id,state,created_ns) VALUES($1,$2,$3,$4,$5,$6,$1,'queued',1)").bind(&id).bind(existing.get::<String,_>("run_id")).bind(existing.get::<String,_>("wallet")).bind(kind).bind(&hint).bind(digest(&serde_json::to_vec(&hint).unwrap())).execute(store.pool()).await.unwrap();
            jobs.push(id);
        }
        let input = b"{\"fixture\":\"original identity\"}";
        let counter = AtomicUsize::new(0);
        let result = recorded_call(&store, &jobs[0], "prepare", input, || async {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok((
                b"{\"status\":\"prepared_unsigned\"}".to_vec(),
                vec![],
                Some(0),
            ))
        })
        .await
        .unwrap();
        assert_eq!(
            recorded_call(&store, &jobs[0], "prepare", input, || async {
                panic!("restart cannot invoke another process")
            })
            .await
            .unwrap(),
            result
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        assert!(
            recorded_call(&store, &jobs[0], "prepare", b"changed", || async {
                panic!("changed request cannot invoke")
            })
            .await
            .is_err()
        );
        sqlx::query("INSERT INTO devnet_rehearsal_signer_calls(job_id,command,request_bytes,request_sha256,claimed_ns) VALUES($1,'release',$2,$3,1)").bind(&jobs[0]).bind(input.as_slice()).bind(digest(input)).execute(store.pool()).await.unwrap();
        assert!(recorded_call(&store, &jobs[0], "release", input, || async {
            panic!("claimed release with lost process/result cannot repeat")
        })
        .await
        .is_err());
        assert!(recorded_call(&store, &jobs[1], "release", input, || async {
            Err(anyhow::anyhow!("simulated timeout after possible signing"))
        })
        .await
        .is_err());
        assert!(recorded_call(&store, &jobs[1], "release", input, || async {
            panic!("timeout cannot repeat release")
        })
        .await
        .is_err());
        assert!(recorded_call(&store, &jobs[2], "release", input, || async {
            Ok((
                b"{malformed stdout".to_vec(),
                b"stderr retained".to_vec(),
                Some(0),
            ))
        })
        .await
        .is_err());
        assert!(recorded_call(&store, &jobs[2], "release", input, || async {
            panic!("malformed successful stdout cannot repeat release")
        })
        .await
        .is_err());
        let raw:Vec<u8>=sqlx::query_scalar("SELECT stdout FROM devnet_rehearsal_signer_results WHERE job_id=$1 AND command='release'").bind(&jobs[2]).fetch_one(store.pool()).await.unwrap();
        assert_eq!(raw, b"{malformed stdout");
        assert!(recorded_call(&store, &jobs[3], "release", input, || async {
            Ok((vec![b'x'; 65537], vec![], Some(0)))
        })
        .await
        .is_err());
        assert!(recorded_call(&store, &jobs[3], "release", input, || async {
            panic!("oversize cannot repeat release")
        })
        .await
        .is_err());
        let count = AtomicUsize::new(0);
        let (a, b) = tokio::join!(
            recorded_call(&store, &jobs[4], "release", input, || async {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok((
                    b"{\"mock_signature_stored\":true}".to_vec(),
                    vec![],
                    Some(0),
                ))
            }),
            recorded_call(&store, &jobs[4], "release", input, || async {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok((
                    b"{\"mock_signature_stored\":true}".to_vec(),
                    vec![],
                    Some(0),
                ))
            })
        );
        assert!(a.is_ok() || b.is_ok());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let ready = Arc::new(tokio::sync::Notify::new());
        let signal = ready.clone();
        let ss = store.clone();
        let job = jobs[3].clone();
        let task = tokio::spawn(async move {
            recorded_call(&ss, &job, "prepare", input, || async {
                signal.notify_one();
                std::future::pending::<()>().await;
                unreachable!()
            })
            .await
        });
        ready.notified().await;
        task.abort();
        let _ = task.await;
        assert!(recorded_call(&store, &jobs[3], "prepare", input, || async {
            panic!("cancelled process after claim cannot repeat")
        })
        .await
        .is_err());
        assert!(
            sqlx::query("DELETE FROM devnet_rehearsal_signer_calls WHERE job_id=$1")
                .bind(&jobs[0])
                .execute(store.pool())
                .await
                .is_err()
        );
        assert!(sqlx::query(
            "UPDATE devnet_rehearsal_signer_results SET stdout='changed'::bytea WHERE job_id=$1"
        )
        .bind(&jobs[0])
        .execute(store.pool())
        .await
        .is_err());
    }
}
