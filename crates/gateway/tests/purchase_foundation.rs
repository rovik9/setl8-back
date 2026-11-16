#![cfg(feature = "purchase-fixture")]
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_gateway::{
    auth,
    purchase::{fixture::Fixtures, model::DEPLOYMENT},
    router_with_config, router_with_purchase_fixture,
};
use setl8_storage::Store;
use std::time::Duration;

async fn store() -> Store {
    let url =
        std::env::var("SETL8_PURCHASE_TEST_DATABASE_URL").expect("isolated fixture URL required");
    assert_eq!(url, "postgresql://127.0.0.1:55451/setl8_purchase_fixture");
    let store = Store::connect(&url).await.unwrap();
    setl8_gateway::purchase::fixture::guard(&store)
        .await
        .unwrap();
    store
}
struct Site {
    base: String,
    client: Client,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Site {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Site {
    async fn start(store: Store, fixtures: Option<Fixtures>) -> Self {
        let router = if let Some(f) = fixtures {
            router_with_purchase_fixture(store, auth::Config::local(), f)
                .await
                .unwrap()
        } else {
            router_with_config(store, auth::Config::local()).unwrap()
        };
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
        Self {
            base,
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(8))
                .build()
                .unwrap(),
            task,
        }
    }
    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .header("host", "127.0.0.1:8788")
            .header("origin", "http://127.0.0.1:5173")
    }
    async fn login(&self, key: &SigningKey) -> Browser {
        let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
        let response = self
            .request(Method::POST, "/v1/auth/challenge")
            .json(&json!({"wallet":wallet}))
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
        let challenge: Value = response.json().await.unwrap();
        let response=self.request(Method::POST,"/v1/auth/login").header("cookie",binding).json(&json!({"wallet":wallet,"challenge_id":challenge["challenge_id"],"message":challenge["message"],"signature_hex":hex::encode(key.sign(challenge["message"].as_str().unwrap().as_bytes()).to_bytes())})).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let cookie = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|s| s.to_str().ok())
            .find(|s| s.starts_with("setl8_local_session="))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let v: Value = response.json().await.unwrap();
        Browser {
            cookie,
            csrf: v["csrf_token"].as_str().unwrap().to_owned(),
            wallet: key.verifying_key().to_bytes(),
        }
    }
    async fn call(
        &self,
        b: &Browser,
        method: Method,
        path: &str,
        body: Option<Value>,
        status: u16,
    ) -> Value {
        let mut q = self
            .request(method, path)
            .header("cookie", &b.cookie)
            .header("x-setl8-csrf", &b.csrf);
        if let Some(v) = body {
            q = q.json(&v);
        }
        read(q.send().await.unwrap(), status).await
    }
}
struct Browser {
    cookie: String,
    csrf: String,
    wallet: [u8; 32],
}
async fn read(r: Response, status: u16) -> Value {
    let actual = r.status().as_u16();
    let v: Value = r.json().await.unwrap();
    assert_eq!(actual, status, "public response {v}");
    v
}
fn key() -> SigningKey {
    SigningKey::generate(&mut OsRng)
}
fn rid(s: &str) -> String {
    digest(format!("request:{s}").as_bytes())
}
fn quote_request(id: &str) -> Value {
    json!({"deployment_id":DEPLOYMENT,"request_id":rid(id),"tier_index":"0","mint":bs58::encode([20;32]).into_string()})
}
fn prepare_request(q: &Value, id: &str) -> Value {
    json!({"deployment_id":DEPLOYMENT,"request_id":rid(id),"quote_id":q["quote_id"],"expected_account":q["expected_account"],"message_sha256":rid("exact public message"),"recent_blockhash":bs58::encode([40;32]).into_string(),"last_valid_block_height":"9007199254740993"})
}
fn report_request(q: &Value, p: &Value, id: &str) -> Value {
    json!({"attempt_id":p["purchase"]["purchase_id"],"deployment_id":DEPLOYMENT,"request_id":rid(id),"quote_id":q["quote_id"],"expected_account":q["expected_account"],"message_sha256":rid("exact public message"),"transaction_signature":bs58::encode(bs58::decode(q["wallet"].as_str().unwrap()).into_vec().unwrap().repeat(2)).into_string()})
}
async fn setup() -> (Store, Fixtures, Site, SigningKey, Browser) {
    let s = store().await;
    let f = Fixtures::install(s.clone(), 100_000).await.unwrap();
    let k = key();
    f.catalog(
        k.verifying_key().to_bytes(),
        [42; 32],
        9_007_199_254_740_993,
    )
    .await
    .unwrap();
    let site = Site::start(s.clone(), Some(f.clone())).await;
    let b = site.login(&k).await;
    (s, f, site, k, b)
}

#[tokio::test]
#[ignore = "only tools/purchase_foundation_validate.py isolated cluster"]
async fn disabled_boundary_auth_csrf_limits_and_no_side_effects() {
    let (s, f, site, _key, b) = setup().await;
    let disabled = Site::start(s.clone(), None).await;
    let disabled_b = disabled.login(&key()).await;
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM purchase_records")
        .fetch_one(s.pool())
        .await
        .unwrap();
    read(
        disabled
            .request(
                Method::GET,
                &format!("/v1/purchase-catalog?deployment_id={DEPLOYMENT}"),
            )
            .send()
            .await
            .unwrap(),
        401,
    )
    .await;
    for path in [
        format!("/v1/purchase-catalog?deployment_id={DEPLOYMENT}"),
        format!("/v1/purchases?deployment_id={DEPLOYMENT}"),
        format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}"),
    ] {
        let e = disabled
            .call(&disabled_b, Method::GET, &path, None, 503)
            .await;
        assert_eq!(e["error"]["code"], "purchase_profile_unavailable");
    }
    disabled
        .call(
            &disabled_b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("disabled")),
            503,
        )
        .await;
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM purchase_records")
        .fetch_one(s.pool())
        .await
        .unwrap();
    assert_eq!(before, after);
    let r = site
        .request(Method::POST, "/v1/purchase-quotes")
        .header("cookie", &b.cookie)
        .json(&quote_request("no csrf"))
        .send()
        .await
        .unwrap();
    read(r, 403).await;
    let r = site
        .request(
            Method::GET,
            "/v1/purchase-catalog?deployment_id=p30-devnet-rehearsal-v1",
        )
        .header("cookie", &b.cookie)
        .header("origin", "http://localhost:5173")
        .send()
        .await
        .unwrap();
    read(r, 403).await;
    let r = site
        .request(Method::GET, "/healthz")
        .header("host", "evil.test")
        .send()
        .await
        .unwrap();
    read(r, 403).await;
    site.call(
        &b,
        Method::GET,
        &format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}&limit=101"),
        None,
        400,
    )
    .await;
    site.call(
        &b,
        Method::GET,
        &format!(
            "/v1/owned-accounts?deployment_id={DEPLOYMENT}&wallet={}",
            bs58::encode(b.wallet).into_string()
        ),
        None,
        400,
    )
    .await;
    let mut q = quote_request("bad tier");
    q["tier_index"] = json!("00");
    site.call(&b, Method::POST, "/v1/purchase-quotes", Some(q), 400)
        .await;
    let mut q = quote_request("spoof");
    q["actual_charge"] = json!({"total_token_debit_atoms":"1"});
    site.call(&b, Method::POST, "/v1/purchase-quotes", Some(q), 422)
        .await;
    let huge = "x".repeat(4100);
    let r = site
        .request(Method::POST, "/v1/purchase-quotes")
        .header("cookie", &b.cookie)
        .header("x-setl8-csrf", &b.csrf)
        .header("content-type", "application/json")
        .body(huge)
        .send()
        .await
        .unwrap();
    read(r, 413).await;
    let uri = format!(
        "/v1/owned-accounts?deployment_id={DEPLOYMENT}&cursor={}",
        "a".repeat(4200)
    );
    site.call(&b, Method::GET, &uri, None, 414).await;
    let other = site.login(&key()).await;
    let q = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("owner")),
            201,
        )
        .await;
    site.call(
        &other,
        Method::GET,
        &format!("/v1/purchase-quotes/{}", q["quote_id"].as_str().unwrap()),
        None,
        404,
    )
    .await;
    assert_eq!(q["evidence_purpose"], "synthetic_test");
    assert_eq!(q["deployment"]["sdk_release"], Value::Null);
    assert_eq!(
        q["offer"]["charge"]["total_token_debit_atoms"],
        "9043228051759957"
    );
    f.ownership(b.wallet, [44; 32], 2).await.unwrap();
    site.call(
        &other,
        Method::GET,
        &format!(
            "/v1/owned-accounts/{}?deployment_id={DEPLOYMENT}",
            hex::encode([44; 32])
        ),
        None,
        404,
    )
    .await;
}

#[tokio::test]
#[ignore = "isolated purchase fixture"]
async fn before_wallet_context_exact_conflicts_signature_aliases_and_reopen() {
    let (s, _f, site, _k, b) = setup().await;
    let qreq = quote_request("q");
    let q = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(qreq.clone()),
            201,
        )
        .await;
    assert_eq!(
        site.call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(qreq.clone()),
            200
        )
        .await,
        q
    );
    let mut wrong = qreq;
    wrong["mint"] = json!(bs58::encode([21; 32]).into_string());
    site.call(&b, Method::POST, "/v1/purchase-quotes", Some(wrong), 409)
        .await;
    let prep = prepare_request(&q, "before sign");
    let send = || {
        site.request(Method::POST, "/v1/purchase-attempts")
            .header("cookie", &b.cookie)
            .header("x-setl8-csrf", &b.csrf)
            .json(&prep)
            .send()
    };
    let (one, two) = tokio::join!(send(), send());
    let one = one.unwrap();
    let two = two.unwrap();
    let mut statuses = [one.status().as_u16(), two.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 201]);
    let a: Value = one.json().await.unwrap();
    let c: Value = two.json().await.unwrap();
    assert_eq!(a["purchase"]["purchase_id"], c["purchase"]["purchase_id"]);
    assert!(a["purchase"]["transaction_signature"].is_null());
    assert_eq!(a["purchase"]["submission"]["state"], "prepared");
    assert_eq!(
        a["purchase"]["recovery"]["action"],
        "reconcile_before_repayment"
    );
    let id = a["purchase"]["purchase_id"].as_str().unwrap();
    let path = format!("/v1/purchases/{id}");
    let u = site
        .call(
            &b,
            Method::POST,
            &format!("/v1/purchase-attempts/{id}/uncertain"),
            Some(json!({"request_id":rid("lost wallet response")})),
            200,
        )
        .await;
    assert_eq!(u["purchase"]["submission"]["state"], "unknown");
    assert_eq!(u["purchase"]["chain"]["state"], "unknown");
    let mut bad = prep.clone();
    bad["message_sha256"] = json!(rid("changed msg"));
    site.call(&b, Method::POST, "/v1/purchase-attempts", Some(bad), 409)
        .await;
    let rreq = report_request(&q, &a, "report");
    let mut bad = rreq.clone();
    bad["expected_account"] = json!(hex::encode([50; 32]));
    site.call(&b, Method::POST, "/v1/purchases", Some(bad), 409)
        .await;
    let r = site
        .call(&b, Method::POST, "/v1/purchases", Some(rreq.clone()), 202)
        .await;
    assert_eq!(r["purchase"]["submission"]["state"], "submitted");
    assert_eq!(r["purchase"]["chain"]["state"], "unknown");
    assert!(r["purchase"]["verification"]["actual_charge"].is_null());
    assert!(r["purchase"]["verified_account"].is_null());
    assert_eq!(
        site.call(&b, Method::POST, "/v1/purchases", Some(rreq.clone()), 200)
            .await["purchase"],
        r["purchase"]
    );
    let second = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-attempts",
            Some(prepare_request(&q, "second context")),
            201,
        )
        .await;
    let alias = site
        .call(
            &b,
            Method::POST,
            "/v1/purchases",
            Some(report_request(&q, &second, "alias report")),
            200,
        )
        .await;
    assert_eq!(alias["purchase"]["purchase_id"], id);
    let list = site
        .call(
            &b,
            Method::GET,
            &format!("/v1/purchases?deployment_id={DEPLOYMENT}"),
            None,
            200,
        )
        .await;
    assert_eq!(list["rows"].as_array().unwrap().len(), 1);
    let mut conflict = rreq.clone();
    conflict["request_id"] = json!(rid("other signature"));
    conflict["transaction_signature"] = json!(bs58::encode([45; 64]).into_string());
    site.call(&b, Method::POST, "/v1/purchases", Some(conflict), 409)
        .await;
    // Recreate pool + complete router while keeping the session cookie only in memory.
    drop(site);
    let fresh = store().await;
    let f = Fixtures::install(fresh.clone(), 100_000).await.unwrap();
    let restarted = Site::start(fresh, Some(f)).await;
    let retry = restarted
        .call(&b, Method::POST, "/v1/purchases", Some(rreq), 200)
        .await;
    assert_eq!(retry["purchase"], r["purchase"]);
    assert_eq!(
        restarted.call(&b, Method::GET, &path, None, 200).await,
        r["purchase"]
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM purchase_signatures WHERE wallet=$1")
        .bind(hex::encode(b.wallet))
        .fetch_one(s.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
#[ignore = "isolated purchase fixture"]
async fn fixed_cutoff_owned_without_runtime_and_unsupported_report_cannot_spoof() {
    let (s, f, site, _k, b) = setup().await;
    for n in [1, 2, 3] {
        f.ownership(b.wallet, [n; 32], 1).await.unwrap();
    }
    let path = format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}&limit=1");
    let first = site.call(&b, Method::GET, &path, None, 200).await;
    let revision = first["read_cutoff"]["revision"].clone();
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    f.ownership(b.wallet, [2; 32], 3).await.unwrap();
    let before: i64 = sqlx::query_scalar("SELECT revision FROM purchase_clock WHERE singleton")
        .fetch_one(s.pool())
        .await
        .unwrap();
    f.ownership(b.wallet, [2; 32], 3).await.unwrap();
    let after: i64 = sqlx::query_scalar("SELECT revision FROM purchase_clock WHERE singleton")
        .fetch_one(s.pool())
        .await
        .unwrap();
    assert_eq!(
        before, after,
        "duplicate observation must not append a version"
    );
    f.ownership_with_key(b.wallet, [3; 32], 1, "stable-observation")
        .await
        .unwrap();
    assert!(f
        .ownership_with_key(b.wallet, [3; 32], 2, "stable-observation")
        .await
        .is_err());
    f.ownership(b.wallet, [4; 32], 1).await.unwrap();
    let second = site
        .call(
            &b,
            Method::GET,
            &format!("{path}&cursor={cursor}"),
            None,
            200,
        )
        .await;
    assert_eq!(second["read_cutoff"]["revision"], revision);
    assert_eq!(second["rows"][0]["current_chain_state"]["phase"], "1");
    let third = site
        .call(
            &b,
            Method::GET,
            &format!("{path}&cursor={}", second["next_cursor"].as_str().unwrap()),
            None,
            200,
        )
        .await;
    assert_eq!(third["has_more"], false);
    let fresh = site
        .call(
            &b,
            Method::GET,
            &format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}"),
            None,
            200,
        )
        .await;
    assert_eq!(fresh["rows"].as_array().unwrap().len(), 4);
    assert_eq!(fresh["rows"][1]["current_chain_state"]["phase"], "3");
    assert_eq!(fresh["coverage"]["discovery"], "partial");
    assert_eq!(fresh["rows"][0]["evaluator"]["registration"], "blocked");
    assert_eq!(fresh["rows"][0]["terminal_admission"]["enabled"], false);
    let other = site.login(&key()).await;
    f.catalog(other.wallet, [77; 32], 30_000_000).await.unwrap();
    site.call(
        &other,
        Method::GET,
        &format!("{path}&cursor={cursor}"),
        None,
        400,
    )
    .await;
    let mut decoded: Value = serde_json::from_slice(&hex::decode(&cursor).unwrap()).unwrap();
    decoded["revision"] = json!(i64::MAX);
    let ahead = hex::encode(serde_json::to_vec(&decoded).unwrap());
    site.call(
        &b,
        Method::GET,
        &format!("{path}&cursor={ahead}"),
        None,
        409,
    )
    .await;
    decoded["revision"] = json!(revision.as_str().unwrap().parse::<i64>().unwrap());
    decoded["lineage"] = json!("changed");
    let stale = hex::encode(serde_json::to_vec(&decoded).unwrap());
    site.call(
        &b,
        Method::GET,
        &format!("{path}&cursor={stale}"),
        None,
        410,
    )
    .await;
    let q = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("unsupported quote")),
            201,
        )
        .await;
    let p = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-attempts",
            Some(prepare_request(&q, "unsupported prepared")),
            201,
        )
        .await;
    let mut report = report_request(&q, &p, "spoof charge");
    report["actual_charge"] = q["offer"]["charge"].clone();
    report["verified_account"] = q["expected_account"].clone();
    site.call(&b, Method::POST, "/v1/purchases", Some(report), 422)
        .await;
    let id = auth::Identity {
        wallet_hex: hex::encode(b.wallet),
        wallet: bs58::encode(b.wallet).into_string(),
        admin: false,
        token_hash: String::new(),
        csrf: String::new(),
        expires_unix_s: String::new(),
    };
    f.block_attempt(&id, p["purchase"]["purchase_id"].as_str().unwrap())
        .await
        .unwrap();
    let blocked = site
        .call(
            &b,
            Method::GET,
            &format!(
                "/v1/purchases/{}",
                p["purchase"]["purchase_id"].as_str().unwrap()
            ),
            None,
            200,
        )
        .await;
    assert_eq!(blocked["verification"]["state"], "blocked");
    assert!(blocked["verification"]["actual_charge"].is_null());
    assert!(blocked["verified_account"].is_null());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(s.pool())
        .await
        .unwrap();
    assert_eq!(n, 0, "ownership must not call runtime/register account");
    let e = s
        .pool()
        .execute("UPDATE purchase_versions SET payload='{}'")
        .await;
    assert!(e.is_err());
    use sqlx::Executor;
}

#[tokio::test]
#[ignore = "isolated purchase fixture"]
async fn capacity_rate_and_expired_prepare_preserve_prior_context() {
    let (s, f, site, _k, b) = setup().await;
    let n:i64=sqlx::query_scalar("SELECT (SELECT count(*) FROM purchase_records)+(SELECT count(*) FROM purchase_requests)+(SELECT count(*) FROM purchase_versions)+(SELECT count(*) FROM purchase_signatures)+(SELECT count(*) FROM purchase_attempt_links)+(SELECT count(*) FROM purchase_observation_keys)").fetch_one(s.pool()).await.unwrap();
    let limited = Fixtures::install(s.clone(), n + 8).await.unwrap();
    let limitedsite = Site::start(s.clone(), Some(limited)).await;
    let q = limitedsite
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("capacity q")),
            201,
        )
        .await;
    let p = limitedsite
        .call(
            &b,
            Method::POST,
            "/v1/purchase-attempts",
            Some(prepare_request(&q, "capacity context")),
            201,
        )
        .await;
    limitedsite
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("capacity q2")),
            201,
        )
        .await;
    let e = limitedsite
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("capacity q3")),
            503,
        )
        .await;
    assert_eq!(e["error"]["code"], "tracking_storage_capacity");
    limitedsite
        .call(
            &b,
            Method::POST,
            "/v1/purchase-attempts",
            Some(prepare_request(&q, "capacity context")),
            200,
        )
        .await;
    assert_eq!(
        limitedsite
            .call(
                &b,
                Method::GET,
                &format!(
                    "/v1/purchases/{}",
                    p["purchase"]["purchase_id"].as_str().unwrap()
                ),
                None,
                200
            )
            .await,
        p["purchase"]
    );
    let newkey = key();
    f.catalog(newkey.verifying_key().to_bytes(), [42; 32], 30_000_000)
        .await
        .unwrap();
    let other = site.login(&newkey).await;
    for i in 0..10 {
        site.call(
            &other,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request(&format!("rate {i}"))),
            201,
        )
        .await;
    }
    site.call(
        &other,
        Method::POST,
        "/v1/purchase-quotes",
        Some(quote_request("rate overflow")),
        429,
    )
    .await;
    // Expire by actual time rather than mutating immutable quotes or resetting the DB clock.
    tokio::time::sleep(Duration::from_secs(31)).await;
    site.call(
        &b,
        Method::POST,
        "/v1/purchase-attempts",
        Some(prepare_request(&q, "expired new preparation")),
        409,
    )
    .await;
    let reported = site
        .call(
            &b,
            Method::POST,
            "/v1/purchases",
            Some(report_request(&q, &p, "expired but possibly landed")),
            202,
        )
        .await;
    assert_eq!(reported["purchase"]["chain"]["state"], "unknown");
    assert!(reported["purchase"]["verification"]["actual_charge"].is_null());
    let delete = s.pool().execute("DELETE FROM purchase_records").await;
    assert!(delete.is_err());
    use sqlx::Executor;
}

#[tokio::test]
#[ignore = "isolated purchase fixture"]
async fn purchase_status_versions_and_aliases_keep_old_cutoff() {
    let (_s, _f, site, _k, b) = setup().await;
    let q = site
        .call(
            &b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("page quote")),
            201,
        )
        .await;
    let mut prepared = Vec::new();
    for n in 0..3 {
        prepared.push(
            site.call(
                &b,
                Method::POST,
                "/v1/purchase-attempts",
                Some(prepare_request(&q, &format!("page prepared {n}"))),
                201,
            )
            .await,
        );
    }
    let base = format!("/v1/purchases?deployment_id={DEPLOYMENT}");
    let original = site.call(&b, Method::GET, &base, None, 200).await;
    let first = site
        .call(&b, Method::GET, &format!("{base}&limit=1"), None, 200)
        .await;
    assert_eq!(
        original["read_cutoff"]["revision"],
        first["read_cutoff"]["revision"]
    );
    site.call(
        &b,
        Method::POST,
        "/v1/purchases",
        Some(report_request(&q, &prepared[0], "page report")),
        202,
    )
    .await;
    site.call(
        &b,
        Method::POST,
        "/v1/purchases",
        Some(report_request(&q, &prepared[1], "page alias")),
        200,
    )
    .await;
    site.call(
        &b,
        Method::POST,
        "/v1/purchase-attempts",
        Some(prepare_request(&q, "page concurrent append")),
        201,
    )
    .await;
    let mut fixed = first["rows"].as_array().unwrap().clone();
    let mut cursor = first["next_cursor"].as_str().map(str::to_owned);
    while let Some(c) = cursor {
        let page = site
            .call(
                &b,
                Method::GET,
                &format!("{base}&limit=1&cursor={c}"),
                None,
                200,
            )
            .await;
        assert_eq!(page["read_cutoff"], first["read_cutoff"]);
        fixed.extend(page["rows"].as_array().unwrap().iter().cloned());
        cursor = page["next_cursor"].as_str().map(str::to_owned);
    }
    assert_eq!(Value::Array(fixed), original["rows"]);
    let fresh = site.call(&b, Method::GET, &base, None, 200).await;
    assert_eq!(fresh["rows"].as_array().unwrap().len(), 3);
    let submitted = fresh["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["submission"]["state"] == "submitted")
        .count();
    assert_eq!(submitted, 1);
    let alias = prepared[1]["purchase"]["purchase_id"].as_str().unwrap();
    let detail = site
        .call(
            &b,
            Method::GET,
            &format!("/v1/purchases/{alias}"),
            None,
            200,
        )
        .await;
    assert_eq!(
        detail["purchase_id"],
        prepared[0]["purchase"]["purchase_id"]
    );
}
