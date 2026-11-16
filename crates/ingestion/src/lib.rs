//! Exact integer source adapters and durable backend recording; no independent verifier recorder.
pub mod delivery;
pub mod operations;
pub mod report;
pub mod runner;
pub mod supervisor;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::{decimal, digest, Input};
use setl8_observation::{successful_json, Archive, Recorded};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};

pub const ADAPTER_VERSION: &str = "market-data-v1";
pub const LAUNCH_BYTES: &[u8] = include_bytes!("../../../vendor/lev/config/launch.json");
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketIdentity {
    pub market: u16,
    pub symbol: String,
    pub source: u8,
    pub feed_id: String,
    pub max_age_secs: u16,
}
pub fn catalog() -> Result<Vec<MarketIdentity>> {
    let value: Value = serde_json::from_slice(LAUNCH_BYTES)?;
    ensure!(
        value["format"] == "setl8-launch" && value["version"] == "1",
        "unsupported launch configuration"
    );
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for m in value["markets"]
        .as_array()
        .context("launch markets missing")?
    {
        let symbol = m["meta"]["symbol"]
            .as_str()
            .context("missing symbol")?
            .to_owned();
        let source = m["meta"]["source"]
            .as_str()
            .context("missing source")?
            .parse()?;
        ensure!(source == 2 || source == 4, "unapproved launch source");
        let id = m["market_id"].as_str().context("market id")?.parse()?;
        ensure!(seen.insert(id), "duplicate launch market");
        let feed_id = hex::encode(setl8_sdk::journal::feed_id(
            &setl8_sdk::journal::NativeSha256,
            source,
            &symbol,
        ));
        ensure!(
            m["params"]["feed_id"] == feed_id,
            "launch feed identity mismatch"
        );
        result.push(MarketIdentity {
            market: id,
            symbol,
            source,
            feed_id,
            max_age_secs: m["params"]["max_age_secs"]
                .as_str()
                .context("max age")?
                .parse()?,
        });
    }
    Ok(result)
}
pub fn recording_policy(purpose: &str) -> Value {
    json!({"version":ADAPTER_VERSION,"purpose":purpose,"launch_sha256":digest(LAUNCH_BYTES),"live_admission":"disabled","reorder_window_ns":null,"gmx_price":"floor(midpoint(minPrice,maxPrice) USD * 1e18)","gmx_time":"updatedAt milliseconds","hl_price":"oraclePx","hl_time":"receive_ns; provider timestamp absent; accepted decision 54"})
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Normalized {
    pub identity: MarketIdentity,
    #[serde(with = "decimal")]
    pub source_ns: u64,
    #[serde(with = "decimal")]
    pub receive_ns: u64,
    #[serde(with = "decimal")]
    pub value_e18: i128,
    pub provider_time_ns: Option<String>,
    pub timestamp_basis: String,
    pub raw_sha256: String,
    pub metadata_evidence: Option<String>,
}
impl Normalized {
    pub fn semantic_key(&self) -> String {
        // HL has no sequence/timestamp; distinct receives cannot be proven duplicates.
        format!(
            "{}:{}:{}",
            self.identity.feed_id, self.source_ns, self.value_e18
        )
    }
    pub fn input(&self) -> Input {
        Input::Sample {
            market: self.identity.market,
            ts_ns: self.source_ns,
            value: self.value_e18,
            recv_ns: self.receive_ns,
            digest: [0; 32],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Issue {
    pub market: Option<u16>,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Normalization {
    pub adapter: String,
    pub samples: Vec<Normalized>,
    pub issues: Vec<Issue>,
    pub transport_gap: bool,
}
impl Normalization {
    fn empty() -> Self {
        Self {
            adapter: ADAPTER_VERSION.into(),
            samples: vec![],
            issues: vec![],
            transport_gap: false,
        }
    }
}
/// Accept decimal strings only, never JSON floating numbers or exponent notation.
/// More than 18 fractional digits are rejected rather than silently rounded.
pub fn decimal_e18(text: &str) -> Result<i128> {
    let parts: Vec<_> = text.split('.').collect();
    ensure!(
        parts.len() <= 2 && !parts[0].is_empty(),
        "invalid decimal price"
    );
    ensure!(
        parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())),
        "invalid decimal syntax"
    );
    let whole: i128 = parts[0].parse()?;
    let fraction = parts.get(1).copied().unwrap_or("");
    ensure!(fraction.len() <= 18, "price precision exceeds e18");
    let a = whole
        .checked_mul(1_000_000_000_000_000_000)
        .context("decimal overflow")?;
    let b = if fraction.is_empty() {
        0
    } else {
        fraction
            .parse::<i128>()?
            .checked_mul(10_i128.pow(18 - fraction.len() as u32))
            .context("decimal overflow")?
    };
    let value = a.checked_add(b).context("decimal overflow")?;
    ensure!(value > 0, "nonpositive price");
    Ok(value)
}
pub fn gmx_e18(min: &str, max: &str, decimals: u32) -> Result<i128> {
    ensure!(
        decimals <= 30
            && min.bytes().all(|c| c.is_ascii_digit())
            && max.bytes().all(|c| c.is_ascii_digit()),
        "invalid GMX scaling/number"
    );
    let min: u128 = min.parse()?;
    let max: u128 = max.parse()?;
    ensure!(min > 0 && max >= min, "invalid GMX price range");
    let sum = min.checked_add(max).context("GMX midpoint overflow")?;
    let value = if decimals <= 12 {
        sum / (2 * 10_u128.pow(12 - decimals))
    } else {
        sum.checked_mul(10_u128.pow(decimals - 12))
            .context("GMX scale overflow")?
            / 2
    };
    ensure!(value > 0, "price below e18 precision");
    Ok(i128::try_from(value)?)
}
#[derive(Clone, Debug)]
pub struct TokenMeta {
    pub decimals: u32,
    pub symbol: String,
}
pub fn token_metadata(record: &Recorded) -> Result<BTreeMap<String, TokenMeta>> {
    ensure!(
        runner::GMX_HOSTS
            .iter()
            .any(|host| record.capture.endpoint == format!("{host}/tokens")),
        "unapproved token metadata source"
    );
    let value = successful_json(record)?;
    let rows = value["tokens"]
        .as_array()
        .context("GMX tokens array missing")?;
    let mut tokens = BTreeMap::new();
    for row in rows {
        let address = row["address"]
            .as_str()
            .context("token address missing")?
            .to_ascii_lowercase();
        ensure!(
            address.starts_with("0x") && address.len() == 42 && hex::decode(&address[2..]).is_ok(),
            "invalid token address"
        );
        let symbol = row["symbol"]
            .as_str()
            .context("token symbol missing")?
            .to_owned();
        let decimals = u32::try_from(row["decimals"].as_u64().context("token decimals missing")?)?;
        ensure!(decimals <= 30, "unsupported token decimals");
        ensure!(
            tokens
                .insert(address, TokenMeta { decimals, symbol })
                .is_none(),
            "duplicate token address"
        );
    }
    Ok(tokens)
}
pub fn normalize(record: &Recorded, metadata: Option<&Recorded>) -> Result<Normalization> {
    let mut out = Normalization::empty();
    if matches!(
        record.capture.kind.as_str(),
        "session_start" | "disconnect" | "gap" | "clock_regression"
    ) {
        out.transport_gap = true;
        out.issues.push(Issue {
            market: None,
            reason: record.capture.kind.clone(),
        });
        return Ok(out);
    }
    if record.capture.kind == "control" {
        return Ok(out);
    }
    ensure!(
        record.capture.received_ns >= record.capture.started_ns,
        "receive clock regressed during transport"
    );
    let value = successful_json(record)?;
    if record.capture.endpoint.ends_with("/tokens") {
        token_metadata(record)?;
        return Ok(out);
    }
    let markets = catalog()?;
    if record.capture.endpoint.ends_with("/prices/tickers") {
        ensure!(
            runner::GMX_HOSTS
                .iter()
                .any(|host| record.capture.endpoint == format!("{host}/prices/tickers")),
            "unapproved ticker source"
        );
        let metadata = metadata.context("GMX token metadata evidence missing")?;
        let tokens = token_metadata(metadata)?;
        let rows = value.as_array().context("GMX tickers is not an array")?;
        for m in markets.iter().filter(|m| m.source == 2) {
            let matching: Vec<_> = rows
                .iter()
                .filter(|r| r["tokenSymbol"].as_str() == Some(&m.symbol))
                .collect();
            let sample = (|| -> Result<Normalized> {
                ensure!(matching.len() == 1, "launch ticker missing or ambiguous");
                let row = matching[0];
                let address = row["tokenAddress"]
                    .as_str()
                    .context("ticker token address")?
                    .to_ascii_lowercase();
                let token = tokens
                    .get(&address)
                    .context("ticker address missing from archived token catalog")?;
                ensure!(token.symbol == m.symbol, "ticker symbol/address mismatch");
                let updated = row["updatedAt"]
                    .as_u64()
                    .context("updatedAt must be integer milliseconds")?;
                ensure!(updated > 0, "zero provider timestamp");
                let source_ns = updated
                    .checked_mul(1_000_000)
                    .context("timestamp overflow")?;
                let value_e18 = gmx_e18(
                    row["minPrice"].as_str().context("minPrice string")?,
                    row["maxPrice"].as_str().context("maxPrice string")?,
                    token.decimals,
                )?;
                Ok(Normalized {
                    identity: m.clone(),
                    source_ns,
                    receive_ns: record.capture.received_ns,
                    value_e18,
                    provider_time_ns: Some(source_ns.to_string()),
                    timestamp_basis: "provider_updatedAt_ms".into(),
                    raw_sha256: record.capture.body_sha256.clone(),
                    metadata_evidence: Some(format!(
                        "capture:{}:sha256:{}",
                        metadata.seq, metadata.capture.body_sha256
                    )),
                })
            })();
            match sample {
                Ok(s) => out.samples.push(s),
                Err(e) => out.issues.push(Issue {
                    market: Some(m.market),
                    reason: e.to_string(),
                }),
            }
        }
    } else if record.capture.kind == "websocket" {
        ensure!(
            record.capture.endpoint == "wss://api.hyperliquid.xyz/ws",
            "unapproved WebSocket source"
        );
        if value["channel"] != "activeAssetCtx" {
            return Ok(out);
        }
        let symbol = value["data"]["coin"].as_str().context("HL coin missing")?;
        let m = markets
            .iter()
            .find(|m| m.source == 4 && m.symbol == symbol)
            .context("unconfigured HL asset")?;
        let price = value["data"]["ctx"]["oraclePx"]
            .as_str()
            .context("oraclePx must be exact decimal string")?;
        out.samples.push(hl_sample(m, price, record)?);
    } else if record.capture.endpoint == "https://api.hyperliquid.xyz/info" {
        ensure!(
            record.capture.request == json!({"type":"metaAndAssetCtxs","dex":"xyz"}),
            "unapproved HL request"
        );
        let universe = value[0]["universe"].as_array().context("HL universe")?;
        let contexts = value[1].as_array().context("HL contexts")?;
        ensure!(
            universe.len() == contexts.len(),
            "HL context alignment mismatch"
        );
        for m in markets.iter().filter(|m| m.source == 4) {
            let matches: Vec<_> = universe
                .iter()
                .enumerate()
                .filter(|(_, u)| u["name"].as_str() == Some(&m.symbol))
                .collect();
            let sample = (|| -> Result<Normalized> {
                ensure!(matches.len() == 1, "HL launch asset missing/ambiguous");
                let i = matches[0].0;
                hl_sample(
                    m,
                    contexts[i]["oraclePx"]
                        .as_str()
                        .context("oraclePx decimal string")?,
                    record,
                )
            })();
            match sample {
                Ok(s) => out.samples.push(s),
                Err(e) => out.issues.push(Issue {
                    market: Some(m.market),
                    reason: e.to_string(),
                }),
            }
        }
    } else {
        bail!("unsupported provider capture endpoint")
    }
    Ok(out)
}
fn hl_sample(m: &MarketIdentity, price: &str, record: &Recorded) -> Result<Normalized> {
    Ok(Normalized {
        identity: m.clone(),
        source_ns: record.capture.received_ns,
        receive_ns: record.capture.received_ns,
        value_e18: decimal_e18(price)?,
        provider_time_ns: None,
        timestamp_basis: "receive_time_decision_54_provider_time_absent".into(),
        raw_sha256: record.capture.body_sha256.clone(),
        metadata_evidence: None,
    })
}
/// Resume immutable raw captures in their SQL order. Parse errors are durable
/// results, not silently skipped frames. Normalized storage never drives trading.
pub async fn normalize_pending(archive: &Archive, stream: &str) -> Result<i64> {
    loop {
        let (cursor, count) = normalize_batch(archive, stream, 64).await?;
        if count < 64 {
            return Ok(cursor);
        }
    }
}
pub async fn normalize_batch(
    archive: &Archive,
    stream: &str,
    limit: usize,
) -> Result<(i64, usize)> {
    ensure!((1..=256).contains(&limit), "normalization batch limit");
    let mut through = 0;
    for count in 0..limit {
        let mut tx = archive.store.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        let row=sqlx::query("SELECT normalized_through,next_seq,policy FROM observation_streams WHERE stream=$1 FOR UPDATE").bind(stream).fetch_one(&mut *tx).await?;
        setl8_observation::lease::check(&mut tx, stream, archive.fence.as_ref()).await?;
        ensure!(
            row.get::<Value, _>("policy")["version"] == ADAPTER_VERSION,
            "normalizer policy mismatch"
        );
        let cursor: i64 = row.get("normalized_through");
        let next: i64 = row.get("next_seq");
        if cursor + 1 >= next {
            tx.commit().await?;
            return Ok((through.max(cursor), count));
        }
        let record = Archive::get_in(&mut tx, stream, cursor + 1).await?;
        let metadata_seq:Option<i64>=sqlx::query_scalar("SELECT max(capture_seq) FROM raw_observations WHERE stream=$1 AND capture_seq<$2 AND envelope->>'endpoint' LIKE '%/tokens' AND envelope->>'status'='200'")
            .bind(stream).bind(cursor+1).fetch_one(&mut *tx).await?;
        let metadata = if let Some(seq) = metadata_seq {
            Some(Archive::get_in(&mut tx, stream, seq).await?)
        } else {
            None
        };
        let result = normalize(&record, metadata.as_ref()).unwrap_or_else(|e| Normalization {
            adapter: ADAPTER_VERSION.into(),
            samples: vec![],
            issues: vec![Issue {
                market: None,
                reason: format!("{e:#}"),
            }],
            transport_gap: true,
        });
        sqlx::query(
            "INSERT INTO normalization_results(stream,capture_seq,result) VALUES($1,$2,$3)",
        )
        .bind(stream)
        .bind(record.seq)
        .bind(serde_json::to_value(&result)?)
        .execute(&mut *tx)
        .await?;
        for sample in &result.samples {
            sqlx::query("INSERT INTO market_samples(stream,capture_seq,market,semantic_key,normalized) VALUES($1,$2,$3,$4,$5) ON CONFLICT(stream,market,semantic_key) DO NOTHING")
                .bind(stream).bind(record.seq).bind(i32::from(sample.identity.market)).bind(sample.semantic_key()).bind(serde_json::to_value(sample)?).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE observation_streams SET normalized_through=$2 WHERE stream=$1")
            .bind(stream)
            .bind(record.seq)
            .execute(&mut *tx)
            .await?;
        setl8_observation::lease::check(&mut tx, stream, archive.fence.as_ref()).await?;
        tx.commit().await?;
        through = record.seq;
    }
    Ok((through, limit))
}
pub fn backoff_ms(failures: u32, retry_after: Option<&str>) -> u64 {
    if let Some(seconds) = retry_after.and_then(|s| s.parse::<u64>().ok()) {
        return seconds.saturating_mul(1000).clamp(1000, 300_000);
    }
    1000_u64
        .saturating_mul(1_u64 << failures.min(8))
        .min(300_000)
}

/// Recording measurements only. No window or trading policy is inferred from this report.
pub async fn measurements(archive: &Archive, stream: &str) -> Result<Value> {
    let values: Vec<Value> = sqlx::query_scalar(
        "SELECT result FROM normalization_results WHERE stream=$1 ORDER BY capture_seq",
    )
    .bind(stream)
    .fetch_all(archive.store.pool())
    .await?;
    let mut last: BTreeMap<u16, (u64, i128)> = BTreeMap::new();
    let mut global = 0;
    let mut issues = 0;
    let mut gaps = 0;
    let mut samples = 0;
    let mut regressions = 0;
    let mut repeated = 0;
    let mut conflicts = 0;
    let mut cross_late = 0;
    let mut receipt_lag = Vec::new();
    let mut provider_absent = 0;
    for value in values {
        let r: Normalization = serde_json::from_value(value)?;
        issues += r.issues.len();
        gaps += usize::from(r.transport_gap);
        for s in r.samples {
            samples += 1;
            let second = s.source_ns / 1_000_000_000;
            if second < global {
                cross_late += 1;
            }
            global = global.max(second);
            if s.provider_time_ns.is_some() {
                receipt_lag.push(i128::from(s.receive_ns) - i128::from(s.source_ns));
            } else {
                provider_absent += 1;
            }
            if let Some((time, price)) = last.get(&s.identity.market) {
                if s.source_ns < *time {
                    regressions += 1;
                }
                if s.source_ns == *time {
                    if s.value_e18 == *price {
                        repeated += 1;
                    } else {
                        conflicts += 1;
                    }
                }
            }
            last.insert(s.identity.market, (s.source_ns, s.value_e18));
        }
    }
    receipt_lag.sort();
    Ok(
        json!({"stream":stream,"samples":samples,"markets_seen":last.len(),"issues":issues,"transport_gap_records":gaps,
        "provider_timestamp_regressions":regressions,"same_timestamp_same_price":repeated,"same_timestamp_price_conflicts":conflicts,
        "cross_market_source_second_regressions":cross_late,"provider_timestamp_absent":provider_absent,
        "provider_receipt_lag_p50_ns":receipt_lag.get(receipt_lag.len()/2).map(ToString::to_string),"provider_receipt_lag_p95_ns":receipt_lag.get(receipt_lag.len()*95/100).map(ToString::to_string),
        "live_admission":"disabled","production_reorder_window_ns":null,"scope":"captured data only; not a full-session feed-quality/capacity certification"}),
    )
}
