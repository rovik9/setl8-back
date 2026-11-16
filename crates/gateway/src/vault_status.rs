//! Public finalized vault reads over the fixed reviewed devnet deployment.
use crate::{
    error::{ApiError, ApiResult},
    reads,
};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{RawQuery, State},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use setl8_common::digest;
use std::{
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Mutex,
};

const DESCRIPTOR: &[u8] = include_bytes!("../../../.deps/p30-actions/7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2/compatibility/p30-descriptor.json");
const ENDPOINTS: [&str; 2] = [
    "https://api.devnet.solana.com/",
    "https://solana-devnet.api.onfinality.io/public",
];
const OPERATORS: [&str; 2] = ["solana_public_devnet", "onfinality_public_devnet"];
const TTL: Duration = Duration::from_secs(60);
#[derive(Default)]
struct Entry {
    attempted: Option<Instant>,
    value: Option<Value>,
    failed: bool,
    cooldown: Duration,
    seeded: bool,
}
#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<Entry>>);
struct Capture {
    request: Value,
    raw: Vec<u8>,
    result: Value,
    hash: String,
    received_ms: u64,
}
#[derive(Debug)]
struct ProviderDenial {
    cooldown: Duration,
    operator: &'static str,
    status: u16,
    retry_after_raw: Option<String>,
}
impl std::fmt::Display for ProviderDenial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} HTTP {} cooldown {}s",
            self.operator,
            self.status,
            self.cooldown.as_secs()
        )
    }
}
impl std::error::Error for ProviderDenial {}
fn millis() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}
async fn rpc(
    client: &reqwest::Client,
    operator: usize,
    method: &str,
    params: Value,
    cap: usize,
) -> Result<Capture> {
    let id = format!("vault-status:{operator}:{method}");
    let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    let response = client
        .post(ENDPOINTS[operator])
        .json(&request)
        .send()
        .await?;
    if !response.status().is_success() {
        let retry_after_raw = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let requested = retry_after_raw
            .as_deref()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let minimum = if response.status().as_u16() == 429 || response.status().as_u16() == 403 {
            300
        } else {
            60
        };
        return Err(ProviderDenial {
            cooldown: Duration::from_secs(requested.max(minimum)),
            operator: OPERATORS[operator],
            status: response.status().as_u16(),
            retry_after_raw,
        }
        .into());
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        ensure!(body.len() + chunk.len() <= cap, "provider response limit");
        body.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&body)?;
    ensure!(
        value["jsonrpc"] == "2.0"
            && value["id"] == id
            && value.get("error").is_none()
            && value.get("result").is_some(),
        "provider RPC response"
    );
    Ok(Capture {
        request,
        raw: body.clone(),
        result: value["result"].clone(),
        hash: digest(&body),
        received_ms: millis()?,
    })
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
async fn decode(input: &Value) -> Result<Value> {
    let root = root();
    let record: Value = serde_json::from_slice(&std::fs::read(
        root.join(".local/vault-status/reader-build.json"),
    )?)?;
    ensure!(
        record["format"] == "setl8-vault-status-reader-build-v1",
        "reader build identity"
    );
    let sha = record["binary_sha256"].as_str().context("reader digest")?;
    ensure!(
        sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "reader digest shape"
    );
    let name = format!(".local/vault-status/reader-{sha}");
    ensure!(record["binary"] == name, "fixed reader binary");
    let inputs = record["inputs"].as_object().context("reader inputs")?;
    let expected_inputs = [
        "tools/vault-status-reader/Cargo.toml",
        "tools/vault-status-reader/Cargo.lock",
        "tools/vault-status-reader/src/main.rs",
        "tools/p30-actions-adapter/src/programs.rs",
    ];
    ensure!(
        inputs.len() == expected_inputs.len()
            && expected_inputs
                .iter()
                .all(|name| inputs.contains_key(*name)),
        "reader source inventory"
    );
    for (name, expected) in inputs {
        ensure!(
            !name.starts_with('/') && !name.split('/').any(|s| s == ".."),
            "reader source path"
        );
        ensure!(
            digest(&std::fs::read(root.join(name))?)
                == expected.as_str().context("source digest")?,
            "reader source drift"
        );
    }
    let binary = root.join(name);
    ensure!(
        !binary.symlink_metadata()?.file_type().is_symlink()
            && digest(&std::fs::read(&binary)?) == sha,
        "reader executable hash"
    );
    let mut child = tokio::process::Command::new(binary)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().context("reader stdin")?;
    stdin.write_all(&serde_json::to_vec(input)?).await?;
    drop(stdin);
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .context("reader stdout")?
        .take(65537)
        .read_to_end(&mut output)
        .await?;
    ensure!(
        output.len() <= 65536 && child.wait().await?.success(),
        "reader evidence rejection"
    );
    Ok(serde_json::from_slice(&output)?)
}
fn records(
    capture: &Capture,
    roles: &[&str],
    addresses: &[String],
    executable: bool,
) -> Result<Value> {
    let values = capture.result["value"]
        .as_array()
        .context("account response")?;
    ensure!(
        values.len() == roles.len() && addresses.len() == roles.len(),
        "response role coverage"
    );
    let mut out = serde_json::Map::new();
    for ((role, address), value) in roles.iter().zip(addresses).zip(values) {
        ensure!(
            !value.is_null() && value["executable"] == executable && value["data"][1] == "base64",
            "account unavailable or encoding"
        );
        out.insert(
            (*role).into(),
            json!({"address":address,"owner":value["owner"],
            "executable":value["executable"],"data_base64":value["data"][0]}),
        );
    }
    Ok(Value::Object(out))
}
fn keys(d: &Value) -> (Vec<String>, Vec<String>) {
    let programs = ["levProgramId", "vaultProgramId"]
        .into_iter()
        .flat_map(|name| {
            let program: setl8_sdk::Pubkey = d[name].as_str().unwrap().parse().unwrap();
            let loader = "BPFLoaderUpgradeab1e11111111111111111111111"
                .parse()
                .unwrap();
            [
                program.to_string(),
                setl8_sdk::Pubkey::find_program_address(&[program.as_ref()], &loader)
                    .0
                    .to_string(),
            ]
        })
        .collect();
    let state = [
        "vaultState",
        "usdcPool",
        "usdtPool",
        "usdcMint",
        "usdtMint",
        "clock",
        "config",
        "registry",
    ]
    .into_iter()
    .map(|name| {
        if name == "clock" {
            "SysvarC1ock11111111111111111111111111111111".into()
        } else {
            d[name].as_str().unwrap().into()
        }
    })
    .collect();
    (programs, state)
}
fn archived(c: &Capture) -> Value {
    json!({"request":c.request,"response_utf8_hex":hex::encode(&c.raw),
        "response_sha256":c.hash,"received_at_unix_ms":c.received_ms.to_string()})
}
fn restore(v: &Value) -> Result<Capture> {
    let h = v["response_utf8_hex"]
        .as_str()
        .context("archived response")?;
    ensure!(h.len() <= 12_582_912, "archived response bound");
    let raw = hex::decode(h)?;
    let hash = digest(&raw);
    ensure!(hash == v["response_sha256"], "archived response hash");
    let request = v["request"].clone();
    let body: Value = serde_json::from_slice(&raw)?;
    ensure!(
        request["jsonrpc"] == "2.0"
            && body["jsonrpc"] == "2.0"
            && body["id"] == request["id"]
            && body.get("error").is_none()
            && body.get("result").is_some(),
        "archived RPC response"
    );
    let received_ms = v["received_at_unix_ms"]
        .as_str()
        .context("archived receive time")?
        .parse()?;
    ensure!(received_ms <= millis()?, "future archive timestamp");
    Ok(Capture {
        request,
        raw,
        result: body["result"].clone(),
        hash,
        received_ms,
    })
}
async fn project_observation(
    index: usize,
    d: &Value,
    captures: &[Capture],
) -> Result<(Value, Value)> {
    ensure!(captures.len() == 3, "three exact source captures");
    let (genesis, programs, state) = (&captures[0], &captures[1], &captures[2]);
    let (program_keys, state_keys) = keys(d);
    let slot = programs.result["context"]["slot"]
        .as_u64()
        .context("program slot")?;
    let state_slot = state.result["context"]["slot"]
        .as_u64()
        .context("state slot")?;
    ensure!(
        genesis.request["method"] == "getGenesisHash"
            && genesis.request["params"] == json!([])
            && genesis.result == d["genesisHash"],
        "source genesis"
    );
    ensure!(
        programs.request["method"] == "getMultipleAccounts"
            && programs.request["params"]
                == json!([program_keys,{"encoding":"base64","commitment":"finalized"}])
            && state.request["method"] == "getMultipleAccounts"
            && state.request["params"]
                == json!([state_keys,{"encoding":"base64","commitment":"finalized","minContextSlot":slot}])
            && state_slot >= slot,
        "source account requests/context"
    );
    ensure!(
        state.received_ms >= programs.received_ms && state.received_ms >= genesis.received_ms,
        "source receive ordering"
    );
    let values = programs.result["value"]
        .as_array()
        .context("program accounts")?;
    ensure!(values.len() == 4, "program role count");
    let mut program_records = Vec::new();
    for (i, role) in [
        "lev_program",
        "lev_program_data",
        "vault_program",
        "vault_program_data",
    ]
    .iter()
    .enumerate()
    {
        let value = &values[i];
        ensure!(
            !value.is_null() && value["data"][1] == "base64",
            "program account absent"
        );
        program_records.push(
            json!({"role":role,"address":program_keys[i],"owner":value["owner"],
            "data_base64":value["data"][0],"executable":value["executable"]}),
        );
    }
    let roles = [
        "vault",
        "usdc_pool",
        "usdt_pool",
        "usdc_mint",
        "usdt_mint",
        "clock",
        "config",
        "registry",
    ];
    let input = json!({"format":"setl8-vault-status-reader-v1","records":records(state,&roles,&state_keys,false)?,
        "programs":{"format":"setl8-p30-actions-adapter-v1","operation":"verify_programs",
            "accounts":program_records,"context_slot":slot.to_string()}});
    let value = decode(&input).await?;
    let provenance = json!({"operator":OPERATORS[index],"endpoint":ENDPOINTS[index],"commitment":"finalized",
        "slot":state_slot.to_string(),"received_at_unix_ms":state.received_ms.to_string(),
        "genesis_response_sha256":genesis.hash,"program_response_sha256":programs.hash,"state_response_sha256":state.hash,
        "observed_chain_unix_s":value["observed_chain_unix_s"]});
    Ok((value, provenance))
}
async fn observe(
    client: &reqwest::Client,
    index: usize,
    d: &Value,
) -> Result<(Value, Value, Value)> {
    let (program_keys, state_keys) = keys(d);
    let (genesis, programs) = tokio::try_join!(
        rpc(client, index, "getGenesisHash", json!([]), 4096),
        rpc(
            client,
            index,
            "getMultipleAccounts",
            json!([program_keys,{"encoding":"base64","commitment":"finalized"}]),
            6_291_456
        )
    )?;
    ensure!(genesis.result == d["genesisHash"], "devnet genesis");
    let slot = programs.result["context"]["slot"]
        .as_u64()
        .context("program slot")?;
    let state = rpc(
        client,
        index,
        "getMultipleAccounts",
        json!([state_keys,{"encoding":"base64","commitment":"finalized","minContextSlot":slot}]),
        32768,
    )
    .await?;
    let captures = [genesis, programs, state];
    let (value, provenance) = project_observation(index, d, &captures).await?;
    Ok((
        value,
        provenance,
        json!(captures.iter().map(archived).collect::<Vec<_>>()),
    ))
}
fn descriptor() -> Result<Value> {
    ensure!(
        digest(DESCRIPTOR) == "077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6",
        "accepted descriptor drift"
    );
    Ok(serde_json::from_slice(DESCRIPTOR)?)
}
fn complete(d: &Value, left: (Value, Value), right: (Value, Value), status: &str) -> Result<Value> {
    let mut value = corroborate(left.0, right.0)?;
    let received = left.1["received_at_unix_ms"]
        .as_str()
        .context("receive time")?
        .parse::<u64>()?
        .max(
            right.1["received_at_unix_ms"]
                .as_str()
                .context("receive time")?
                .parse()?,
        );
    value["api_version"] = json!("1");
    value["vault_status_version"] = json!("1");
    value["network"] = json!("devnet");
    value["vault_state"] = d["vaultState"].clone();
    value["vault_program"] = d["vaultProgramId"].clone();
    value["last_observed_at_unix_ms"] = json!(received.to_string());
    value["provenance"] = json!([left.1, right.1]);
    value["cache_ttl_seconds"] = json!("60");
    value["status"] = json!(status);
    Ok(value)
}
fn write_cache(name: &str, value: &Value) -> Result<()> {
    let base = root().join(".local/vault-status");
    ensure!(
        base.is_dir() && !base.symlink_metadata()?.file_type().is_symlink(),
        "cache directory"
    );
    let dest = base.join(name);
    ensure!(!dest.is_symlink(), "cache file symlink");
    let temp = base.join(format!("{name}.tmp"));
    ensure!(!temp.exists(), "cache write already in progress");
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.sync_all()?;
    std::fs::rename(temp, dest)?;
    Ok(())
}
async fn seed() -> Result<Value> {
    let path = root().join(".local/vault-status/last-observation.json");
    ensure!(
        !path.is_symlink() && path.metadata()?.len() <= 32 * 1024 * 1024,
        "archive file bound"
    );
    let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        value["format"] == "setl8-vault-observation-archive-v1"
            && digest(&serde_json::to_vec(&value["sources"])?) == value["sources_sha256"],
        "archive format/hash"
    );
    let d = descriptor()?;
    let rows = value["sources"].as_array().context("archived sources")?;
    ensure!(rows.len() == 2, "two archived providers");
    let mut projected = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        ensure!(
            row["operator"] == OPERATORS[index] && row["endpoint"] == ENDPOINTS[index],
            "archived provider identity"
        );
        let captures = row["captures"]
            .as_array()
            .context("archived captures")?
            .iter()
            .map(restore)
            .collect::<Result<Vec<_>>>()?;
        projected.push(project_observation(index, &d, &captures).await?);
    }
    let right = projected.pop().unwrap();
    let left = projected.pop().unwrap();
    complete(&d, left, right, "stale")
}
fn refresh_allowed() -> bool {
    (|| -> Result<bool> {
        let path = root().join(".local/vault-status/refresh-policy.json");
        ensure!(
            !path.is_symlink() && path.metadata()?.len() <= 4096,
            "refresh policy bound"
        );
        let p: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let now = millis()?;
        let start = p["not_before_unix_ms"]
            .as_str()
            .context("start")?
            .parse::<u64>()?;
        let end = p["expires_at_unix_ms"]
            .as_str()
            .context("end")?
            .parse::<u64>()?;
        Ok(p["enabled"] == true
            && p["format"] == "setl8-vault-refresh-policy-v1"
            && now >= start
            && now < end
            && end.saturating_sub(start) <= 300000)
    })()
    .unwrap_or(false)
}
fn corroborate(mut left: Value, mut right: Value) -> Result<Value> {
    let a = left["observed_chain_unix_s"]
        .as_str()
        .context("chain Clock")?
        .parse::<u64>()?;
    let b = right["observed_chain_unix_s"]
        .as_str()
        .context("chain Clock")?
        .parse::<u64>()?;
    ensure!(a.abs_diff(b) <= 15, "provider Clock disagreement");
    left.as_object_mut()
        .unwrap()
        .remove("observed_chain_unix_s");
    right
        .as_object_mut()
        .unwrap()
        .remove("observed_chain_unix_s");
    ensure!(left == right, "provider state/program disagreement");
    left["observed_chain_unix_s"] = json!(a.min(b).to_string());
    Ok(left)
}
async fn acquire() -> Result<Value> {
    let d = descriptor()?;
    let client = reqwest::Client::builder()
        .user_agent("setl8-back-vault-status/1")
        .connect_timeout(Duration::from_millis(1500))
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .build()?;
    let (left, right) = tokio::try_join!(observe(&client, 0, &d), observe(&client, 1, &d))?;
    let sources = json!([
        {"operator":OPERATORS[0],"endpoint":ENDPOINTS[0],"captures":left.2},
        {"operator":OPERATORS[1],"endpoint":ENDPOINTS[1],"captures":right.2}]);
    write_cache(
        "last-observation.json",
        &json!({"format":"setl8-vault-observation-archive-v1",
        "sources_sha256":digest(&serde_json::to_vec(&sources)?),"sources":sources}),
    )?;
    complete(&d, (left.0, left.1), (right.0, right.1), "observed")
}
impl Cache {
    async fn read(
        &self,
        fetch: impl std::future::Future<Output = Result<Value>>,
    ) -> (Option<Value>, bool) {
        let mut cache = self.0.lock().await;
        if cache
            .attempted
            .is_none_or(|at| at.elapsed() >= cache.cooldown)
        {
            cache.attempted = Some(Instant::now());
            cache.failed = true;
            cache.cooldown = TTL;
            match tokio::time::timeout(Duration::from_secs(6), fetch).await {
                Ok(Ok(value)) => {
                    cache.value = Some(value);
                    cache.failed = false;
                }
                Ok(Err(error)) => {
                    eprintln!("vault observation failed: {error:#}");
                    if let Some(denial) = error.downcast_ref::<ProviderDenial>() {
                        cache.cooldown = denial.cooldown;
                        let until = millis().unwrap_or(u64::MAX).saturating_add(
                            denial.cooldown.as_millis().try_into().unwrap_or(u64::MAX),
                        );
                        let _ = write_cache(
                            "cooldown.json",
                            &json!({"until_unix_ms":until.to_string(),"operator":denial.operator,"http_status":denial.status,"retry_after_raw":denial.retry_after_raw}),
                        );
                        let _ = write_cache(
                            "refresh-policy.json",
                            &json!({"format":"setl8-vault-refresh-policy-v1",
                            "enabled":false,"not_before_unix_ms":"0","expires_at_unix_ms":"0",
                            "held_after_operator":denial.operator,"http_status":denial.status,"retry_after_raw":denial.retry_after_raw}),
                        );
                    }
                }
                Err(_) => {}
            }
        }
        (cache.value.clone(), cache.failed)
    }
}
pub(crate) async fn status(
    State(app): State<crate::App>,
    RawQuery(query): RawQuery,
) -> ApiResult<Response> {
    if query.is_some() {
        return Err(ApiError::invalid());
    }
    {
        let mut cache = app.vault_status.0.lock().await;
        if !cache.seeded {
            cache.seeded = true;
            match tokio::time::timeout(Duration::from_secs(2), seed()).await {
                Ok(Ok(value)) => {
                    cache.value = Some(value);
                    cache.failed = true;
                }
                _ => {
                    eprintln!("vault archive validation unavailable");
                }
            }
        }
    }
    let cooldown_active = (|| -> Result<bool> {
        let p = root().join(".local/vault-status/cooldown.json");
        if !p.exists() {
            return Ok(false);
        }
        ensure!(
            !p.is_symlink() && p.metadata()?.len() <= 4096,
            "cooldown file"
        );
        let v: Value = serde_json::from_slice(&std::fs::read(p)?)?;
        Ok(v["until_unix_ms"]
            .as_str()
            .context("cooldown")?
            .parse::<u64>()?
            > millis()?)
    })()
    .unwrap_or(true);
    let (value, failed) = if refresh_allowed() && !cooldown_active {
        app.vault_status.read(acquire()).await
    } else {
        let cache = app.vault_status.0.lock().await;
        (cache.value.clone(), true)
    };

    if let Some(mut value) = value {
        value["status"] = json!(if failed { "stale" } else { "observed" });
        value["refresh_error"] = if failed {
            json!("refresh_held_or_provider_evidence_unavailable")
        } else {
            Value::Null
        };
        value["served_at_unix_ms"] = json!(millis().map_err(|_| ApiError::busy())?.to_string());
        return Ok(reads::response(value).into_response());
    }
    Err(ApiError(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "vault_observation_unavailable",
        "Current corroborated vault evidence unavailable; retry after 60 seconds",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[tokio::test]
    async fn concurrent_reads_share_refresh_and_failure_cooldown() {
        let cache = Cache::default();
        let calls = AtomicUsize::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
            Ok(json!({"pools":[]}))
        };
        let (a, b) = tokio::join!(cache.read(fetch()), cache.read(fetch()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(a, b);
        cache.0.lock().await.attempted = Some(Instant::now() - TTL);
        let result = cache.read(async { anyhow::bail!("provider denied") }).await;
        assert!(result.1);
        assert!(result.0.is_some());
        cache.read(fetch()).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let cold = Cache::default();
        assert_eq!(
            cold.read(async { anyhow::bail!("provider denied") }).await,
            (None, true)
        );
        cold.read(fetch()).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
    #[tokio::test]
    #[ignore = "offline validation of this campaign's exact archived public source proof"]
    async fn archived_source_survives_cold_restart_without_network() {
        assert!(!refresh_allowed());
        let value = seed().await.expect("retained two-provider proof");
        assert_eq!(value["status"], "stale");
        assert_eq!(value["pools"][0]["balance_atoms"], "50099325000");
        assert_eq!(value["cycle"]["started_at_unix_s"], "1793621993");
        println!("{}", value);
    }
    #[tokio::test]
    #[ignore = "explicit bounded six-read public provider validation"]
    async fn live_fixed_provider_refresh_fits_gateway_budget() {
        let started = Instant::now();
        let value = tokio::time::timeout(Duration::from_secs(6), acquire())
            .await
            .expect("shared refresh deadline")
            .expect("corroborated deployed vault");
        println!(
            "{}",
            json!({"actual_provider_call_cap":6,"elapsed_ms":started.elapsed().as_millis().to_string(),"response":value})
        );
    }
    #[test]
    fn provider_disagreement_and_clock_skew_are_rejected() {
        let sample = json!({"observed_chain_unix_s":"100","pools":[{"balance_atoms":"18446744073709551615"}]});
        let mut changed = sample.clone();
        changed["observed_chain_unix_s"] = json!("107");
        assert_eq!(
            corroborate(sample.clone(), changed.clone()).unwrap()["observed_chain_unix_s"],
            "100"
        );
        changed["pools"][0]["balance_atoms"] = json!("18446744073709551614");
        assert!(corroborate(sample.clone(), changed).is_err());
        let mut changed = sample.clone();
        changed["observed_chain_unix_s"] = json!("116");
        assert!(corroborate(sample, changed).is_err());
    }
}
