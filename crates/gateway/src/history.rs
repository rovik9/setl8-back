//! Pure bounded chart reads over existing immutable observations. No trading admission.
use crate::{
    auth,
    error::{ApiError, ApiResult},
    reads, App,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_ingestion::{MarketIdentity, Normalized};
use sqlx::Row;
use std::collections::BTreeMap;

pub const MAX_SAMPLES: usize = 10_000;
pub const MAX_RECEIPTS: usize = 5_000;
pub const MAX_BUCKETS: u64 = 2_000;
const SECOND: u64 = 1_000_000_000;
const MAX_RANGE: u64 = 7 * 86400 * SECOND;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    pub stream: String,
    pub from_ns: String,
    pub to_ns: String,
    pub interval_s: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
struct Scope {
    format: &'static str,
    kind: &'static str,
    stream: String,
    market: u16,
    from_ns: u64,
    to_ns: u64,
    interval_s: Option<u64>,
}
#[derive(Debug)]
struct Request {
    scope: Scope,
    limit: usize,
    cursor: Option<Cursor>,
}
fn unsigned(s: &str) -> ApiResult<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::invalid());
    }
    s.parse().map_err(|_| ApiError::invalid())
}
fn work_limit() -> ApiError {
    ApiError(
        StatusCode::UNPROCESSABLE_ENTITY,
        "history_work_limit",
        "Reduce the time range; total chart work exceeds the documented bound",
    )
}
fn corrupt() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "recorded_data_unavailable",
        "Recorded history does not match its declared normalization contract",
    )
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Cutoff {
    feed_id: String,
    policy_sha256: String,
    normalized_through: i64,
    raw_capture_through: i64,
    normalized_anchor: Option<String>,
    raw_anchor: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u8,
    scope_sha256: String,
    cutoff: Cutoff,
    next: usize,
}
impl Request {
    fn parse(query: HistoryQuery, market: u16, kind: &'static str) -> ApiResult<Self> {
        reads::name(&query.stream)?;
        let from = unsigned(&query.from_ns)?;
        let to = unsigned(&query.to_ns)?;
        if to <= from {
            return Err(ApiError::invalid());
        }
        if to - from > MAX_RANGE {
            return Err(work_limit());
        }
        let interval = if kind == "candles" {
            let n = unsigned(query.interval_s.as_deref().ok_or_else(ApiError::invalid)?)?;
            if ![1, 60, 300, 900, 3600].contains(&n) {
                return Err(ApiError::invalid());
            }
            let width = n * SECOND;
            if (to - 1) / width - from / width + 1 > MAX_BUCKETS {
                return Err(work_limit());
            }
            Some(n)
        } else {
            if query.interval_s.is_some() {
                return Err(ApiError::invalid());
            }
            None
        };
        let limit = unsigned(query.limit.as_deref().unwrap_or("100"))?;
        if !(1..=100).contains(&limit) {
            return Err(ApiError::invalid());
        }
        let scope = Scope {
            format: "setl8-recorded-market-history-v1",
            kind,
            stream: query.stream,
            market,
            from_ns: from,
            to_ns: to,
            interval_s: interval,
        };
        let cursor = if let Some(c) = query.cursor {
            if c.len() > 2048 || c.is_empty() {
                return Err(ApiError::invalid());
            }
            let bytes = hex::decode(&c).map_err(|_| ApiError::invalid())?;
            let cursor: Cursor = serde_json::from_slice(&bytes).map_err(|_| ApiError::invalid())?;
            if cursor.version != 1
                || cursor.scope_sha256
                    != digest(&serde_json::to_vec(&scope).map_err(|_| corrupt())?)
                || cursor.next > MAX_SAMPLES
            {
                return Err(ApiError::invalid());
            }
            Some(cursor)
        } else {
            None
        };
        Ok(Self {
            scope,
            limit: limit as usize,
            cursor,
        })
    }
}
#[derive(Clone, Debug)]
struct Observation {
    capture: i64,
    key: String,
    sample: Normalized,
    raw_sha256: String,
    envelope_sha256: String,
    endpoint: String,
    transport: String,
}
impl Observation {
    fn reference(&self) -> Value {
        json!({"capture_seq":self.capture.to_string(),"semantic_key":self.key,"source_ns":self.sample.source_ns.to_string(),"receive_ns":self.sample.receive_ns.to_string(),"provider_time_ns":self.sample.provider_time_ns,"timestamp_basis":self.sample.timestamp_basis,"metadata_evidence":self.sample.metadata_evidence,"raw_sha256":self.raw_sha256,"envelope_sha256":self.envelope_sha256})
    }
    fn json(&self) -> Value {
        json!({"reference":self.reference(),"observation":self.sample,"endpoint":self.endpoint,"transport_kind":self.transport})
    }
}
fn sorted(samples: &mut [Observation]) {
    samples.sort_by(|a, b| {
        (a.sample.source_ns, a.capture, &a.key).cmp(&(b.sample.source_ns, b.capture, &b.key))
    });
}
fn candles(samples: &[Observation], scope: &Scope) -> Vec<Value> {
    let width = scope.interval_s.unwrap() * SECOND;
    let mut groups: BTreeMap<u64, Vec<&Observation>> = BTreeMap::new();
    for s in samples {
        groups
            .entry(s.sample.source_ns / width * width)
            .or_default()
            .push(s);
    }
    groups.into_iter().map(|(start,rows)|{
        // Compute in u128 so the exclusive end of the last u64 timestamp bucket
        // remains exact even when it exceeds u64::MAX.
        let end=u128::from(start)+u128::from(width);
        let first=rows[0];let last=rows[rows.len()-1];let mut high=first;let mut low=first;
        for s in &rows {
            if s.sample.value_e18>high.sample.value_e18 { high=s; }
            if s.sample.value_e18<low.sample.value_e18 { low=s; }
        }
        let sample_from=scope.from_ns.max(start);let sample_to=u128::from(scope.to_ns).min(end);
        json!({"bucket_start_ns":start.to_string(),"bucket_end_ns":end.to_string(),"sample_from_ns":sample_from.to_string(),"sample_to_ns":sample_to.to_string(),"range_clipped":u128::from(sample_from)!=u128::from(start) || sample_to!=end,"open_e18":first.sample.value_e18.to_string(),"high_e18":high.sample.value_e18.to_string(),"low_e18":low.sample.value_e18.to_string(),"close_e18":last.sample.value_e18.to_string(),"sample_count":rows.len().to_string(),"provider_time_absent_count":rows.iter().filter(|s|s.sample.provider_time_ns.is_none()).count().to_string(),"open_ref":first.reference(),"high_ref":high.reference(),"low_ref":low.reference(),"close_ref":last.reference(),"finalized":false})
    }).collect()
}
async fn anchor(tx: &mut reads::Tx<'_>, stream: &str, n: i64) -> ApiResult<Option<String>> {
    if n == 0 {
        return Ok(None);
    }
    sqlx::query_scalar(
        "SELECT envelope_sha256 FROM raw_observations WHERE stream=$1 AND capture_seq=$2",
    )
    .bind(stream)
    .bind(n)
    .fetch_optional(&mut **tx)
    .await?
    .map(Some)
    .ok_or_else(ApiError::resync)
}
async fn cutoffs(tx: &mut reads::Tx<'_>, request: &Request) -> ApiResult<(Cutoff, Value)> {
    let r=sqlx::query("SELECT policy,next_seq-1 AS raw,normalized_through FROM observation_streams WHERE stream=$1 AND kind='market_data'").bind(&request.scope.stream).fetch_optional(&mut **tx).await?.ok_or_else(ApiError::missing)?;
    let policy: Value = r.get("policy");
    if policy["version"] != setl8_ingestion::ADAPTER_VERSION
        || !matches!(
            policy["purpose"].as_str(),
            Some("live_record_only" | "synthetic_test")
        )
    {
        return Err(corrupt());
    }
    let feed: String =
        sqlx::query_scalar("SELECT feed_id FROM read_revision_clock WHERE singleton")
            .fetch_one(&mut **tx)
            .await?;
    let n: i64 = r.get("normalized_through");
    let raw: i64 = r.get("raw");
    let hash = digest(&serde_json::to_vec(&policy).map_err(|_| corrupt())?);
    let cutoff = if let Some(cursor) = &request.cursor {
        let c = &cursor.cutoff;
        if c.feed_id != feed || c.policy_sha256 != hash {
            return Err(ApiError::resync());
        }
        if c.normalized_through < 0 || c.raw_capture_through < c.normalized_through {
            return Err(ApiError::invalid());
        }
        if c.normalized_through > n || c.raw_capture_through > raw {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "history_cutoff_ahead",
                "Recorded cutoff is ahead of this database; fetch a fresh history range",
            ));
        }
        if anchor(tx, &request.scope.stream, c.normalized_through).await? != c.normalized_anchor
            || anchor(tx, &request.scope.stream, c.raw_capture_through).await? != c.raw_anchor
        {
            return Err(ApiError::resync());
        }
        c.clone()
    } else {
        Cutoff {
            feed_id: feed,
            policy_sha256: hash,
            normalized_through: n,
            raw_capture_through: raw,
            normalized_anchor: anchor(tx, &request.scope.stream, n).await?,
            raw_anchor: anchor(tx, &request.scope.stream, raw).await?,
        }
    };
    Ok((cutoff, policy))
}
async fn observations(
    tx: &mut reads::Tx<'_>,
    request: &Request,
    cutoff: &Cutoff,
    identity: &MarketIdentity,
) -> ApiResult<Vec<Observation>> {
    let s = &request.scope;
    let rows=sqlx::query("SELECT s.capture_seq,s.semantic_key,s.normalized,r.body_sha256,r.envelope_sha256,r.envelope->>'endpoint' AS endpoint,r.envelope->>'kind' AS transport FROM market_samples s JOIN raw_observations r USING(stream,capture_seq) WHERE s.stream=$1 AND s.market=$2 AND (s.normalized->>'source_ns')::numeric>=$3::numeric AND (s.normalized->>'source_ns')::numeric<$4::numeric AND s.capture_seq<=$5 ORDER BY (s.normalized->>'source_ns')::numeric,s.capture_seq,s.semantic_key COLLATE \"C\" LIMIT 10001")
        .bind(&s.stream).bind(i32::from(s.market)).bind(s.from_ns.to_string()).bind(s.to_ns.to_string()).bind(cutoff.normalized_through).fetch_all(&mut **tx).await?;
    if rows.len() > MAX_SAMPLES {
        return Err(work_limit());
    }
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let sample: Normalized =
            serde_json::from_value(row.get("normalized")).map_err(|_| corrupt())?;
        let key: String = row.get("semantic_key");
        let raw_sha256: String = row.get("body_sha256");
        if sample.identity != *identity
            || sample.semantic_key() != key
            || sample.raw_sha256 != raw_sha256
            || sample.value_e18 <= 0
        {
            return Err(corrupt());
        }
        result.push(Observation {
            capture: row.get("capture_seq"),
            key,
            sample,
            raw_sha256,
            envelope_sha256: row.get("envelope_sha256"),
            endpoint: row.get("endpoint"),
            transport: row.get("transport"),
        });
    }
    sorted(&mut result);
    Ok(result)
}
// Receive-window coverage is intentionally independent of the source/chart axis.
async fn diagnostics(
    tx: &mut reads::Tx<'_>,
    request: &Request,
    cutoff: &Cutoff,
) -> ApiResult<Value> {
    let s = &request.scope;
    let mut rows=sqlx::query("SELECT r.capture_seq,r.envelope->>'kind' AS capture_kind,r.envelope->>'received_ns' AS receive_ns,r.body_sha256,r.envelope_sha256,n.capture_seq IS NOT NULL AS normalized,COALESCE((n.result->>'transport_gap')::boolean,false) AS gap,EXISTS(SELECT 1 FROM jsonb_array_elements(n.result->'issues') issue WHERE issue->>'market' IS NULL OR issue->>'market'=$2::integer::text) AS issue,p.sample,m.capture_seq AS retained_capture FROM raw_observations r LEFT JOIN normalization_results n ON n.stream=r.stream AND n.capture_seq=r.capture_seq AND n.capture_seq<=$5 LEFT JOIN LATERAL(SELECT sample FROM jsonb_array_elements(n.result->'samples') sample WHERE sample->'identity'->>'market'=$2::integer::text LIMIT 1) p ON true LEFT JOIN market_samples m ON m.stream=r.stream AND m.market=$2 AND m.semantic_key=(p.sample->'identity'->>'feed_id')||':'||(p.sample->>'source_ns')||':'||(p.sample->>'value_e18') AND m.capture_seq<=$5 WHERE r.stream=$1 AND (r.envelope->>'received_ns')::numeric>=$3::numeric AND (r.envelope->>'received_ns')::numeric<$4::numeric AND r.capture_seq<=$6 ORDER BY (r.envelope->>'received_ns')::numeric,r.capture_seq LIMIT 5001")
        .bind(&s.stream).bind(i32::from(s.market)).bind(s.from_ns.to_string()).bind(s.to_ns.to_string()).bind(cutoff.normalized_through).bind(cutoff.raw_capture_through).fetch_all(&mut **tx).await?;
    let scan_complete = rows.len() <= MAX_RECEIPTS;
    rows.truncate(MAX_RECEIPTS);
    let inspected_through=rows.last().map(|r|json!({"receive_ns":r.get::<String,_>("receive_ns"),"capture_seq":r.get::<i64,_>("capture_seq").to_string()}));
    let mut normalized = 0usize;
    let mut candidates = 0usize;
    let mut duplicates = 0usize;
    let mut gaps = 0usize;
    let mut issues = 0usize;
    let mut evidence = Vec::new();
    let mut evidence_count = 0usize;
    for row in &rows {
        let done: bool = row.get("normalized");
        normalized += usize::from(done);
        let gap: bool = row.get("gap");
        let issue: bool = row.get("issue");
        gaps += usize::from(gap);
        issues += usize::from(issue);
        let candidate: Option<Value> = row.get("sample");
        let capture: i64 = row.get("capture_seq");
        let retained: Option<i64> = row.get("retained_capture");
        let duplicate = candidate.is_some() && retained.is_some_and(|n| n != capture);
        candidates += usize::from(candidate.is_some());
        duplicates += usize::from(duplicate);
        if gap || issue || duplicate || !done {
            evidence_count += 1;
            if evidence.len() < 32 {
                evidence.push(json!({"capture_seq":capture.to_string(),"receive_ns":row.get::<String,_>("receive_ns"),"capture_kind":row.get::<String,_>("capture_kind"),"raw_sha256":row.get::<String,_>("body_sha256"),"envelope_sha256":row.get::<String,_>("envelope_sha256"),"transport_gap":gap,"market_or_global_issue":issue,"pending_normalization":!done,"semantic_duplicate":duplicate,"retained_capture_seq":retained.map(|n|n.to_string())}));
            }
        }
    }
    Ok(
        json!({"axis":"receive_ns","counts_scope":"inspected_receive_order_prefix","scan_complete":scan_complete,"uninspected_receipt_count":if scan_complete{Some("0")}else{None},"inspected_through":inspected_through,"from_ns":s.from_ns.to_string(),"to_ns":s.to_ns.to_string(),"raw_receipts":rows.len().to_string(),"normalized_receipts":normalized.to_string(),"pending_receipts":(rows.len()-normalized).to_string(),"market_candidates_including_duplicates":candidates.to_string(),"semantic_duplicate_candidates":duplicates.to_string(),"transport_gap_receipts":gaps.to_string(),"market_or_global_issue_receipts":issues.to_string(),"evidence":evidence,"omitted_inspected_evidence_count":(evidence_count-evidence.len()).to_string(),"meaning":"receive-window diagnostics, not provider-time coverage or additional chart samples"}),
    )
}
pub async fn history(
    State(app): State<App>,
    headers: HeaderMap,
    Path(market): Path<u16>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    serve(app, headers, market, query, "observations").await
}
pub async fn chart_candles(
    State(app): State<App>,
    headers: HeaderMap,
    Path(market): Path<u16>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    serve(app, headers, market, query, "candles").await
}
fn encode_cursor(scope: &Scope, cutoff: &Cutoff, next: usize) -> ApiResult<String> {
    Ok(hex::encode(
        serde_json::to_vec(&Cursor {
            version: 1,
            scope_sha256: digest(&serde_json::to_vec(scope).map_err(|_| corrupt())?),
            cutoff: cutoff.clone(),
            next,
        })
        .map_err(|_| corrupt())?,
    ))
}
async fn serve(
    app: App,
    headers: HeaderMap,
    market: u16,
    query: HistoryQuery,
    kind: &'static str,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    let request = Request::parse(query, market, kind)?;
    let identity = setl8_ingestion::catalog()?
        .into_iter()
        .find(|m| m.market == market)
        .ok_or_else(ApiError::missing)?;
    let mut tx = reads::transaction(&app).await?;
    let (cutoff, policy) = cutoffs(&mut tx, &request).await?;
    let samples = observations(&mut tx, &request, &cutoff, &identity).await?;
    let diagnostic = diagnostics(&mut tx, &request, &cutoff).await?;
    let values = if kind == "candles" {
        candles(&samples, &request.scope)
    } else {
        samples.iter().map(Observation::json).collect()
    };
    let offset = request.cursor.as_ref().map_or(0, |c| c.next);
    if request.cursor.is_some() && offset >= values.len() && offset != 0 {
        return Err(ApiError::invalid());
    }
    let end = (offset + request.limit).min(values.len());
    let has_more = end < values.len();
    let cursor = if has_more {
        Some(encode_cursor(&request.scope, &cutoff, end)?)
    } else {
        None
    };
    let mut observation_scope = request.scope.clone();
    observation_scope.kind = "observations";
    observation_scope.interval_s = None;
    let observation_cursor = encode_cursor(&observation_scope, &cutoff, 0)?;
    tx.commit().await?;
    auth::session_live(&app, &id).await?;
    Ok(reads::response(
        json!({"api_version":"1","history_version":"1","format":"setl8-recorded-market-history-v1","kind":kind,"stream":request.scope.stream,"identity":identity,"purpose":policy["purpose"],"chart_time_field":"source_ns","timestamp_basis":if identity.source==2{"provider_updatedAt_ms"}else{"receive_time_decision_54_provider_time_absent"},"from_ns":request.scope.from_ns.to_string(),"to_ns":request.scope.to_ns.to_string(),"interval_s":request.scope.interval_s.map(|n|n.to_string()),"cutoff":cutoff,"rows":&values[offset..end],"next_cursor":cursor,"observation_cursor":observation_cursor,"has_more":has_more,"range_point_count":values.len().to_string(),"distinct_samples_in_range":samples.len().to_string(),"first_sample_ref":samples.first().map(Observation::reference),"last_sample_ref":samples.last().map(Observation::reference),"receive_window_diagnostics":diagnostic,"coverage":{"complete":false,"receive_diagnostics_truncated":diagnostic["scan_complete"]==false,"missing_intervals":"unknown; absent buckets contain no stored distinct sample, not proof of no provider updates","deduplication":"existing immutable market_samples semantics; raw/normalization receipts retained","normalized_backlog_at_cutoff":(cutoff.raw_capture_through-cutoff.normalized_through).to_string(),"later_data_may_change_prior_candles":true},"recording_only":true,"executable_quote":false,"finalized":false,"live_admission":"disabled","production_reorder_window_ns":null}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(time: u64, price: i128, capture: i64, key: &str) -> Observation {
        let identity = setl8_ingestion::catalog().unwrap().remove(0);
        Observation {
            capture,
            key: key.into(),
            sample: Normalized {
                identity,
                source_ns: time,
                receive_ns: time,
                provider_time_ns: Some(time.to_string()),
                timestamp_basis: "provider_updatedAt_ms".into(),
                value_e18: price,
                raw_sha256: "a".repeat(64),
                metadata_evidence: None,
            },
            raw_sha256: "a".repeat(64),
            envelope_sha256: "b".repeat(64),
            endpoint: "synthetic".into(),
            transport: "fixture".into(),
        }
    }
    fn scope(from: u64, to: u64, interval: u64) -> Scope {
        Scope {
            format: "setl8-recorded-market-history-v1",
            kind: "candles",
            stream: "fixture".into(),
            market: 0,
            from_ns: from,
            to_ns: to,
            interval_s: Some(interval),
        }
    }
    #[test]
    fn exact_extrema_order_ties_and_empty_buckets() {
        let base = 100_123_456_789_012_345_678i128;
        let mut input = vec![
            sample(3 * SECOND, base + 50, 5, "last"),
            sample(SECOND + 2, base + 99, 3, "z"),
            sample(SECOND + 2, base + 99, 3, "a"),
            sample(SECOND, base, 8, "later-capture"),
            sample(SECOND, base - 1, 2, "early-capture"),
        ];
        sorted(&mut input);
        let result = candles(&input, &scope(SECOND, 4 * SECOND, 1));
        assert_eq!(result.len(), 2);
        assert_eq!(result[0]["open_e18"], (base - 1).to_string());
        assert_eq!(result[0]["close_e18"], (base + 99).to_string());
        assert_eq!(result[0]["high_ref"]["semantic_key"], "a");
        assert_eq!(result[0]["low_e18"], (base - 1).to_string());
        assert_eq!(result[1]["bucket_start_ns"], (3 * SECOND).to_string());
        assert_eq!(result[0]["finalized"], false);
        assert!(candles(&[], &scope(0, SECOND, 1)).is_empty());
    }
    #[test]
    fn partial_buckets_missing_provider_time_and_u64_boundary() {
        let mut s = sample(SECOND + 1, 1, 1, "one");
        s.sample.provider_time_ns = None;
        let rows = candles(&[s], &scope(SECOND + 1, 2 * SECOND - 1, 1));
        assert_eq!(rows[0]["range_clipped"], true);
        assert_eq!(rows[0]["provider_time_absent_count"], "1");
        assert_eq!(rows[0]["sample_from_ns"], (SECOND + 1).to_string());
        let rows = candles(
            &[sample(u64::MAX - 1, 1, 1, "max")],
            &scope(u64::MAX - 2, u64::MAX, 3600),
        );
        assert!(
            rows[0]["bucket_end_ns"]
                .as_str()
                .unwrap()
                .parse::<u128>()
                .unwrap()
                > u128::from(u64::MAX)
        );
    }
    #[test]
    fn range_interval_cursor_scope_and_work_limits() {
        let q = |from: &str, to: &str, interval: Option<&str>| HistoryQuery {
            stream: "fixture".into(),
            from_ns: from.into(),
            to_ns: to.into(),
            interval_s: interval.map(str::to_owned),
            limit: None,
            cursor: None,
        };
        assert!(Request::parse(q("1", "1", Some("60")), 0, "candles").is_err());
        assert!(Request::parse(q("1", "2", Some("7")), 0, "candles").is_err());
        assert!(Request::parse(q("1", "2", Some("60")), 0, "observations").is_err());
        assert!(Request::parse(
            q("0", &(MAX_RANGE + 1).to_string(), None),
            0,
            "observations"
        )
        .is_err());
        assert!(Request::parse(
            q("0", &(2001 * SECOND).to_string(), Some("1")),
            0,
            "candles"
        )
        .is_err());
        let mut query = q("1", "2", None);
        query.cursor = Some("a".repeat(2049));
        assert!(Request::parse(query, 0, "observations").is_err());
        assert!(unsigned("9007199254740993").is_ok());
        assert!(unsigned("1e9").is_err());
        assert!(unsigned("-1").is_err());
    }
}
