//! Fixed verifier-owned burst consumer. No alternate provider path, namespace or retry.
use super::*;
use anyhow::{ensure, Context, Result};
use std::{path::PathBuf, process::Stdio};
use tokio::io::AsyncReadExt;
/// Match the verifier's canonical JSON: sorted keys, ASCII escaped UTF16, no spaces.
/// serde_json supplies sorted object keys in this workspace; escaping also covers non-BMP text.
pub(super) fn decode_base64(s: &str, cap: usize) -> Result<Vec<u8>> {
    ensure!(
        s.len().is_multiple_of(4) && s.len() <= cap.div_ceil(3) * 4,
        "base64 bound"
    );
    let mut out = Vec::new();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for (i, c) in s.as_bytes().chunks_exact(4).enumerate() {
        let last = (i + 1) * 4 == s.len();
        let n = if c[2] == b'=' {
            2
        } else if c[3] == b'=' {
            1
        } else {
            0
        };
        ensure!(n == 0 || last, "base64 padding position");
        let mut v = [0u8; 4];
        for j in 0..4 - n {
            v[j] = u8::try_from(
                alphabet
                    .iter()
                    .position(|b| *b == c[j])
                    .context("base64 alphabet")?,
            )?;
        }
        ensure!(
            (n != 2 || c[3] == b'=' && v[1] & 15 == 0) && (n != 1 || v[2] & 3 == 0),
            "base64 canonical padding"
        );
        out.push((v[0] << 2) | (v[1] >> 4));
        if n < 2 {
            out.push((v[1] << 4) | (v[2] >> 2));
        }
        if n == 0 {
            out.push((v[2] << 6) | v[3]);
        }
    }
    ensure!(out.len() <= cap, "decoded byte bound");
    Ok(out)
}
pub(super) fn canonical(v: &Value) -> Result<Vec<u8>> {
    fn exact(v: &Value) -> bool {
        match v {
            Value::Number(n) => n.is_i64() || n.is_u64(),
            Value::Array(a) => a.iter().all(exact),
            Value::Object(o) => o.values().all(exact),
            _ => true,
        }
    }
    ensure!(exact(v), "integer-only verifier record");
    let s = serde_json::to_string(v)?;
    let mut out = String::new();
    for c in s.chars() {
        if c <= '~' {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                use std::fmt::Write;
                write!(&mut out, "\\u{u:04x}")?;
            }
        }
    }
    Ok(out.into_bytes())
}
fn verify_record(
    row: &Value,
    line: &[u8],
    original: &Value,
    previous: &str,
    config: &Value,
) -> Result<bool> {
    let headers_b64 = row["headers_base64"].as_str().context("original headers")?;
    ensure!(headers_b64.len() <= 174764, "headers bound");
    let headers = decode_base64(headers_b64, 131072)?;
    ensure!(
        headers.len() <= 131072 && digest(&headers) == row["headers_sha256"],
        "original header bytes mismatch"
    );
    ensure!(
        digest(&canonical(&row["normalization"])?) == row["normalization_sha256"],
        "normalization bytes mismatch"
    );
    let ch = json!({"format":"setl8-verifier-chain-v1","seq":row["seq"],"request_key":row["request_key"],"envelope_sha256":digest(&canonical(&row["envelope"])?),"body_sha256":row["body_sha256"],"headers_sha256":row["headers_sha256"],"previous":previous,"config_sha256":config});
    ensure!(
        digest(&canonical(&ch)?) == row["chain_sha256"],
        "capture chain mismatch"
    );
    let mut exact = canonical(row)?;
    exact.push(b'\n');
    ensure!(exact == line, "noncanonical/truncated capture record");
    if row["seq"] != original["observation"]["capture"]["seq"] {
        return Ok(false);
    }
    for k in [
        "seq",
        "request_key",
        "body_sha256",
        "headers_sha256",
        "chain_sha256",
        "normalization_sha256",
    ] {
        ensure!(
            row[k] == original["observation"]["capture"][k],
            "selected capture mismatch {k}"
        );
    }
    ensure!(
        digest(line) == original["observation"]["capture"]["record_sha256"],
        "selected original record hash"
    );
    let sample = &original["observation"]["sample"];
    ensure!(
        row["normalization"]["samples"]
            .as_array()
            .is_some_and(|samples| samples.iter().filter(|s| *s == sample).count() == 1),
        "selected sample absent/ambiguous in original normalization"
    );
    Ok(true)
}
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
        "bounded original evidence file"
    );
    Ok(std::fs::read(path)?)
}
fn driver(plan: &Value) -> Result<(String, String)> {
    let root = root();
    let record = read(
        &root.join(".local/devnet-bridge/verifier-build.json"),
        65536,
    )?;
    ensure!(
        digest(&record) == plan["verifier_driver_record_sha256"],
        "verifier driver build not bound to armed review"
    );
    let v: Value = serde_json::from_slice(&record)?;
    ensure!(
        v["format"] == "setl8-devnet-verifier-driver-build-v1"
            && v["verifier_source_manifest_sha256"]
                == "50cd34c60350b1b2ddc89cc2ba524c12b5ea136e2a84b960ac64d6ff30c15c5b",
        "verifier build identity"
    );
    let script = root.join("tools/devnet_verifier_driver.py");
    ensure!(
        v["driver"] == script.to_string_lossy().as_ref()
            && digest(&read(&script, 65536)?) == v["driver_sha256"],
        "verifier bridge source drift"
    );
    let python = v["python"].as_str().context("recorded Python")?;
    ensure!(
        python.starts_with("/opt/homebrew/")
            && digest(&read(std::path::Path::new(python), 128 * 1024 * 1024)?)
                == v["python_sha256"],
        "Python runtime drift"
    );
    Ok((python.to_string(), script.to_string_lossy().into_owned()))
}
pub(super) async fn run(
    store: &Store,
    job: &str,
    run: &str,
    phase: &str,
    plan: &Value,
) -> Result<(Value, u64)> {
    let old=sqlx::query("SELECT receipt_ns::text AS received,receipt_bytes,receipt_sha256,error FROM devnet_rehearsal_source_attempts WHERE job_id=$1").bind(job).fetch_optional(store.pool()).await?;
    if let Some(r) = old {
        let bytes = r
            .get::<Option<Vec<u8>>, _>("receipt_bytes")
            .context("source attempt uncertain/consumed; never rerun")?;
        ensure!(
            r.get::<Option<String>, _>("error").is_none()
                && Some(digest(&bytes)) == r.get::<Option<String>, _>("receipt_sha256"),
            "source attempt unavailable"
        );
        return Ok((
            serde_json::from_slice(&bytes)?,
            r.get::<Option<String>, _>("received")
                .context("receive time")?
                .parse()?,
        ));
    }
    ensure!(
        plan["verifier_acquisition_enabled"] == true,
        "verifier acquisition is not armed"
    );
    let (python, script) = driver(plan)?;
    let n = store.host_time_ns().await?;
    sqlx::query("INSERT INTO devnet_rehearsal_source_attempts(job_id,claimed_ns) VALUES($1,$2::text::numeric)").bind(job).bind(n.to_string()).execute(store.pool()).await?;
    let result = (async {
        let mut child = tokio::process::Command::new(python)
            .arg(script)
            .arg(phase)
            .arg("--run")
            .arg(run)
            .arg("--job")
            .arg(job)
            .env_clear()
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let output = child.stdout.take().context("verifier output")?;
        let mut bytes = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(50), async {
            output.take(131073).read_to_end(&mut bytes).await?;
            ensure!(
                bytes.len() <= 131072 && child.wait().await?.success(),
                "verifier burst unavailable/denied"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("verifier finite driver timed out; no retry")??;
        Ok::<_, anyhow::Error>(bytes)
    })
    .await;
    match result {
        Ok(bytes) => {
            let received = store.host_time_ns().await?;
            sqlx::query("UPDATE devnet_rehearsal_source_attempts SET receipt_ns=$2::text::numeric,receipt_bytes=$3,receipt_sha256=$4 WHERE job_id=$1 AND receipt_bytes IS NULL").bind(job).bind(received.to_string()).bind(&bytes).bind(digest(&bytes)).execute(store.pool()).await?;
            Ok((serde_json::from_slice(&bytes)?, received))
        }
        Err(e) => {
            sqlx::query("UPDATE devnet_rehearsal_source_attempts SET error=$2 WHERE job_id=$1 AND receipt_bytes IS NULL").bind(job).bind(format!("{e:#}")).execute(store.pool()).await?;
            Err(e)
        }
    }
}
/// Retain the original anchored prefix and referenced raw bodies before admitting a GO.
pub(super) async fn consume(
    store: &Store,
    job: &str,
    frame: &Value,
    backend_received: u64,
    stage: &stage::Stage,
    phase: &str,
    plan: &Value,
) -> Result<VerifiedBurst> {
    ensure!(
        frame["format"] == "setl8-backend-verifier-export-v1"
            && frame["phase"] == phase
            && frame["source_manifest_sha256"]
                == "50cd34c60350b1b2ddc89cc2ba524c12b5ea136e2a84b960ac64d6ff30c15c5b"
            && frame["immutable_context_sha256"] == plan["verifier_context_sha256"],
        "verifier export/context identity"
    );
    let prefix = PathBuf::from(format!(
        "/Users/rovik/Documents/setl8-verif/data/btc-go-control-v1/{phase}-evidence/prefix"
    ));
    ensure!(
        frame["prefix"] == prefix.to_string_lossy().as_ref(),
        "fixed verifier prefix path"
    );
    let evidence = hex::decode(
        frame["btc_evidence_utf8_hex"]
            .as_str()
            .context("original evidence bytes")?,
    )?;
    let receipt = hex::decode(
        frame["receipt_utf8_hex"]
            .as_str()
            .context("original receipt bytes")?,
    )?;
    ensure!(
        digest(&evidence) == frame["btc_evidence_sha256"]
            && digest(&receipt) == frame["receipt_sha256"],
        "original verifier receipt/evidence hash"
    );
    let original: Value = serde_json::from_slice(&evidence)?;
    let result: Value = serde_json::from_slice(&receipt)?;
    ensure!(
        original["format"] == "setl8-btc-burst-evidence-v1"
            && original["scope"] == "recording_only_no_admission"
            && result["state"] == "new_btc_recorded"
            && result["account_context_sha256"] == frame["immutable_context_sha256"],
        "verifier recording-only receipt mismatch"
    );
    let manifest = read(&prefix.join("manifest.json"), 65536)?;
    ensure!(
        digest(&manifest) == frame["manifest_sha256"],
        "prefix manifest changed"
    );
    let captures = read(&prefix.join("captures.jsonl"), 32 * 1024 * 1024)?;
    let parsed: Value = serde_json::from_slice(&manifest)?;
    ensure!(
        digest(&captures) == parsed["captures_sha256"],
        "capture prefix changed"
    );
    let config = read(&prefix.join("config.json"), 131072)?;
    ensure!(
        digest(&config) == parsed["config_file_sha256"],
        "original config file mismatch"
    );
    let mut blobs = vec![manifest, config, evidence.clone(), receipt];
    // Bounded lines and content-addressed bodies/headers preserve raw provider provenance.
    let mut selected = false;
    let mut previous = "0".repeat(64);
    let mut sequence = 0u64;
    let mut total = 0usize;
    for line in captures.split_inclusive(|b| *b == b'\n') {
        ensure!(line.len() <= 1024 * 1024, "capture record bound");
        let row: Value = serde_json::from_slice(line)?;
        let hash = row["body_sha256"].as_str().context("body digest")?;
        ensure!(
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "body address shape"
        );
        let body = read(
            &prefix.join("blobs").join(format!("{hash}.bin")),
            6 * 1024 * 1024,
        )?;
        ensure!(digest(&body) == hash, "original provider body mismatch");
        sequence += 1;
        ensure!(
            row["seq"].as_str() == Some(sequence.to_string().as_str()),
            "prefix sequence mismatch"
        );
        selected |= verify_record(&row, line, &original, &previous, &parsed["config_sha256"])?;
        previous = row["chain_sha256"]
            .as_str()
            .context("chain digest")?
            .to_string();
        total = total
            .checked_add(body.len() + line.len())
            .context("archive size overflow")?;
        ensure!(
            total <= 64 * 1024 * 1024,
            "retained archive aggregate bound"
        );
        blobs.push(body);
        blobs.push(line.to_vec());
    }
    ensure!(
        selected
            && parsed["through"].as_str() == Some(sequence.to_string().as_str())
            && parsed["chain_tip_sha256"] == previous,
        "new BTC source capture absent from retained prefix"
    );
    for b in blobs {
        sqlx::query("INSERT INTO devnet_rehearsal_evidence_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(digest(&b)).bind(b).execute(store.pool()).await?;
    }
    Ok(VerifiedBurst {
        job_id: job.into(),
        backend_received_ns: backend_received,
        account: stage.account.clone(),
        stage: if phase == "open" {
            "market".into()
        } else {
            "whole_close".into()
        },
        capture_ref: format!(
            "verifier:{}:{}",
            frame["manifest_sha256"]
                .as_str()
                .context("manifest digest")?,
            original["observation"]["capture"]["seq"]
                .as_str()
                .context("capture seq")?
        ),
        stream: "verifier:devnet-btc-on-demand-v1".into(),
        sample: original["observation"]["sample"].clone(),
        original,
        chain_snapshot_ref: digest(&serde_json::to_vec(&stage.evidence)?),
        chain_received_ns: stage.received_ns,
        configuration_sha256: stage.configuration_sha256.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Value, Vec<u8>, Value, String, Value) {
        let prev = "0".repeat(64);
        let cfg = json!("a".repeat(64));
        let sample = json!({"instrument":"BTC/USD","price_e18":"90071992547409930000000000000000001","source_ns":"1793640000000000000"});
        let mut row = json!({"seq":"1","request_key":"sample","envelope":{"provider":"gmx","route":"tickers","note":"é💡"},"body_sha256":digest(b"original"),"headers_base64":"e30=","headers_sha256":digest(b"{}"),"normalization":{"samples":[sample.clone()],"issues":[]}});
        row["normalization_sha256"] = json!(digest(&canonical(&row["normalization"]).unwrap()));
        row["chain_sha256"]=json!(digest(&canonical(&json!({"format":"setl8-verifier-chain-v1","seq":"1","request_key":"sample","envelope_sha256":digest(&canonical(&row["envelope"]).unwrap()),"body_sha256":row["body_sha256"],"headers_sha256":row["headers_sha256"],"previous":prev,"config_sha256":cfg})).unwrap()));
        let mut line = canonical(&row).unwrap();
        line.push(b'\n');
        let mut capture = row.clone();
        capture["record_sha256"] = json!(digest(&line));
        (
            row,
            line,
            json!({"observation":{"sample":sample,"capture":capture}}),
            prev,
            cfg,
        )
    }
    #[test]
    fn exact_anchored_normalization_sample_and_newline() {
        let (row, line, original, previous, config) = fixture();
        assert!(verify_record(&row, &line, &original, &previous, &config).unwrap());
        let mut altered = original.clone();
        altered["observation"]["sample"]["price_e18"] = json!("1");
        assert!(verify_record(&row, &line, &altered, &previous, &config).is_err());
        assert!(
            verify_record(&row, &line[..line.len() - 1], &original, &previous, &config).is_err()
        );
        let mut altered = row.clone();
        altered["headers_base64"] = json!("e31=");
        assert!(verify_record(&altered, &line, &original, &previous, &config).is_err());
        let mut altered = row.clone();
        altered["normalization"]["samples"][0]["source_ns"] = json!("1793640000000000001");
        assert!(verify_record(&altered, &line, &original, &previous, &config).is_err());
        assert!(verify_record(&row, &line, &original, &"f".repeat(64), &config).is_err());
        let mut altered = original;
        altered["observation"]["capture"]["record_sha256"] = json!(digest(&line[..line.len() - 1]));
        assert!(verify_record(&row, &line, &altered, &previous, &config).is_err());
    }
    #[test]
    fn python_canonical_ascii_and_strict_base64() {
        assert_eq!(
            canonical(&json!({"z":"é💡","a":[9007199254740993u64,"\n"]})).unwrap(),
            br#"{"a":[9007199254740993,"\n"],"z":"\u00e9\ud83d\udca1"}"#
        );
        assert!(canonical(&json!(1.5)).is_err());
        for (s, b) in [
            ("", b"".as_slice()),
            ("Zg==", b"f"),
            ("Zm8=", b"fo"),
            ("Zm9v", b"foo"),
        ] {
            assert_eq!(decode_base64(s, 3).unwrap(), b);
        }
        for s in ["Zg=", "Zh==", "Zm9=", "Zg==AAAA", "====", "AA=A", " Zg=="] {
            assert!(decode_base64(s, 8).is_err(), "{s}");
        }
        assert!(decode_base64("Zm9v", 2).is_err());
    }
}
