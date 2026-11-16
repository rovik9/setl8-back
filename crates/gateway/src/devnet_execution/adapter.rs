//! Fixed-local, source-freshness checked dev6 process. Never a caller-selected executable.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use setl8_common::digest;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub const SOURCE: &str = "7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2";
pub const DESCRIPTOR: &str = "00d100163f8d246156d4419cae7ba972ae2b005828069aa359693a543c9a517e";
pub const REVIEW: &str = "2a505c8c54ff93ffb2710804b0a7c1a770c186de2a7238906804c45a98827ad0";
pub const PROFILE: &str = "p30-devnet-actions-2026-11-02-v1";
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}
fn read_regular(path: &Path, cap: u64) -> Result<Vec<u8>> {
    let m = std::fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && !m.file_type().is_symlink() && m.len() <= cap,
        "adapter file guard"
    );
    Ok(std::fs::read(path)?)
}
fn binary() -> Result<PathBuf> {
    let root = root();
    let record: Value = serde_json::from_slice(&read_regular(
        &root.join(".local/devnet-bridge/adapter-build.json"),
        65536,
    )?)?;
    ensure!(
        record["format"] == "setl8-devnet-adapter-build-v1"
            && record["sdk_source_sha256"] == SOURCE
            && record["descriptor_sha256"] == DESCRIPTOR
            && record["origin_review_sha256"] == REVIEW
            && record["network"] == false
            && record["signing"] == false
            && record["submission"] == false,
        "reviewed adapter identity"
    );
    let hash = record["binary_sha256"].as_str().context("binary hash")?;
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "binary digest shape"
    );
    let expected = format!(".local/devnet-bridge/bin/p30-actions-adapter-{hash}");
    ensure!(record["binary"] == expected, "fixed binary path");
    let path = root.join(expected);
    ensure!(
        path.canonicalize()?
            .starts_with(root.join(".local/devnet-bridge/bin").canonicalize()?),
        "binary directory"
    );
    ensure!(
        digest(&read_regular(&path, 128 * 1024 * 1024)?) == hash,
        "binary hash drift"
    );
    let inputs = record["inputs"]
        .as_object()
        .context("adapter source record")?;
    let source = root.join("tools/p30-actions-adapter");
    let mut expected_inputs = vec![
        "tools/p30-actions-adapter/Cargo.toml".to_string(),
        "tools/p30-actions-adapter/Cargo.lock".to_string(),
    ];
    for entry in std::fs::read_dir(source.join("src"))? {
        let p = entry?.path();
        ensure!(
            p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("rs"),
            "unexpected adapter source tree"
        );
        expected_inputs.push(p.strip_prefix(&root)?.to_string_lossy().into_owned());
    }
    ensure!(
        inputs.len() == expected_inputs.len(),
        "adapter source inventory drift"
    );
    for name in expected_inputs {
        let h = inputs
            .get(&name)
            .and_then(Value::as_str)
            .context("missing adapter input")?;
        ensure!(
            digest(&read_regular(&root.join(name), 1024 * 1024)?) == h,
            "adapter source stale; rebuild explicitly"
        );
    }
    let manifest = root
        .join(".deps/p30-actions")
        .join(SOURCE)
        .join("compatibility/p30-actions-candidate.json");
    ensure!(
        digest(&read_regular(&manifest, 1024 * 1024)?)
            == "2dcac92529b7ef1418d89e23cd239e95ce3bdefbed974e41ea4a0e290192729b",
        "SDK source manifest drift"
    );
    Ok(path)
}
pub fn compilation_state() -> &'static str {
    if binary().is_ok() {
        "reviewed_ready"
    } else {
        "unavailable_pending_reviewed_p30_adapter"
    }
}
pub async fn invoke(request: &Value) -> Result<Value> {
    let b = serde_json::to_vec(request)?;
    ensure!(
        b.len()
            <= if request["operation"] == "verify_programs" {
                6291456
            } else if ["verify_purchase_origin", "verify_post_journal_receipt"]
                .iter()
                .any(|op| request["operation"] == *op)
            {
                600000
            } else {
                131072
            },
        "adapter request bound"
    );
    let executable = binary()?;
    let mut child = tokio::process::Command::new(executable)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().context("adapter stdin")?;
    let output = child.stdout.take().context("adapter stdout")?;
    let value = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        input.write_all(&b).await?;
        input.shutdown().await?;
        drop(input);
        let mut result = Vec::new();
        output.take(65537).read_to_end(&mut result).await?;
        ensure!(result.len() <= 65536, "adapter output bound");
        ensure!(
            child.wait().await?.success(),
            "reviewed adapter refused supplied evidence"
        );
        Ok::<_, anyhow::Error>(serde_json::from_slice::<Value>(&result)?)
    })
    .await
    .context("adapter timeout")??;
    ensure!(
        value["format"] == "setl8-p30-actions-adapter-result-v1"
            && value["sdk_source_sha256"] == SOURCE
            && value["descriptor_sha256"] == DESCRIPTOR
            && value["sdk_profile"] == PROFILE
            && value["action_authority"] == "none",
        "adapter result identity"
    );
    Ok(value)
}
