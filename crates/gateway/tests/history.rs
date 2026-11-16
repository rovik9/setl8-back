//! Disposable-cluster HTTP fixtures only. No live provider, chain or source writes.
#[path = "../../../tools/test_database.rs"]
mod test_database;
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use reqwest::{Client, Response};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_gateway::{auth, router};
use setl8_ingestion::{catalog, normalize_pending, recording_policy, MarketIdentity};
use setl8_observation::{Archive, Capture, Recorded};
use setl8_storage::Store;
use std::time::Duration;
const T: u64 = 1_791_813_600_000_000_000;
const SECOND: u64 = 1_000_000_000;
const PRICE: i128 = 100_123_456_789_012_345_678;
struct Web {
    url: String,
    client: Client,
    cookie: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Web {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Web {
    async fn new(store: Store) -> Self {
        assert_eq!(
            std::env::var("SETL8_ISOLATED_TESTS").as_deref(),
            Ok("milestone5")
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, router(store)).await.unwrap() });
        let client = Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap();
        let key = SigningKey::generate(&mut OsRng);
        let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
        let post = |path: &str, body: &Value, cookie: Option<&str>| {
            let r = client
                .post(format!("{url}{path}"))
                .header("host", "127.0.0.1:8788")
                .header("origin", "http://127.0.0.1:5173")
                .json(body);
            if let Some(c) = cookie {
                r.header("cookie", c)
            } else {
                r
            }
        };
        let response = post("/v1/auth/challenge", &json!({"wallet":wallet}), None)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let binding = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let c: Value = response.json().await.unwrap();
        let body = json!({"challenge_id":c["challenge_id"],"wallet":wallet,"message":c["message"],"signature_hex":hex::encode(key.sign(c["message"].as_str().unwrap().as_bytes()).to_bytes())});
        let response = post("/v1/auth/login", &body, Some(&binding))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let cookie = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|h| h.to_str().unwrap())
            .find(|h| h.starts_with(auth::SESSION_COOKIE))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        Self {
            url,
            client,
            cookie,
            task,
        }
    }
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.url))
            .header("host", "127.0.0.1:8788")
            .header("origin", "http://127.0.0.1:5173")
            .header("cookie", &self.cookie)
    }
    async fn read(&self, path: &str, status: u16) -> Value {
        let r = self.get(path).send().await.unwrap();
        decode(r, status).await
    }
}
async fn decode(r: Response, status: u16) -> Value {
    assert_eq!(r.status().as_u16(), status, "{}", r.url());
    r.json().await.unwrap()
}
async fn db() -> Store {
    assert_eq!(
        std::env::var("SETL8_ISOLATED_TESTS").as_deref(),
        Ok("milestone5")
    );
    test_database::store().await
}
fn stream() -> String {
    format!("m5-{}", auth::random_hex().unwrap())
}
fn gmx() -> MarketIdentity {
    catalog()
        .unwrap()
        .into_iter()
        .find(|m| m.source == 2)
        .unwrap()
}
fn hl() -> MarketIdentity {
    catalog()
        .unwrap()
        .into_iter()
        .find(|m| m.source == 4)
        .unwrap()
}
async fn record(
    a: &Archive,
    stream: &str,
    key: &str,
    kind: &str,
    endpoint: &str,
    time: u64,
    body: Value,
) -> i64 {
    let bytes = serde_json::to_vec(&body).unwrap();
    let capture = Capture {
        kind: kind.into(),
        endpoint: endpoint.into(),
        request: json!({"synthetic_fixture":true,"milestone":5}),
        started_ns: time,
        received_ns: time,
        status: if kind == "http" { Some(200) } else { None },
        headers: json!({}),
        body_sha256: digest(&bytes),
        transport_error: None,
    };
    a.record(stream, key, &capture, &bytes).await.unwrap()
}
async fn metadata(a: &Archive, s: &str) {
    record(a,s,"metadata","http","https://arbitrum-api.gmxinfra.io/tokens",T,json!({"tokens":catalog().unwrap().iter().filter(|m|m.source==2).map(|m|json!({"address":format!("0x{:040x}",m.market+1),"symbol":m.symbol,"decimals":8})).collect::<Vec<_>>()})).await;
}
async fn tick(a: &Archive, s: &str, key: &str, source: u64, receive: u64, price: i128) {
    let raw = (price * 10_000).to_string();
    record(a,s,key,"http","https://arbitrum-api.gmxinfra.io/prices/tickers",receive,json!(catalog().unwrap().iter().filter(|m|m.source==2).map(|m|json!({"tokenAddress":format!("0x{:040x}",m.market+1),"tokenSymbol":m.symbol,"minPrice":raw,"maxPrice":raw,"updatedAt":source/1_000_000})).collect::<Vec<_>>())).await;
}
async fn frame(a: &Archive, s: &str, key: &str, time: u64, price: &str) {
    record(
        a,
        s,
        key,
        "websocket",
        "wss://api.hyperliquid.xyz/ws",
        time,
        json!({"channel":"activeAssetCtx","data":{"coin":hl().symbol,"ctx":{"oraclePx":price}}}),
    )
    .await;
}
fn path(kind: &str, market: u16, s: &str, from: u64, to: u64, extra: &str) -> String {
    format!("/v1/markets/{market}/{kind}?stream={s}&from_ns={from}&to_ns={to}{extra}")
}
fn evidence(name: &str, value: Value) {
    let root = std::path::PathBuf::from(std::env::var_os("SETL8_TEST_ARTIFACT_ROOT").unwrap());
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(name), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}
#[tokio::test]
#[ignore = "only newly created milestone5 disposable cluster"]
async fn exact_http_history_candles_cutoffs_and_coverage() {
    let store = db().await;
    let a = Archive::new(store.clone());
    let s = stream();
    a.register(&s, "market_data", &recording_policy("synthetic_test"))
        .await
        .unwrap();
    metadata(&a, &s).await;
    tick(
        &a,
        &s,
        "late-first",
        T + 61 * SECOND,
        T + 120 * SECOND,
        PRICE + 7,
    )
    .await;
    tick(&a, &s, "earlier", T + SECOND, T + 121 * SECOND, PRICE + 3).await;
    tick(&a, &s, "tie", T + SECOND, T + 122 * SECOND, PRICE + 9).await;
    tick(
        &a,
        &s,
        "low-last",
        T + 20 * SECOND,
        T + 123 * SECOND,
        PRICE - 1,
    )
    .await;
    tick(&a, &s, "duplicate", T + SECOND, T + 124 * SECOND, PRICE + 3).await;
    record(
        &a,
        &s,
        "gap",
        "gap",
        "internal:synthetic",
        T + 125 * SECOND,
        json!({"synthetic_fixture":true,"coverage":"unknown"}),
    )
    .await;
    frame(
        &a,
        &s,
        "other-market",
        T + 30 * SECOND,
        "100.123456789012345678",
    )
    .await;
    normalize_pending(&a, &s).await.unwrap();
    let web = Web::new(store.clone()).await;
    let base = path("history", gmx().market, &s, T, T + 180 * SECOND, "&limit=2");
    let first = web.read(&base, 200).await;
    assert_eq!(first["distinct_samples_in_range"], "4");
    assert_eq!(first["rows"][0]["reference"]["capture_seq"], "3");
    assert_eq!(first["rows"][1]["reference"]["capture_seq"], "4");
    assert_eq!(first["timestamp_basis"], "provider_updatedAt_ms");
    assert_eq!(
        first["rows"][0]["observation"]["value_e18"],
        (PRICE + 3).to_string()
    );
    let diag = &first["receive_window_diagnostics"];
    assert_eq!(diag["semantic_duplicate_candidates"], "1");
    assert_eq!(diag["market_candidates_including_duplicates"], "5");
    assert_eq!(diag["transport_gap_receipts"], "1");
    assert_eq!(diag["axis"], "receive_ns");
    assert_eq!(first["coverage"]["complete"], false);
    let cpath = path(
        "candles",
        gmx().market,
        &s,
        T,
        T + 180 * SECOND,
        "&interval_s=60&limit=1",
    );
    let candle = web.read(&cpath, 200).await;
    let c = &candle["rows"][0];
    assert_eq!(c["open_e18"], (PRICE + 3).to_string());
    assert_eq!(c["high_e18"], (PRICE + 9).to_string());
    assert_eq!(c["low_e18"], (PRICE - 1).to_string());
    assert_eq!(c["close_e18"], (PRICE - 1).to_string());
    assert_eq!(c["sample_count"], "3");
    assert_eq!(c["high_ref"]["capture_seq"], "4");
    assert_eq!(c["finalized"], false);
    assert_eq!(candle["range_point_count"], "2");
    // Append a delayed earlier source time after obtaining both page cutoffs.
    tick(
        &a,
        &s,
        "after-cutoff",
        T + 500_000_000,
        T + 126 * SECOND,
        PRICE + 100,
    )
    .await;
    let pending = web.read(&base, 200).await;
    assert_eq!(pending["cutoff"]["normalized_through"], "8");
    assert_eq!(pending["cutoff"]["raw_capture_through"], "9");
    assert_eq!(pending["coverage"]["normalized_backlog_at_cutoff"], "1");
    normalize_pending(&a, &s).await.unwrap();
    let second = web
        .read(
            &format!("{base}&cursor={}", first["next_cursor"].as_str().unwrap()),
            200,
        )
        .await;
    assert_eq!(second["cutoff"], first["cutoff"]);
    assert_eq!(second["rows"].as_array().unwrap().len(), 2);
    assert_eq!(second["rows"][0]["reference"]["capture_seq"], "5");
    assert_eq!(second["rows"][1]["reference"]["capture_seq"], "2");
    assert!(second["next_cursor"].is_null());
    assert_eq!(
        second["receive_window_diagnostics"],
        first["receive_window_diagnostics"]
    );
    let csecond = web
        .read(
            &format!("{cpath}&cursor={}", candle["next_cursor"].as_str().unwrap()),
            200,
        )
        .await;
    assert_eq!(csecond["cutoff"], candle["cutoff"]);
    assert_eq!(
        csecond["rows"][0]["bucket_start_ns"],
        (T + 60 * SECOND).to_string()
    );
    assert_eq!(csecond["rows"][0]["open_e18"], (PRICE + 7).to_string());
    let replay = web
        .read(
            &format!(
                "{}&cursor={}",
                path("history", gmx().market, &s, T, T + 180 * SECOND, ""),
                candle["observation_cursor"].as_str().unwrap()
            ),
            200,
        )
        .await;
    assert_eq!(replay["distinct_samples_in_range"], "4");
    assert_eq!(replay["cutoff"], candle["cutoff"]);
    assert_eq!(
        replay["rows"][0]["reference"]["metadata_evidence"],
        replay["rows"][0]["observation"]["metadata_evidence"]
    );
    let fresh = web.read(&cpath, 200).await;
    assert_eq!(fresh["rows"][0]["open_e18"], (PRICE + 100).to_string());
    assert_eq!(fresh["rows"][0]["high_e18"], (PRICE + 100).to_string());
    assert_ne!(fresh["cutoff"], candle["cutoff"]);
    let partial = web
        .read(
            &path(
                "candles",
                gmx().market,
                &s,
                T + SECOND,
                T + 61 * SECOND,
                "&interval_s=60",
            ),
            200,
        )
        .await;
    assert_eq!(partial["range_point_count"], "1");
    assert_eq!(partial["rows"][0]["range_clipped"], true);
    assert_eq!(
        partial["rows"][0]["sample_from_ns"],
        (T + SECOND).to_string()
    );
    let missing = web
        .read(
            &path(
                "candles",
                gmx().market,
                &s,
                T + 150 * SECOND,
                T + 180 * SECOND,
                "&interval_s=60",
            ),
            200,
        )
        .await;
    assert_eq!(missing["rows"], json!([]));
    assert_eq!(missing["coverage"]["complete"], false);
    let received = web
        .read(
            &path(
                "candles",
                hl().market,
                &s,
                T,
                T + 180 * SECOND,
                "&interval_s=60",
            ),
            200,
        )
        .await;
    assert_eq!(received["rows"].as_array().unwrap().len(), 1);
    assert_eq!(received["rows"][0]["provider_time_absent_count"], "1");
    assert_eq!(
        received["timestamp_basis"],
        "receive_time_decision_54_provider_time_absent"
    );
    let live = stream();
    a.register(&live, "market_data", &recording_policy("live_record_only"))
        .await
        .unwrap();
    let empty_live = web
        .read(
            &path("history", gmx().market, &live, T, T + 180 * SECOND, ""),
            200,
        )
        .await;
    assert_eq!(empty_live["purpose"], "live_record_only");
    assert_eq!(empty_live["rows"], json!([]));
    assert_eq!(first["purpose"], "synthetic_test");
    let frozen_empty = web
        .read(
            &format!(
                "{}&cursor={}",
                path("history", gmx().market, &live, T, T + 180 * SECOND, ""),
                empty_live["observation_cursor"].as_str().unwrap()
            ),
            200,
        )
        .await;
    assert_eq!(frozen_empty["rows"], json!([]));

    web.read(
        &format!(
            "{}&cursor={}",
            path("history", gmx().market, &live, T, T + 180 * SECOND, ""),
            first["next_cursor"].as_str().unwrap()
        ),
        400,
    )
    .await;
    web.read(
        &format!(
            "{}&cursor={}",
            path("history", hl().market, &s, T, T + 180 * SECOND, ""),
            first["next_cursor"].as_str().unwrap()
        ),
        400,
    )
    .await;
    // Actual SQL plans on tiny fixtures need not choose the index; prove both
    // intended range indexes are usable with seqscan disabled in this read tx.
    let mut tx = store.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL enable_seqscan=off")
        .execute(&mut *tx)
        .await
        .unwrap();
    let plan:Vec<String>=sqlx::query_scalar("EXPLAIN SELECT capture_seq FROM market_samples WHERE stream=$1 AND market=$2 AND (normalized->>'source_ns')::numeric>=$3::numeric AND (normalized->>'source_ns')::numeric<$4::numeric ORDER BY (normalized->>'source_ns')::numeric,capture_seq,semantic_key COLLATE \"C\"").bind(&s).bind(i32::from(gmx().market)).bind(T.to_string()).bind((T+180*SECOND).to_string()).fetch_all(&mut *tx).await.unwrap();
    assert!(plan.join(" ").contains("market_samples_chart_history"));
    evidence(
        "m5-history-http.json",
        json!({"scope":"isolated synthetic HTTP fixtures; no provider or deployed evidence","exact_ohlc":true,"timestamp_ties_and_out_of_order":true,"empty_and_partial_ranges":true,"missing_provider_time":true,"stream_market_and_purpose_isolation":true,"stable_pages_during_append_and_normalization":true,"receive_axis_duplicates_and_gap_evidence":true,"new_cutoff_changes_past_candles":true,"usable_chart_index_plan":plan,"sample_response":candle}),
    );
}
#[tokio::test]
#[ignore = "only newly created milestone5 disposable cluster"]
async fn authentication_request_limits_and_stateless_recomputation() {
    let store = db().await;
    let a = Archive::new(store.clone());
    let s = stream();
    a.register(&s, "market_data", &recording_policy("synthetic_test"))
        .await
        .unwrap();
    for n in 0..3 {
        frame(
            &a,
            &s,
            &format!("frame-{n}"),
            T + n * SECOND,
            "100.123456789012345678",
        )
        .await;
    }
    normalize_pending(&a, &s).await.unwrap();
    let web = Web::new(store.clone()).await;
    let base = path("history", hl().market, &s, T, T + 5 * SECOND, "&limit=1");
    decode(
        web.client
            .get(format!("{}{base}", web.url))
            .header("host", "127.0.0.1:8788")
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    web.read(
        &path("history", hl().market, &s, T, T + SECOND, "&limit=101"),
        400,
    )
    .await;
    web.read(
        &path("history", hl().market, &s, T, T + SECOND, "&limit=0"),
        400,
    )
    .await;
    web.read(
        &path("candles", hl().market, &s, T, T + SECOND, "&interval_s=7"),
        400,
    )
    .await;
    web.read(
        &path("history", hl().market, &s, T, T + SECOND, "&interval_s=60"),
        400,
    )
    .await;
    web.read(&path("history", hl().market, &s, T, T, ""), 400)
        .await;
    web.read(
        &path("history", hl().market, &s, T, T + 8 * 86400 * SECOND, ""),
        422,
    )
    .await;
    web.read(
        &path(
            "candles",
            hl().market,
            &s,
            T,
            T + 2001 * SECOND,
            "&interval_s=1",
        ),
        422,
    )
    .await;
    web.read(&format!("{base}&unknown=x"), 400).await;
    web.read(&format!("{base}&cursor={}", "a".repeat(2050)), 400)
        .await;
    web.read(&format!("{base}&cursor={}", "a".repeat(5000)), 414)
        .await;
    web.read(&path("history", 65535, &s, T, T + SECOND, ""), 404)
        .await;
    web.read(
        &path("history", hl().market, "missing", T, T + SECOND, ""),
        404,
    )
    .await;
    decode(
        web.get(&base)
            .header("origin", "http://evil.test")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    decode(
        web.client
            .post(format!("{}{base}", web.url))
            .header("host", "127.0.0.1:8788")
            .header("origin", "http://127.0.0.1:5173")
            .header("content-type", "application/json")
            .body("x".repeat(17000))
            .send()
            .await
            .unwrap(),
        413,
    )
    .await;
    let first = web.read(&base, 200).await;
    let cursor = first["next_cursor"].as_str().unwrap();
    let continued = format!("{base}&cursor={cursor}");
    let second = web.read(&continued, 200).await;
    let mut corrupt: Value = serde_json::from_slice(&hex::decode(cursor).unwrap()).unwrap();
    corrupt["cutoff"]["feed_id"] = json!("different-lineage");
    web.read(
        &format!(
            "{base}&cursor={}",
            hex::encode(serde_json::to_vec(&corrupt).unwrap())
        ),
        410,
    )
    .await;
    let mut ahead: Value = serde_json::from_slice(&hex::decode(cursor).unwrap()).unwrap();
    ahead["cutoff"]["raw_capture_through"] = json!(i64::MAX);
    web.read(
        &format!(
            "{base}&cursor={}",
            hex::encode(serde_json::to_vec(&ahead).unwrap())
        ),
        409,
    )
    .await;
    let one = path("candles", hl().market, &s, T, T + SECOND, "&interval_s=1");
    let exact_end = web.read(&one, 200).await;
    assert_eq!(exact_end["rows"][0]["sample_count"], "1");
    // A new HTTP application/pool deterministically recomputes the same fixed page;
    // nothing is cached/materialized or rebuilt by this route.
    drop(web);
    let web = Web::new(test_database::store().await).await;
    assert_eq!(web.read(&continued, 200).await, second);
    let token = web.cookie.split_once('=').unwrap().1;
    sqlx::query("UPDATE auth_sessions SET revoked_at=clock_timestamp() WHERE token_sha256=$1")
        .bind(digest(token.as_bytes()))
        .execute(store.pool())
        .await
        .unwrap();
    web.read(&base, 401).await;
    evidence(
        "m5-auth-bounds.json",
        json!({"scope":"isolated disposable HTTP fixtures","authentication_revocation_origin_and_limits":true,"oversized_uri_status":"414","oversized_post_body_status":"413","changed_lineage_status":"410","exclusive_to_boundary":true,"stateless_recomputation_same_fixed_page":true,"no_materialized_model":true}),
    );
}
async fn bulk(a: &Archive, s: &str, n: usize, normalized: bool) {
    a.register(s, "market_data", &recording_policy("synthetic_test"))
        .await
        .unwrap();
    let market = hl();
    let body=serde_json::to_vec(&json!({"channel":"activeAssetCtx","synthetic_fixture":true,"data":{"coin":market.symbol,"ctx":{"oraclePx":"1.000000000000000001"}}})).unwrap();
    let body_hash = digest(&body);
    let mut records = Vec::with_capacity(n);
    for i in 1..=n {
        let time = T + i as u64;
        let capture = Capture {
            kind: "websocket".into(),
            endpoint: "wss://api.hyperliquid.xyz/ws".into(),
            request: json!({"synthetic_fixture":true,"purpose":"isolated density boundary validation"}),
            started_ns: time,
            received_ns: time,
            status: None,
            headers: json!({}),
            body_sha256: body_hash.clone(),
            transport_error: None,
        };
        let result = setl8_ingestion::normalize(
            &Recorded {
                seq: i as i64,
                capture: capture.clone(),
                body: body.clone(),
            },
            None,
        )
        .unwrap();
        assert_eq!(result.samples.len(), 1);
        records.push(json!({"capture_seq":i,"envelope_sha256":digest(&serde_json::to_vec(&capture).unwrap()),"envelope":capture,"result":result}));
    }
    let value = json!(records);
    let mut tx = a.store.pool().begin().await.unwrap();
    sqlx::query("INSERT INTO raw_blobs(sha256,body) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(&body_hash)
        .bind(body)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO raw_observations(stream,capture_seq,request_key,envelope,envelope_sha256,body_sha256) SELECT $1,x.capture_seq,'bulk:'||x.capture_seq::text,x.envelope,x.envelope_sha256,$3 FROM jsonb_to_recordset($2) AS x(capture_seq bigint,envelope jsonb,envelope_sha256 text)").bind(s).bind(&value).bind(&body_hash).execute(&mut *tx).await.unwrap();
    if normalized {
        sqlx::query("INSERT INTO normalization_results(stream,capture_seq,result) SELECT $1,x.capture_seq,x.result FROM jsonb_to_recordset($2) AS x(capture_seq bigint,result jsonb)").bind(s).bind(&value).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO market_samples(stream,capture_seq,market,semantic_key,normalized) SELECT $1,x.capture_seq,$3,(p.sample->'identity'->>'feed_id')||':'||(p.sample->>'source_ns')||':'||(p.sample->>'value_e18'),p.sample FROM jsonb_to_recordset($2) AS x(capture_seq bigint,result jsonb) CROSS JOIN LATERAL jsonb_array_elements(x.result->'samples') p(sample)").bind(s).bind(&value).bind(i32::from(market.market)).execute(&mut *tx).await.unwrap();
    }
    sqlx::query("UPDATE observation_streams SET next_seq=$2,normalized_through=$3 WHERE stream=$1")
        .bind(s)
        .bind(n as i64 + 1)
        .bind(if normalized { n as i64 } else { 0 })
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
#[tokio::test]
#[ignore = "only newly created milestone5 disposable cluster; bounded dense fixtures"]
async fn dense_work_is_rejected_without_partial_candles() {
    let store = db().await;
    let a = Archive::new(store.clone());
    let s = stream();
    bulk(&a, &s, 10001, true).await;
    let web = Web::new(store.clone()).await;
    let rejected = web
        .read(
            &path(
                "candles",
                hl().market,
                &s,
                T,
                T + SECOND,
                "&interval_s=1&limit=1",
            ),
            422,
        )
        .await;
    assert_eq!(rejected["error"]["code"], "history_work_limit");
    assert!(rejected.get("rows").is_none());
    let small = web
        .read(
            &path("candles", hl().market, &s, T, T + 1001, "&interval_s=1"),
            200,
        )
        .await;
    assert_eq!(small["rows"][0]["sample_count"], "1000");
    assert_eq!(small["rows"][0]["open_e18"], "1000000000000000001");
    let pending = stream();
    bulk(&a, &pending, 5001, false).await;
    let partial = web
        .read(
            &path("history", hl().market, &pending, T, T + SECOND, ""),
            200,
        )
        .await;
    assert_eq!(
        partial["receive_window_diagnostics"]["raw_receipts"],
        "5000"
    );
    assert_eq!(
        partial["receive_window_diagnostics"]["scan_complete"],
        false
    );
    assert!(partial["receive_window_diagnostics"]["uninspected_receipt_count"].is_null());
    assert_eq!(partial["coverage"]["receive_diagnostics_truncated"], true);
    // Pending receive-window diagnostics are stable at the earlier N/R cutoffs.
    let bounded = web
        .read(&path("history", hl().market, &pending, T, T + 11, ""), 200)
        .await;
    assert_eq!(
        bounded["receive_window_diagnostics"]["pending_receipts"],
        "10"
    );
    assert_eq!(bounded["rows"], json!([]));
    evidence(
        "m5-work-bounds.json",
        json!({"scope":"isolated fixtures generated by the accepted normalizer, bulk-persisted for density validation","distinct_samples_limit_plus_one":10001,"receive_diagnostics_limit_plus_one":5001,"sample_limit_rejects_without_partial_candles":true,"receive_scan_is_bounded_and_labeled_partial":true,"narrower_window_exact_sample_count":"1000","all_prices_exact":true}),
    );
}
