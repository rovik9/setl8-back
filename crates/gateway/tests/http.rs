//! Real loopback HTTP/SSE integration; keys are generated in memory and never saved.
#[path = "../../../tools/test_database.rs"]
mod test_database;
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use reqwest::{Client, Response, StatusCode};
use serde_json::{json, Value};
use setl8_common::*;
use setl8_gateway::{
    auth::{self, Config},
    router_with_config,
};
use setl8_storage::Store;
use std::time::Duration;
const ORIGIN: &str = "http://127.0.0.1:5173";
struct Server {
    url: String,
    client: Client,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Server {
    async fn new(store: Store, admin: &SigningKey) -> Self {
        Self::with_slow_body(store, admin, false).await
    }
    async fn with_slow_body(store: Store, admin: &SigningKey, slow: bool) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let config = Config {
            admin_wallets: vec![wallet(admin)],
            ..Config::local()
        };
        let app = router_with_config(store, config)
            .unwrap()
            .layer(axum::middleware::from_fn(
                move |req: axum::extract::Request, next: axum::middleware::Next| async move {
                    let response = next.run(req).await;
                    if slow
                        && response
                            .headers()
                            .get("content-type")
                            .is_some_and(|h| h.as_bytes().starts_with(b"text/event-stream"))
                    {
                        let (parts, body) = response.into_parts();
                        let data = body.into_data_stream();
                        use futures_util::StreamExt;
                        let delayed = futures_util::stream::unfold(
                            (data, false),
                            |(mut data, started)| async move {
                                if !started {
                                    tokio::time::sleep(Duration::from_secs(2)).await;
                                }
                                data.next().await.map(|chunk| (chunk, (data, true)))
                            },
                        );
                        axum::response::Response::from_parts(
                            parts,
                            axum::body::Body::from_stream(delayed),
                        )
                    } else {
                        response
                    }
                },
            ));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url,
            client: Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            task,
        }
    }
    fn get(&self, path: &str, cookie: Option<&str>) -> reqwest::RequestBuilder {
        let r = self
            .client
            .get(format!("{}{path}", self.url))
            .header("host", "127.0.0.1:8788")
            .header("origin", ORIGIN);
        if let Some(c) = cookie {
            r.header("cookie", c)
        } else {
            r
        }
    }
    fn post(&self, path: &str, body: &Value, cookie: Option<&str>) -> reqwest::RequestBuilder {
        let r = self
            .client
            .post(format!("{}{path}", self.url))
            .header("host", "127.0.0.1:8788")
            .header("origin", ORIGIN)
            .json(body);
        if let Some(c) = cookie {
            r.header("cookie", c)
        } else {
            r
        }
    }
    async fn challenge(&self, key: &SigningKey) -> (Value, String) {
        let r = self
            .post("/v1/auth/challenge", &json!({"wallet":wallet(key)}), None)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let cookie = r.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        (r.json().await.unwrap(), cookie)
    }
    fn login_body(key: &SigningKey, c: &Value) -> Value {
        json!({"challenge_id":c["challenge_id"],"wallet":wallet(key),"message":c["message"],"signature_hex":hex::encode(key.sign(c["message"].as_str().unwrap().as_bytes()).to_bytes())})
    }
    async fn login(&self, key: &SigningKey) -> Session {
        let (c, browser) = self.challenge(key).await;
        let r = self
            .post("/v1/auth/login", &Self::login_body(key, &c), Some(&browser))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let cookie = r
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|h| h.to_str().unwrap())
            .find(|s| s.starts_with(auth::SESSION_COOKIE))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let v: Value = r.json().await.unwrap();
        Session {
            cookie,
            csrf: v["csrf_token"].as_str().unwrap().to_owned(),
        }
    }
}
struct Session {
    cookie: String,
    csrf: String,
}
fn wallet(k: &SigningKey) -> String {
    bs58::encode(k.verifying_key().to_bytes()).into_string()
}
fn fixture(key: &SigningKey) -> AccountConfig {
    AccountConfig {
        version: 1,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account: hex::decode(auth::random_hex().unwrap())
                .unwrap()
                .try_into()
                .unwrap(),
            trader: key.verifying_key().to_bytes(),
            challenge_id: 0,
            size_micro: 100_000_000_000,
            phase: 2,
            tier_index: 8,
            opened_time: 1_791_813_600,
        },
        rules: Rules {
            ruleset_version: 1,
            leverage_x: [50, 20, 20, 20, 10, 5, 5, 2],
            holding_fee_e6: [100, 200, 400, 200, 400, 400, 1000, 1600],
            commission_e6: [0; 8],
            markets: vec![Market {
                id: 0,
                class: 0,
                source: 2,
                feed_id: setl8_sdk::journal::feed_id(
                    &setl8_sdk::journal::NativeSha256,
                    2,
                    "EURUSD",
                ),
                max_age_secs: 60,
                status: 1,
                qty_step: 1000,
                qty_min: 1000,
                max_notional_micro: 1_000_000_000_000_000,
                sessions: vec![(0, 10080)],
                half_spread_e6: 30,
            }],
        },
    }
}
async fn db() -> Store {
    test_database::store().await
}
async fn expect(r: Response, status: u16) -> Value {
    assert_eq!(r.status().as_u16(), status, "URL {}", r.url());
    r.json().await.unwrap()
}
async fn next_event(r: &mut Response, pending: &mut String) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(n) = pending.find("\n\n") {
                let frame = pending[..n].to_owned();
                pending.drain(..n + 2);
                return frame;
            }
            let b = r.chunk().await.unwrap().expect("stream closed");
            pending.push_str(std::str::from_utf8(&b).unwrap());
        }
    })
    .await
    .expect("SSE event timeout")
}
fn data(frame: &str) -> Value {
    serde_json::from_str(
        frame
            .lines()
            .find_map(|l| l.strip_prefix("data: "))
            .unwrap(),
    )
    .unwrap()
}
fn event_id(frame: &str) -> String {
    frame
        .lines()
        .find_map(|l| l.strip_prefix("id: "))
        .unwrap()
        .to_owned()
}
#[test]
fn exact_numbers_and_configuration() {
    let mut v =
        json!({"u":18446744073709551615u64,"i":-9007199254740993i64,"small":1,"truth":true});
    setl8_gateway::reads::exact(&mut v);
    assert_eq!(v["u"], "18446744073709551615");
    assert_eq!(v["i"], "-9007199254740993");
    assert_eq!(v["small"], "1");
    assert_eq!(v["truth"], true);
    let mut c = Config::local();
    c.browser_origin = "http://evil.test".into();
    assert!(c.validate().is_err());
    c = Config::local();
    c.admin_wallets.push("made-up-admin".into());
    assert!(c.validate().is_err());
}
#[tokio::test]
#[ignore = "dedicated local PostgreSQL; exercises actual loopback HTTP and SSE"]
async fn wallet_auth_owner_admin_and_existing_routes() {
    let store = db().await;
    let owner = SigningKey::generate(&mut OsRng);
    let other = SigningKey::generate(&mut OsRng);
    let admin = SigningKey::generate(&mut OsRng);
    let config = fixture(&owner);
    let account = hex::encode(config.params.account);
    store.register(&config).await.unwrap();
    let foreign = fixture(&other);
    let foreign_id = hex::encode(foreign.params.account);
    store.register(&foreign).await.unwrap();
    let server = Server::new(store.clone(), &admin).await;
    expect(server.get("/healthz", None).send().await.unwrap(), 200).await;
    expect(server.get("/readyz", None).send().await.unwrap(), 401).await;
    let (c, browser) = server.challenge(&owner).await;
    assert!(c["message"]
        .as_str()
        .unwrap()
        .starts_with("Setl8 Wallet Login v1\n"));
    assert!(c["message"].as_str().unwrap().contains(&wallet(&owner)));
    let correct = Server::login_body(&owner, &c);
    let mut forged = correct.clone();
    forged["signature_hex"] = json!("00".repeat(64));
    expect(
        server
            .post("/v1/auth/login", &forged, Some(&browser))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let mut wrong = correct.clone();
    wrong["wallet"] = json!(wallet(&other));
    expect(
        server
            .post("/v1/auth/login", &wrong, Some(&browser))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let mut wrong = correct.clone();
    wrong["message"] = json!(format!("{}\nextra", c["message"].as_str().unwrap()));
    expect(
        server
            .post("/v1/auth/login", &wrong, Some(&browser))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    expect(
        server
            .post("/v1/auth/login", &correct, None)
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let (r1, r2) = tokio::join!(
        server
            .post("/v1/auth/login", &correct, Some(&browser))
            .send(),
        server
            .post("/v1/auth/login", &correct, Some(&browser))
            .send()
    );
    let mut codes = [r1.unwrap().status().as_u16(), r2.unwrap().status().as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 401]);
    expect(
        server
            .post("/v1/auth/login", &correct, Some(&browser))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let (expired, bc) = server.challenge(&owner).await;
    sqlx::query("UPDATE auth_challenges SET expires_at=clock_timestamp()-interval '1 second' WHERE challenge_id=$1").bind(expired["challenge_id"].as_str().unwrap()).execute(store.pool()).await.unwrap();
    expect(
        server
            .post(
                "/v1/auth/login",
                &Server::login_body(&owner, &expired),
                Some(&bc),
            )
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let own = server.login(&owner).await;
    let stranger = server.login(&other).await;
    let adm = server.login(&admin).await;
    let id = expect(
        server
            .get("/v1/auth/session", Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(id["wallet"], wallet(&owner));
    assert_eq!(id["admin_read"], false);
    let paths = [
        format!("/v1/accounts/{account}"),
        format!("/v1/accounts/{account}/positions"),
        format!("/v1/accounts/{account}/pending-orders"),
        format!("/v1/accounts/{account}/activity"),
        format!("/v1/accounts/{account}/intents/1"),
        format!("/v1/accounts/{account}/journals"),
        format!("/v1/accounts/{account}/publication-attempts"),
        format!("/v1/accounts/{account}/chain-observations?network=synthetic"),
        format!("/v1/accounts/{account}/updates"),
    ];
    for path in &paths {
        expect(server.get(path, None).send().await.unwrap(), 401).await;
        let denied = expect(
            server
                .get(path, Some(&stranger.cookie))
                .send()
                .await
                .unwrap(),
            404,
        )
        .await;
        assert_eq!(denied["error"]["code"], "not_found");
    }
    let ownrows = expect(
        server
            .get("/v1/accounts?limit=1", Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(ownrows["rows"][0]["account"], account);
    assert_eq!(ownrows["rows"].as_array().unwrap().len(), 1);
    expect(
        server
            .get("/v1/accounts?limit=101", Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        400,
    )
    .await;
    expect(
        server
            .get("/v1/accounts?after=invalid", Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        400,
    )
    .await;
    let over = expect(
        server
            .get(&paths[0], Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert!(over["evaluator_state"].is_null());
    assert_eq!(over["chain_finality"]["status"], "unavailable");
    assert_eq!(over["features"]["complete_outcomes"], false);
    assert_eq!(
        expect(
            server
                .get(&paths[0], Some(&adm.cookie))
                .send()
                .await
                .unwrap(),
            200
        )
        .await["account"],
        account
    );
    for path in [
        "/readyz",
        "/v1/admin/recorder-runs",
        "/v1/admin/lifecycle-observations?network=synthetic",
        "/v1/admin/reconciliation/synthetic",
        "/v1/admin/recorders/missing",
    ] {
        expect(
            server.get(path, Some(&own.cookie)).send().await.unwrap(),
            403,
        )
        .await;
        let r = server.get(path, Some(&adm.cookie)).send().await.unwrap();
        assert!(r.status() == StatusCode::OK || r.status() == StatusCode::NOT_FOUND);
    }
    let malicious = server
        .post(
            "/v1/auth/challenge",
            &json!({"wallet":wallet(&owner),"admin":true}),
            None,
        )
        .send()
        .await
        .unwrap();
    expect(malicious, 422).await;
    expect(server.get("/v1/status", None).send().await.unwrap(), 401).await;
    expect(
        server
            .get("/v1/markets", Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    // Canonical SDK bytes are still required even with a valid login and CSRF.
    let order = setl8_sdk::encode_order(&setl8_sdk::OrderIntent {
        kind: setl8_sdk::IntentKind::Market,
        market: 0,
        side: 0,
        qty: 1_000_000_000,
        price_e12: 0,
        sl_e12: 0,
        tp_e12: 0,
        target_nonce: 0,
        client_time: config.params.opened_time,
    })
    .unwrap();
    let signed = SignedIntent {
        nonce: 1,
        order,
        signature: owner
            .sign(&setl8_sdk::signing_message(&config.params.account, 1, &order).unwrap())
            .to_bytes(),
    };
    let intake = format!("/v1/accounts/{account}/intents");
    let body = json!(signed);
    expect(
        server
            .post(&intake, &body, Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    let mut bad = body.clone();
    bad["signature"] = json!("00".repeat(64));
    expect(
        server
            .post(&intake, &bad, Some(&own.cookie))
            .header("x-setl8-csrf", &own.csrf)
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let mut unsigned = body.clone();
    unsigned.as_object_mut().unwrap().remove("signature");
    expect(
        server
            .post(&intake, &unsigned, Some(&own.cookie))
            .header("x-setl8-csrf", &own.csrf)
            .send()
            .await
            .unwrap(),
        422,
    )
    .await;
    expect(
        server
            .post(&intake, &body, Some(&adm.cookie))
            .header("x-setl8-csrf", &adm.csrf)
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    store
        .append(
            &account,
            "m4-price",
            &Input::Sample {
                market: 0,
                ts_ns: config.params.opened_time as u64 * 1_000_000_000,
                value: 1_100_000_000_000_000_000,
                recv_ns: config.params.opened_time as u64 * 1_000_000_000 + 1_000_000,
                digest: [0; 32],
            },
        )
        .await
        .unwrap();
    let ack = expect(
        server
            .post(&intake, &body, Some(&own.cookie))
            .header("x-setl8-csrf", &own.csrf)
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(ack["state"], "received");
    assert_eq!(
        expect(
            server
                .post(&intake, &body, Some(&own.cookie))
                .header("x-setl8-csrf", &own.csrf)
                .send()
                .await
                .unwrap(),
            200
        )
        .await["duplicate"],
        true
    );
    let receipt = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/intents/1"),
                Some(&own.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(receipt["state"], "received");
    assert!(receipt["completion"].is_null());
    store
        .append(
            &account,
            "m4-tick",
            &Input::Tick {
                now: config.params.opened_time + 1,
            },
        )
        .await
        .unwrap();
    store
        .append(
            &account,
            "m4-drain",
            &Input::Drain {
                policy: DrainPolicy::default(),
            },
        )
        .await
        .unwrap();
    let state = setl8_execution::run_once(store.clone(), account.clone(), "m4-http".into(), 30000)
        .await
        .unwrap();
    assert_eq!(state["positions"].as_array().unwrap().len(), 1);
    let positions = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/positions"),
                Some(&own.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(positions["rows"][0]["qty"], "1000000000");
    let journals = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/journals"),
                Some(&own.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(journals["rows"].as_array().unwrap().len(), 1);
    assert_eq!(journals["rows"][0]["publication_state"], "pending");
    assert_eq!(journals["rows"][0]["chain_reconciliation_available"], false);
    let executed = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/intents/1"),
                Some(&own.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(executed["state"], "executed");
    assert_eq!(executed["chain_finality"], "unavailable");
    assert!(executed["completion"].is_null());
    for path in &paths {
        expect(
            server
                .get(path, Some(&stranger.cookie))
                .send()
                .await
                .unwrap(),
            404,
        )
        .await;
    }

    let activity = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/activity?limit=1"),
                Some(&own.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(activity["rows"][0]["input_seq"], "1");
    let session_hash = auth_hash(&own.cookie);
    sqlx::query("UPDATE auth_sessions SET expires_at=clock_timestamp()-interval '1 second' WHERE token_sha256=$1").bind(&session_hash).execute(store.pool()).await.unwrap();
    expect(
        server
            .get(&paths[0], Some(&own.cookie))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    expect(
        server
            .post("/v1/auth/logout", &json!({}), Some(&stranger.cookie))
            .header("x-setl8-csrf", &stranger.csrf)
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    expect(
        server
            .get("/v1/auth/session", Some(&stranger.cookie))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    expect(
        server
            .post("/v1/auth/logout-all", &json!({}), Some(&adm.cookie))
            .header("x-setl8-csrf", &adm.csrf)
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    expect(
        server
            .get("/v1/auth/session", Some(&adm.cookie))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    // Browser-origin, host, body, media type and preflight enforcement.
    expect(
        server
            .post(
                "/v1/auth/challenge",
                &json!({"wallet":wallet(&other)}),
                None,
            )
            .header("origin", "http://evil.test")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    expect(
        server
            .client
            .post(format!("{}/v1/auth/challenge", server.url))
            .header("host", "127.0.0.1:8788")
            .json(&json!({"wallet":wallet(&other)}))
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    expect(
        server
            .client
            .get(format!("{}/healthz", server.url))
            .header("host", "evil.test")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    expect(
        server
            .post(
                "/v1/auth/challenge",
                &json!({"wallet":"x".repeat(17000)}),
                None,
            )
            .send()
            .await
            .unwrap(),
        413,
    )
    .await;
    expect(
        server
            .get("/healthz", None)
            .header("host", "evil.test")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    let preflight = server
        .client
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/v1/auth/challenge", server.url),
        )
        .header("host", "127.0.0.1:8788")
        .header("origin", ORIGIN)
        .header("access-control-request-method", "POST")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert_eq!(preflight.headers()["access-control-allow-origin"], ORIGIN);
    assert_eq!(
        preflight.headers()["access-control-allow-credentials"],
        "true"
    );
    let ratekey = SigningKey::generate(&mut OsRng);
    for _ in 0..5 {
        server.challenge(&ratekey).await;
    }
    expect(
        server
            .post(
                "/v1/auth/challenge",
                &json!({"wallet":wallet(&ratekey)}),
                None,
            )
            .send()
            .await
            .unwrap(),
        429,
    )
    .await;
    let evidence = json!({"scope":"synthetic disposable-key loopback HTTP","account":account,"foreign_account":foreign_id,"tested_private_route_count":paths.len().to_string(),"forged_replayed_expired_mismatched_browser_bound_and_concurrent_login":true,"owner_isolation_all_private_routes":true,"admin_read_only_server_config":true,"signed_intent_verified_independently":true,"csrf_origin_host_body_rate_limits":true,"expiry_logout_wallet_revocation":true});
    std::fs::write(
        evidence_file("m4-http-auth.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
}
fn auth_hash(cookie: &str) -> String {
    digest(cookie.split_once('=').unwrap().1.as_bytes())
}
#[tokio::test]
#[ignore = "dedicated local PostgreSQL; real HTTP snapshot and durable SSE reconnect"]
async fn snapshot_updates_reconnect_and_recording_models() {
    let store = db().await;
    let owner = SigningKey::generate(&mut OsRng);
    let admin = SigningKey::generate(&mut OsRng);
    let config = fixture(&owner);
    let account = hex::encode(config.params.account);
    store.register(&config).await.unwrap();
    let server = Server::new(store.clone(), &admin).await;
    let session = server.login(&owner).await;
    let path = format!("/v1/accounts/{account}/updates");
    let mut first = server
        .get(&path, Some(&session.cookie))
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 200);
    assert!(first.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let mut pending = String::new();
    let frame = next_event(&mut first, &mut pending).await;
    assert!(frame.contains("event: snapshot"));
    let old_cursor = event_id(&frame);
    let snap = data(&frame);
    assert_eq!(snap["received_through"], "0");
    assert_eq!(snap["update_cursor"], old_cursor);
    // An uncommitted input has a revision but cannot become visible in a snapshot.
    let mut tx = store.pool().begin().await.unwrap();
    let ack = Store::append_in(
        &mut tx,
        &account,
        "m4-snapshot",
        &Input::Tick {
            now: config.params.opened_time + 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(ack.input_seq, 1);
    let before = expect(
        server
            .get(&format!("/v1/accounts/{account}"), Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(before["received_through"], "0");
    assert_eq!(before["update_cursor"], old_cursor);
    tx.commit().await.unwrap();
    let update = next_event(&mut first, &mut pending).await;
    assert!(update.contains("event: invalidate"));
    let cursor = event_id(&update);
    assert_ne!(cursor, old_cursor);
    assert_eq!(data(&update)["account"], account);
    drop(first);
    // Disconnect, commit while offline, reconnect at last actually received ID.
    store
        .append(
            &account,
            "m4-offline",
            &Input::Tick {
                now: config.params.opened_time + 2,
            },
        )
        .await
        .unwrap();
    let mut reconnect = server
        .get(
            &format!("{path}?cursor={old_cursor}"),
            Some(&session.cookie),
        )
        .header("last-event-id", &cursor)
        .send()
        .await
        .unwrap();
    assert_eq!(reconnect.status(), 200);
    let mut p = String::new();
    let connected = next_event(&mut reconnect, &mut p).await;
    assert!(connected.contains("event: connected"));
    let caught = next_event(&mut reconnect, &mut p).await;
    let caught_cursor = event_id(&caught);
    assert_ne!(caught_cursor, cursor);
    // The same session has at most two active account subscriptions.
    let mut second = server
        .get(&path, Some(&session.cookie))
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 200);
    let mut p2 = String::new();
    next_event(&mut second, &mut p2).await;
    expect(
        server
            .get(&path, Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        429,
    )
    .await;
    drop(second);
    // Revocation closes an existing stream, not only future reconnects.
    expect(
        server
            .post("/v1/auth/logout", &json!({}), Some(&session.cookie))
            .header("x-setl8-csrf", &session.csrf)
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    let end = next_event(&mut reconnect, &mut p).await;
    assert!(end.contains("event: session_closed"));
    drop(reconnect);
    expect(
        server
            .get(&path, Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    let session = server.login(&owner).await;
    let wrong_scope = old_cursor.replace(&account, &"ff".repeat(32));
    expect(
        server
            .get(
                &format!("{path}?cursor={wrong_scope}"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        400,
    )
    .await;
    let wrong_feed =
        old_cursor.replacen(old_cursor.split(':').next().unwrap(), "different-feed", 1);
    expect(
        server
            .get(
                &format!("{path}?cursor={wrong_feed}"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        410,
    )
    .await;
    let ahead = format!(
        "{}:{}:{}",
        old_cursor.split(':').next().unwrap(),
        account,
        i64::MAX
    );
    expect(
        server
            .get(&format!("{path}?cursor={ahead}"), Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        409,
    )
    .await;
    // More than the documented durable catch-up bound yields explicit resync.
    let mut tx = store.pool().begin().await.unwrap();
    for n in 0..1001 {
        sqlx::query("UPDATE accounts SET worker_error=$2 WHERE account=$1")
            .bind(&account)
            .bind(format!("synthetic m4 update {n}"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let resync = expect(
        server
            .get(
                &format!("{path}?cursor={caught_cursor}"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        410,
    )
    .await;
    assert_eq!(resync["error"]["code"], "resync_required");
    // Stable keysets exclude their last row and preserve exact wide clock values.
    let page = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/activity?limit=1"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(page["next_after"], "1");
    assert_eq!(page["has_more"], true);
    let page2 = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/activity?limit=1&after=1"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(page2["rows"][0]["input_seq"], "2");
    assert_eq!(page2["has_more"], false);
    let models = expect(
        server
            .get(
                &format!("/v1/accounts/{account}/pending-orders"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(models["available"], false);
    assert!(models["rows"].is_null());
    // A fresh synthetic stream is clearly recording-only, including null provider time.
    let stream = format!("m4-read-{}", auth::random_hex().unwrap());
    let archive = setl8_observation::Archive::new(store.clone());
    archive
        .register(
            &stream,
            "market_data",
            &setl8_ingestion::recording_policy("synthetic_test"),
        )
        .await
        .unwrap();
    let body=serde_json::to_vec(&json!({"channel":"activeAssetCtx","data":{"coin":"xyz:AAPL","ctx":{"oraclePx":"100.123456789012345678"}}})).unwrap();
    let capture = setl8_observation::Capture {
        kind: "websocket".into(),
        endpoint: "wss://api.hyperliquid.xyz/ws".into(),
        request: json!({"synthetic_fixture":true}),
        started_ns: 1791813600000000000,
        received_ns: 1791813600000000999,
        status: None,
        headers: json!({}),
        body_sha256: digest(&body),
        transport_error: None,
    };
    archive
        .record(&stream, "m4-http-model", &capture, &body)
        .await
        .unwrap();
    setl8_ingestion::normalize_pending(&archive, &stream)
        .await
        .unwrap();
    let market_id = setl8_ingestion::catalog()
        .unwrap()
        .into_iter()
        .find(|m| m.symbol == "xyz:AAPL")
        .unwrap()
        .market;
    let recorded = expect(
        server
            .get(
                &format!("/v1/markets/{market_id}/observations?stream={stream}"),
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(recorded["purpose"], "synthetic_test");
    assert_eq!(recorded["recording_only"], true);
    assert_eq!(recorded["executable_quote"], false);
    assert_eq!(
        recorded["rows"][0]["observation"]["value_e18"],
        "100123456789012345678"
    );
    assert!(recorded["rows"][0]["observation"]["provider_time_ns"].is_null());
    assert!(recorded["rows"][0]["receive_age_ns"].is_string());
    let market = expect(
        server
            .get(
                "/v1/markets/0/observations?stream=missing",
                Some(&session.cookie),
            )
            .send()
            .await
            .unwrap(),
        404,
    )
    .await;
    assert_eq!(market["error"]["code"], "not_found");
    let mut origin_stream = server
        .get(&path, Some(&session.cookie))
        .send()
        .await
        .unwrap();
    let mut op = String::new();
    next_event(&mut origin_stream, &mut op).await;
    let network = format!("m4-origin-{}", auth::random_hex().unwrap());
    sqlx::query("INSERT INTO chain_networks(network,policy) VALUES($1,$2)").bind(&network).bind(json!({"purpose":"synthetic_test","fixture":"HTTP origin read invalidation; not RPC-derived chain evidence"})).execute(store.pool()).await.unwrap();
    sqlx::query("INSERT INTO chain_account_origins(network,account,slot,event_index,origin) VALUES($1,$2,1,0,$3)").bind(&network).bind(&account).bind(json!({"synthetic_fixture":true,"note":"manually seeded HTTP read-model fixture; no deployed-chain assertion"})).execute(store.pool()).await.unwrap();
    let origin_update = next_event(&mut origin_stream, &mut op).await;
    assert_eq!(
        data(&origin_update)["changed_table"],
        "chain_account_origins"
    );
    let origin_read = expect(
        server
            .get(&format!("/v1/accounts/{account}"), Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(origin_read["chain_origins"][0]["network"], network);
    assert_eq!(
        origin_read["chain_origins"][0]["deployment_verified"],
        false
    );
    drop(origin_stream);
    let evidence = json!({"scope":"synthetic disposable-key real loopback HTTP/SSE","account":account,"atomic_snapshot_revision_boundary":true,"uncommitted_state_hidden":true,"durable_offline_catchup":true,"last_event_id_precedence":true,"subscription_limit":2,"session_revocation_closes_stream":true,"wrong_scope_and_feed_ahead_and_expired_cursor":true,"catchup_bound":1000,"keyset_pagination":true,"unavailable_state_honest":true});
    std::fs::write(
        evidence_file("m4-http-updates.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
}
#[tokio::test]
#[ignore = "dedicated local PostgreSQL; controlled slow HTTP body polling and session expiry"]
async fn slow_http_consumer_and_expiry_close_streams() {
    let store = db().await;
    let owner = SigningKey::generate(&mut OsRng);
    let admin = SigningKey::generate(&mut OsRng);
    let config = fixture(&owner);
    let account = hex::encode(config.params.account);
    store.register(&config).await.unwrap();
    // This loopback fixture delays polling the real SSE body for two seconds.
    // The same producer must surface bounded-buffer failure over actual HTTP.
    let slow = Server::with_slow_body(store.clone(), &admin, true).await;
    let session = slow.login(&owner).await;
    let path = format!("/v1/accounts/{account}/updates");
    let mut response = slow.get(&path, Some(&session.cookie)).send().await.unwrap();
    assert_eq!(response.status(), 200);
    for n in 0..30 {
        sqlx::query("UPDATE accounts SET worker_error=$2 WHERE account=$1")
            .bind(&account)
            .bind(format!("synthetic slow HTTP {n}"))
            .execute(store.pool())
            .await
            .unwrap();
    }
    let mut pending = String::new();
    let mut events = 0;
    let mut saw_slow = false;
    for _ in 0..12 {
        let frame = next_event(&mut response, &mut pending).await;
        events += 1;
        if frame.contains("event: resync_required") {
            assert_eq!(data(&frame)["code"], "slow_consumer");
            saw_slow = true;
            break;
        }
    }
    assert!(saw_slow);
    assert!(events <= 10);
    drop(response);
    drop(slow);
    let server = Server::new(store.clone(), &admin).await;
    let session = server.login(&owner).await;
    let mut stream = server
        .get(&path, Some(&session.cookie))
        .send()
        .await
        .unwrap();
    let mut pending = String::new();
    next_event(&mut stream, &mut pending).await;
    sqlx::query("UPDATE auth_sessions SET expires_at=clock_timestamp()-interval '1 second' WHERE token_sha256=$1").bind(auth_hash(&session.cookie)).execute(store.pool()).await.unwrap();
    let closed = next_event(&mut stream, &mut pending).await;
    assert!(closed.contains("event: session_closed"));
    expect(
        server
            .get(&path, Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    std::fs::write(evidence_file("m4-http-slow.json"),serde_json::to_vec_pretty(&json!({"scope":"synthetic controlled HTTP response-body backpressure; not real browser certification","slow_consumer_explicit":true,"buffer_capacity":8,"frames_until_resync":events.to_string(),"expiry_closes_existing_stream":true})).unwrap()).unwrap();
}
#[tokio::test]
#[ignore = "dedicated local PostgreSQL; HTTP dependency failure without stopping shared cluster"]
async fn unavailable_storage_and_absent_mutation_routes() {
    let store = db().await;
    let owner = SigningKey::generate(&mut OsRng);
    let admin = SigningKey::generate(&mut OsRng);
    let config = fixture(&owner);
    let account = hex::encode(config.params.account);
    store.register(&config).await.unwrap();
    let server = Server::new(store.clone(), &admin).await;
    let session = server.login(&owner).await;
    for operation in [
        "lifecycle",
        "hold",
        "release",
        "configuration",
        "payout",
        "apply-parked",
    ] {
        expect(
            server
                .post(
                    &format!("/v1/accounts/{account}/{operation}"),
                    &json!({}),
                    Some(&session.cookie),
                )
                .header("x-setl8-csrf", &session.csrf)
                .send()
                .await
                .unwrap(),
            404,
        )
        .await;
    }
    let pool_clone = Store::connect(&test_database::url()).await.unwrap();
    let isolated = Server::new(pool_clone.clone(), &admin).await;
    pool_clone.pool().close().await;
    expect(isolated.get("/healthz", None).send().await.unwrap(), 200).await;
    let error = expect(
        isolated
            .get("/v1/auth/session", Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        503,
    )
    .await;
    assert_eq!(error["error"]["code"], "dependency_unavailable");
    expect(
        isolated
            .get(&format!("/v1/accounts/{account}"), Some(&session.cookie))
            .send()
            .await
            .unwrap(),
        503,
    )
    .await;
    std::fs::write(evidence_file("m4-http-unavailable.json"),serde_json::to_vec_pretty(&json!({"scope":"synthetic loopback HTTP with explicitly closed service pool; shared PostgreSQL remained running","database_unavailable_fails_auth_closed":true,"health_only_process_liveness":true,"lifecycle_hold_release_config_payout_application_routes_absent":true})).unwrap()).unwrap();
}

fn evidence_file(name: &str) -> std::path::PathBuf {
    let root = std::env::var_os("SETL8_TEST_ARTIFACT_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.local")
        });
    std::fs::create_dir_all(&root).unwrap();
    root.join(name)
}
