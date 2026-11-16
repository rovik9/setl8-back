//! Streaming raw-evidence archives. A complete manifest is published last.
use crate::{now_ns, Archive, Capture, MAX_BODY};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::digest;
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
};
const LINE_LIMIT: u64 = 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    capture_seq: String,
    request_key: String,
    capture: Capture,
    envelope_sha256: String,
    body_file: String,
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn regular(path: &Path, max: u64) -> Result<Vec<u8>> {
    ensure!(!path.is_symlink(), "archive symlink refused");
    let mut f = File::open(path)?;
    ensure!(
        f.metadata()?.is_file() && f.metadata()?.len() <= max,
        "archive file type/size limit"
    );
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    Ok(bytes)
}
fn verify_blob(root: &Path, capture: &Capture, name: &str) -> Result<u64> {
    ensure!(
        capture.body_sha256.len() == 64
            && capture.body_sha256.bytes().all(|c| c.is_ascii_hexdigit())
            && name == format!("{}.bin", capture.body_sha256),
        "invalid content-addressed blob path"
    );
    let bytes = regular(&root.join(name), MAX_BODY as u64)?;
    ensure!(
        digest(&bytes) == capture.body_sha256,
        "raw blob hash mismatch"
    );
    Ok(bytes.len() as u64)
}
pub fn verify(root: &Path, expected_manifest: Option<&str>) -> Result<Value> {
    ensure!(!root.is_symlink(), "archive directory symlink refused");
    let data = regular(&root.join("manifest.json"), 16 * 1024 * 1024)?;
    let hash = digest(&data);
    if let Some(expected) = expected_manifest {
        ensure!(hash == expected, "expected manifest hash mismatch");
    }
    let m: Value = serde_json::from_slice(&data)?;
    let through: i64 = m["through"].as_str().context("archive through")?.parse()?;
    ensure!(through >= 0, "negative archive prefix");
    let mut count = 0_i64;
    let mut bytes = 0_u64;
    match m["format"].as_str() {
        Some("setl8-raw-observations-v1") => {
            let entries = m["captures"]
                .as_array()
                .context("legacy captures missing")?;
            ensure!(
                entries.len() <= 25000,
                "legacy manifest entry limit; new exports use streaming v2"
            );
            ensure!(
                digest(&serde_json::to_vec(entries)?)
                    == m["captures_sha256"]
                        .as_str()
                        .context("legacy aggregate missing")?,
                "legacy capture aggregate mismatch"
            );
            for e in entries {
                count += 1;
                ensure!(
                    e["capture_seq"].as_str() == Some(&count.to_string()),
                    "archive sequence gap"
                );
                let c: Capture = serde_json::from_value(e["capture"].clone())?;
                bytes += verify_blob(root, &c, e["body_file"].as_str().context("body file")?)?;
            }
        }
        Some("setl8-raw-observations-v2") => {
            ensure!(
                m["captures_file"] == "captures.jsonl",
                "invalid captures file"
            );
            let side = regular(&root.join("manifest.sha256"), 128)?;
            ensure!(
                String::from_utf8(side)?.trim() == hash,
                "manifest sidecar mismatch"
            );
            let path = root.join("captures.jsonl");
            ensure!(!path.is_symlink(), "capture file symlink refused");
            let mut reader = BufReader::new(File::open(path)?);
            let mut aggregate = Sha256::new();
            loop {
                let mut line = Vec::new();
                let n = reader
                    .by_ref()
                    .take(LINE_LIMIT + 1)
                    .read_until(b'\n', &mut line)?;
                if n == 0 {
                    break;
                }
                ensure!(
                    n as u64 <= LINE_LIMIT && line.last() == Some(&b'\n'),
                    "incomplete/oversize capture entry"
                );
                aggregate.update(&line);
                let e: Entry = serde_json::from_slice(&line)?;
                count += 1;
                ensure!(e.capture_seq == count.to_string(), "archive sequence gap");
                ensure!(
                    digest(&serde_json::to_vec(&e.capture)?) == e.envelope_sha256,
                    "capture envelope hash mismatch"
                );
                bytes += verify_blob(root, &e.capture, &e.body_file)?;
            }
            ensure!(
                hex::encode(aggregate.finalize())
                    == m["captures_sha256"]
                        .as_str()
                        .context("capture aggregate missing")?,
                "capture aggregate hash mismatch"
            );
            ensure!(
                m["capture_count"].as_str() == Some(&count.to_string()),
                "archive count mismatch"
            );
        }
        _ => anyhow::bail!("unsupported archive format"),
    }
    ensure!(count == through, "incomplete archive prefix");
    Ok(
        json!({"format":m["format"],"stream":m["stream"],"through":through.to_string(),"captures_verified":count.to_string(),"referenced_body_bytes":bytes.to_string(),"manifest_sha256":hash,"captures_sha256":m["captures_sha256"],"expected_manifest_checked":expected_manifest.is_some(),"scope":"raw archive only; operational SQL state is not restored by this manifest"}),
    )
}
impl Archive {
    pub async fn export_stream(&self, stream: &str, directory: &Path) -> Result<Value> {
        let op:i64=sqlx::query_scalar("INSERT INTO archive_operations(stream,operation,path,state) VALUES($1,'export',$2,'started') RETURNING operation_id").bind(stream).bind(directory.to_string_lossy().as_ref()).fetch_one(self.store.pool()).await?;
        let result = self.export_inner(stream, directory).await;
        match &result {
            Ok(m) => {
                sqlx::query("UPDATE archive_operations SET state='complete',through_seq=$2,manifest_sha256=$3,updated_at=clock_timestamp() WHERE operation_id=$1").bind(op).bind(m["through"].as_str().unwrap().parse::<i64>()?).bind(m["manifest_sha256"].as_str().context("manifest hash")?).execute(self.store.pool()).await?;
            }
            Err(_) => {
                let _=sqlx::query("UPDATE archive_operations SET state='failed',error_code='incomplete_or_invalid_export',updated_at=clock_timestamp() WHERE operation_id=$1").bind(op).execute(self.store.pool()).await;
            }
        }
        result
    }
    async fn export_inner(&self, stream: &str, directory: &Path) -> Result<Value> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let state = sqlx::query(
            "SELECT next_seq-1 AS through,policy FROM observation_streams WHERE stream=$1",
        )
        .bind(stream)
        .fetch_one(&mut *tx)
        .await?;
        let through: i64 = state.get("through");
        let policy: Value = state.get("policy");
        if directory.exists() {
            let verified = verify(directory, None)?;
            let old: Value = serde_json::from_slice(&regular(
                &directory.join("manifest.json"),
                16 * 1024 * 1024,
            )?)?;
            ensure!(
                old["stream"] == stream
                    && old["policy"] == policy
                    && old["through"].as_str().and_then(|v| v.parse::<i64>().ok()) == Some(through),
                "existing export has another boundary/policy; choose a new directory"
            );
            tx.commit().await?;
            return Ok(verified);
        }
        ensure!(!directory.is_symlink(), "export directory symlink refused");
        let parent = directory.parent().context("export parent")?;
        fs::create_dir_all(parent)?;
        let name = directory
            .file_name()
            .context("export directory name")?
            .to_string_lossy();
        let staging = parent.join(format!(".{name}.partial-{}", now_ns()?));
        fs::create_dir(&staging)?;
        let mut captures = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(staging.join("captures.jsonl"))?;
        let mut aggregate = Sha256::new();
        let mut bytes = 0_u64;
        for seq in 1..=through {
            let r = Archive::get_in(&mut tx, stream, seq).await?;
            let key: String = sqlx::query_scalar(
                "SELECT request_key FROM raw_observations WHERE stream=$1 AND capture_seq=$2",
            )
            .bind(stream)
            .bind(seq)
            .fetch_one(&mut *tx)
            .await?;
            let name = format!("{}.bin", r.capture.body_sha256);
            let path = staging.join(&name);
            if path.exists() {
                verify_blob(&staging, &r.capture, &name)?;
            } else {
                write_new(&path, &r.body)?;
            }
            bytes += r.body.len() as u64;
            let e = Entry {
                capture_seq: seq.to_string(),
                request_key: key,
                envelope_sha256: digest(&serde_json::to_vec(&r.capture)?),
                capture: r.capture,
                body_file: name,
            };
            let mut line = serde_json::to_vec(&e)?;
            line.push(b'\n');
            ensure!(line.len() as u64 <= LINE_LIMIT, "export entry size limit");
            captures.write_all(&line)?;
            aggregate.update(&line);
        }
        captures.sync_all()?;
        tx.commit().await?;
        let manifest = json!({"format":"setl8-raw-observations-v2","stream":stream,"through":through.to_string(),"capture_count":through.to_string(),"policy":policy,"captures_file":"captures.jsonl","captures_sha256":hex::encode(aggregate.finalize()),"referenced_body_bytes":bytes.to_string(),"boundary":"repeatable-read complete SQL raw prefix; excludes operational state"});
        let data = serde_json::to_vec_pretty(&manifest)?;
        write_new(&staging.join("manifest.json"), &data)?;
        write_new(&staging.join("manifest.sha256"), digest(&data).as_bytes())?;
        File::open(&staging)?.sync_all()?;
        verify(&staging, Some(&digest(&data)))?;
        fs::rename(&staging, directory)?;
        File::open(parent)?.sync_all()?;
        verify(directory, Some(&digest(&data)))
    }
}
