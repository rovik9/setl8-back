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
    p30: bool,
}
impl Drop for Site {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Site {
    async fn start_p30(store: Store) -> Self {
        let router = setl8_gateway::router_with_p30_fixture(store).await.unwrap();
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
            p30: true,
        }
    }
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
            p30: false,
        }
    }
    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .header(
                "host",
                if self.p30 {
                    "127.0.0.1:8791"
                } else {
                    "127.0.0.1:8788"
                },
            )
            .header(
                "origin",
                if self.p30 {
                    "http://127.0.0.1:5174"
                } else {
                    "http://127.0.0.1:5173"
                },
            )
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
            .find(|s| {
                s.starts_with(if self.p30 {
                    "setl8_p30_session="
                } else {
                    "setl8_local_session="
                })
            })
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

#[tokio::test]
#[ignore = "only p30 isolated disposable fixture validator"]
async fn p30_auth_owner_scope_fixed_pages_and_provenance() {
    let store = store().await;
    let f = Fixtures::install(store.clone(), 100_000).await.unwrap();
    assert!(setl8_gateway::purchase::observed::guard(&store)
        .await
        .is_err());
    let a = key();
    let b = key();
    let wallet = a.verifying_key().to_bytes();
    f.catalog(wallet, [42; 32], 30_000_000).await.unwrap();
    f.catalog(b.verifying_key().to_bytes(), [43; 32], 30_000_000)
        .await
        .unwrap();
    f.ownership(wallet, [42; 32], 1).await.unwrap();
    f.ownership(wallet, [43; 32], 1).await.unwrap();
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM purchase_clock")
        .fetch_one(store.pool())
        .await
        .unwrap();
    f.ownership(wallet, [43; 32], 1).await.unwrap();
    assert_eq!(
        revision,
        sqlx::query_scalar::<_, i64>("SELECT revision FROM purchase_clock")
            .fetch_one(store.pool())
            .await
            .unwrap()
    );
    let site = Site::start_p30(store.clone()).await;
    let preflight = site
        .request(Method::OPTIONS, "/v1/owned-accounts")
        .header("access-control-request-method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert_eq!(
        preflight.headers()["access-control-allow-origin"],
        "http://127.0.0.1:5174"
    );
    assert_eq!(
        preflight.headers()["access-control-allow-credentials"],
        "true"
    );
    read(
        site.request(
            Method::GET,
            &format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}"),
        )
        .send()
        .await
        .unwrap(),
        401,
    )
    .await;
    read(
        site.request(Method::GET, "/v1/status")
            .header("host", "127.0.0.1:8788")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    read(
        site.request(Method::GET, "/v1/status")
            .header("origin", "http://127.0.0.1:5173")
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    let owner = site.login(&a).await;
    assert_eq!(owner.wallet, wallet);
    let other = site.login(&b).await;
    assert!(owner.cookie.starts_with("setl8_p30_session="));
    let base = format!("/v1/owned-accounts?deployment_id={DEPLOYMENT}");
    let all = site.call(&owner, Method::GET, &base, None, 200).await;
    assert_eq!(all["evidence_purpose"], "synthetic_test");
    assert_eq!(all["rows"].as_array().unwrap().len(), 2);
    assert_eq!(
        site.call(&other, Method::GET, &base, None, 200).await["rows"],
        json!([])
    );
    site.call(
        &other,
        Method::GET,
        &format!(
            "/v1/owned-accounts/{}?deployment_id={DEPLOYMENT}",
            hex::encode([42; 32])
        ),
        None,
        404,
    )
    .await;
    let first = site
        .call(&owner, Method::GET, &format!("{base}&limit=1"), None, 200)
        .await;
    let cursor = first["next_cursor"].as_str().unwrap();
    site.call(
        &other,
        Method::GET,
        &format!("{base}&limit=1&cursor={cursor}"),
        None,
        400,
    )
    .await;
    f.ownership(wallet, [43; 32], 3).await.unwrap();
    f.ownership(wallet, [44; 32], 1).await.unwrap();
    let second = site
        .call(
            &owner,
            Method::GET,
            &format!("{base}&limit=1&cursor={cursor}"),
            None,
            200,
        )
        .await;
    assert_eq!(second["read_cutoff"], first["read_cutoff"]);
    assert_eq!(json!([first["rows"][0], second["rows"][0]]), all["rows"]);
    site.call(&owner, Method::GET, &format!("{base}&limit=101"), None, 400)
        .await;
    read(
        site.request(Method::GET, &format!("{base}&cursor={}", "a".repeat(5000)))
            .header("cookie", &owner.cookie)
            .send()
            .await
            .unwrap(),
        414,
    )
    .await;
    // Independent raw evidence is durable and immutable; a caller digest cannot override bytes.
    let raw = b"synthetic_test raw capture only";
    let hash = digest(raw);
    sqlx::query(
        "INSERT INTO purchase_evidence_blobs(sha256,raw) VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(&hash)
    .bind(raw.as_slice())
    .execute(store.pool())
    .await
    .unwrap();
    assert!(
        sqlx::query("INSERT INTO purchase_evidence_blobs(sha256,raw) VALUES($1,$2)")
            .bind("0".repeat(64))
            .bind(raw.as_slice())
            .execute(store.pool())
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM purchase_evidence_blobs WHERE sha256=$1")
            .bind(&hash)
            .execute(store.pool())
            .await
            .is_err()
    );
    // Normal construction remains disabled even if given the new audience.
    let normal =
        router_with_config(store.clone(), setl8_gateway::purchase::observed::config()).unwrap();
    drop(normal);
    assert!(setl8_gateway::router_with_p30_observed(
        store,
        setl8_gateway::purchase::observed::config()
    )
    .await
    .is_err());
}

#[tokio::test]
#[ignore = "only after trusted importer in disposable p30 fixture"]
async fn p30_imported_public_dto_conformance() {
    use std::collections::BTreeSet;
    let store = store().await;
    let (raw,hash):(Value,String)=sqlx::query_as("SELECT payload,sha256 FROM purchase_versions WHERE kind='ownership' AND wallet='66afee67d137b3bf254fc90a0c8bd64d84affdf00d8da2f1bc2754ee62e5ff04' ORDER BY revision DESC LIMIT 1").fetch_one(store.pool()).await.unwrap();
    assert_eq!(digest(&serde_json::to_vec(&raw).unwrap()), hash);
    assert!(raw.get("origin_evidence").is_some());
    let public = setl8_gateway::purchase::dto::owned(raw.clone()).unwrap();
    fn keys(v: &Value) -> BTreeSet<&str> {
        v.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
    }
    assert_eq!(
        keys(&public),
        BTreeSet::from([
            "account",
            "account_address",
            "trader",
            "challenge_id",
            "tier_index",
            "account_size_micro_usd",
            "opened_phase",
            "opened_time_unix_s",
            "origin",
            "current_chain_state",
            "evaluator",
            "terminal_admission"
        ])
    );
    assert_eq!(
        keys(&public["current_chain_state"]),
        BTreeSet::from([
            "phase",
            "status_code",
            "ruleset_version",
            "snapshot",
            "basis"
        ])
    );
    assert_eq!(
        keys(&public["current_chain_state"]["snapshot"]),
        BTreeSet::from([
            "observation_id",
            "context_slots",
            "minimum_context_slot",
            "rpc_response_sha256",
            "commitment",
            "received_unix_ns",
            "timestamp_basis",
            "trust_policy_sha256",
            "evidence",
            "corroboration"
        ])
    );
    assert!(public["current_chain_state"]["snapshot"]
        .get("received_unix_ns_per_source")
        .is_none());
    assert_eq!(public["origin"]["history"], "verified_origin_only");
    assert_eq!(public["evaluator"]["registration"], "blocked");
    assert_eq!(public["terminal_admission"]["enabled"], false);
    assert_eq!(
        public["current_chain_state"]["snapshot"]["context_slots"],
        raw["current_chain_state"]["snapshot"]["context_slots"]
    );
    assert_eq!(digest(&serde_json::to_vec(&raw).unwrap()), hash);
}

#[tokio::test]
#[ignore = "only p30 isolated disposable fixture validator"]
async fn p30_attempt_unknown_repayment_guard_restart_csrf_and_limits() {
    let store = store().await;
    let f = Fixtures::install(store.clone(), 100_000).await.unwrap();
    let k = key();
    f.catalog(k.verifying_key().to_bytes(), [51; 32], 30_000_000)
        .await
        .unwrap();
    let old = Site::start(store.clone(), Some(f)).await;
    let old_b = old.login(&k).await;
    let quote = old
        .call(
            &old_b,
            Method::POST,
            "/v1/purchase-quotes",
            Some(quote_request("p30 fixture quote")),
            201,
        )
        .await;
    let prepared = old
        .call(
            &old_b,
            Method::POST,
            "/v1/purchase-attempts",
            Some(prepare_request(&quote, "p30 fixture attempt")),
            201,
        )
        .await;
    let attempt = prepared["purchase"]["purchase_id"].as_str().unwrap();
    drop(old);
    let site = Site::start_p30(store.clone()).await;
    let browser = site.login(&k).await;
    site.call(
        &browser,
        Method::GET,
        &format!("/v1/purchase-catalog?deployment_id={DEPLOYMENT}"),
        None,
        503,
    )
    .await;
    site.call(
        &browser,
        Method::POST,
        "/v1/purchase-quotes",
        Some(quote_request("disabled quote")),
        503,
    )
    .await;
    site.call(
        &browser,
        Method::POST,
        "/v1/purchase-attempts",
        Some(prepare_request(&quote, "disabled prepare")),
        503,
    )
    .await;
    let path = format!("/v1/purchase-attempts/{attempt}/uncertain");
    let body = json!({"request_id":rid("p30 uncertain")});
    read(
        site.request(Method::POST, &path)
            .header("cookie", &browser.cookie)
            .json(&body)
            .send()
            .await
            .unwrap(),
        403,
    )
    .await;
    site.call(&browser, Method::POST, &path, Some(body.clone()), 200)
        .await;
    drop(site);
    let site = Site::start_p30(
        Store::connect("postgresql://127.0.0.1:55451/setl8_purchase_fixture")
            .await
            .unwrap(),
    )
    .await;
    let recovered = site
        .call(
            &browser,
            Method::GET,
            &format!("/v1/purchases/{attempt}"),
            None,
            200,
        )
        .await;
    assert_eq!(recovered["submission"]["state"], "unknown");
    assert_eq!(
        recovered["recovery"]["action"],
        "reconcile_before_repayment"
    );
    assert!(recovered["verification"]["actual_charge"].is_null());
    let duplicate = site
        .call(&browser, Method::POST, &path, Some(body.clone()), 200)
        .await;
    assert_eq!(duplicate["duplicate"], true);
    let stranger = site.login(&key()).await;
    site.call(
        &stranger,
        Method::GET,
        &format!("/v1/purchases/{attempt}"),
        None,
        404,
    )
    .await;
    let report = report_request(&quote, &prepared, "p30 report tracked only");
    site.call(&browser, Method::POST, "/v1/purchases", Some(report), 202)
        .await;
    read(
        site.request(Method::POST, "/v1/purchase-quotes")
            .header("cookie", &browser.cookie)
            .header("x-setl8-csrf", &browser.csrf)
            .json(&json!({"oversize":"x".repeat(5000)}))
            .send()
            .await
            .unwrap(),
        413,
    )
    .await;
    let mut limited = false;
    for _ in 0..12 {
        let response = site
            .request(Method::POST, &path)
            .header("cookie", &browser.cookie)
            .header("x-setl8-csrf", &browser.csrf)
            .json(&body)
            .send()
            .await
            .unwrap();
        if response.status() == 429 {
            limited = true;
            break;
        }
        assert_eq!(response.status(), 200);
    }
    assert!(limited);
    site.call(
        &browser,
        Method::POST,
        "/v1/auth/logout",
        Some(json!({})),
        200,
    )
    .await;
    site.call(
        &browser,
        Method::GET,
        &format!("/v1/purchases/{attempt}"),
        None,
        401,
    )
    .await;
}
