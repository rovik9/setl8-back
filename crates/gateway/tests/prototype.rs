//! Both profiles run against the isolated prototype DB, never the source DB.
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};
use setl8_gateway::{auth::Config, router_with_config};
use setl8_storage::Store;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

#[test]
fn only_explicit_numeric_profiles_and_strict_config() {
    let local = Config::local();
    local.validate().unwrap();
    assert_eq!(local.authority(), "127.0.0.1:8788");
    assert_eq!(local.session_cookie(), "setl8_local_session");
    assert_eq!(local.login_cookie(), "setl8_local_login");
    let mut prototype = local.clone();
    prototype.audience = "http://127.0.0.1:8790".into();
    prototype.validate().unwrap();
    assert_ne!(local.session_cookie(), prototype.session_cookie());
    assert_ne!(local.login_cookie(), prototype.login_cookie());
    for audience in [
        "http://localhost:8790",
        "http://0.0.0.0:8790",
        "http://127.0.0.1:8791",
        "http://127.0.0.1:08790",
        "http://127.0.0.1:8790/",
        "https://127.0.0.1:8790",
    ] {
        prototype.audience = audience.into();
        assert!(prototype.validate().is_err());
    }
    prototype.audience = "http://127.0.0.1:8790".into();
    for origin in [
        "null",
        "*",
        "http://localhost:5173",
        "http://127.0.0.1:05173",
        "http://127.0.0.1:5173/",
        "http://127.0.0.1:0",
    ] {
        prototype.browser_origin = origin.into();
        assert!(prototype.validate().is_err());
    }
    assert!(serde_json::from_value::<Config>(json!({"audience":"http://127.0.0.1:8790","browser_origin":"http://127.0.0.1:5173","admin_wallets":[],"listen":"0.0.0.0"})).is_err());
}

struct Site {
    base: String,
    config: Config,
    task: tokio::task::JoinHandle<()>,
}
impl Site {
    async fn start(store: Store, config: Config) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = router_with_config(store, config.clone()).unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { base, config, task }
    }
    async fn request(
        &self,
        client: &Client,
        jar: &BTreeMap<String, String>,
        method: Method,
        path: &str,
        body: Option<Value>,
        csrf: Option<&str>,
    ) -> Response {
        let mut request = client
            .request(method, format!("{}{path}", self.base))
            .header("host", self.config.authority())
            .header("origin", &self.config.browser_origin)
            .header(
                "cookie",
                jar.iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(csrf) = csrf {
            request = request.header("x-setl8-csrf", csrf);
        }
        request.send().await.unwrap()
    }
}
impl Drop for Site {
    fn drop(&mut self) {
        self.task.abort();
    }
}
fn receive(jar: &mut BTreeMap<String, String>, response: &Response, own: &Config) {
    for header in response.headers().get_all("set-cookie") {
        let text = header.to_str().unwrap();
        let (name, value) = text.split(';').next().unwrap().split_once('=').unwrap();
        assert!(
            name == own.session_cookie() || name == own.login_cookie(),
            "profile wrote a foreign cookie name"
        );
        if text.contains("Max-Age=0") {
            jar.remove(name);
        } else {
            jar.insert(name.to_owned(), value.to_owned());
        }
    }
}
async fn challenge(
    site: &Site,
    client: &Client,
    jar: &mut BTreeMap<String, String>,
    wallet: &str,
) -> Value {
    let response = site
        .request(
            client,
            jar,
            Method::POST,
            "/v1/auth/challenge",
            Some(json!({"wallet":wallet})),
            None,
        )
        .await;
    assert_eq!(response.status(), 200);
    receive(jar, &response, &site.config);
    response.json().await.unwrap()
}
async fn login(
    site: &Site,
    client: &Client,
    jar: &mut BTreeMap<String, String>,
    key: &SigningKey,
    challenge: &Value,
) -> Value {
    let response=site.request(client,jar,Method::POST,"/v1/auth/login",Some(json!({"wallet":bs58::encode(key.verifying_key().to_bytes()).into_string(),"challenge_id":challenge["challenge_id"],"message":challenge["message"],"signature_hex":hex::encode(key.sign(challenge["message"].as_str().unwrap().as_bytes()).to_bytes())})),None).await;
    assert_eq!(response.status(), 200);
    receive(jar, &response, &site.config);
    response.json().await.unwrap()
}
#[tokio::test]
#[ignore = "requires explicitly setup isolated prototype cluster; never source"]
async fn profile_cookie_challenge_login_logout_and_audience_isolation() {
    let url = std::env::var("SETL8_DATABASE_URL").unwrap();
    assert_eq!(url, "postgresql://127.0.0.1:55450/setl8_back_prototype");
    let store = Store::connect(&url).await.unwrap();
    let identity: (String, String) = sqlx::query_as(
        "SELECT current_setting('setl8.prototype'),current_setting('data_directory')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(identity.0, "setl8-prototype-v1");
    assert_eq!(
        PathBuf::from(identity.1).canonicalize().unwrap(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.local/prototype/postgres")
            .canonicalize()
            .unwrap()
    );
    let local = Site::start(store.clone(), Config::local()).await;
    let mut prototype_config = Config::local();
    prototype_config.audience = "http://127.0.0.1:8790".into();
    let prototype = Site::start(store, prototype_config).await;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let mut jar = BTreeMap::new();
    let key = SigningKey::generate(&mut OsRng);
    let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
    // Simulate the same host-wide browser jar: ports do not isolate cookies.
    let lc = challenge(&local, &client, &mut jar, &wallet).await;
    let original_binding = jar[local.config.login_cookie()].clone();
    let pc = challenge(&prototype, &client, &mut jar, &wallet).await;
    assert!(jar[local.config.login_cookie()] == original_binding);
    assert!(lc["audience"] != pc["audience"]);
    let ll = login(&local, &client, &mut jar, &key, &lc).await;
    let source_token = jar[local.config.session_cookie()].clone();
    let pl = login(&prototype, &client, &mut jar, &key, &pc).await;
    assert!(jar[local.config.session_cookie()] == source_token);
    assert_eq!(jar.len(), 2);
    for site in [&local, &prototype] {
        assert_eq!(
            site.request(&client, &jar, Method::GET, "/v1/auth/session", None, None)
                .await
                .status(),
            200
        );
        let wrong = client
            .get(format!("{}/v1/auth/session", site.base))
            .header("host", "localhost:8790")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 403);
        let wrong = client
            .get(format!("{}/healthz", site.base))
            .header("host", site.config.authority())
            .header("origin", "http://localhost:5173")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 403);
        let missing = client
            .get(format!("{}/v1/accounts", site.base))
            .header("host", site.config.authority())
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 401);
    }
    let mut substituted = BTreeMap::new();
    substituted.insert(prototype.config.session_cookie().to_owned(), source_token);
    assert_eq!(
        prototype
            .request(
                &client,
                &substituted,
                Method::GET,
                "/v1/auth/session",
                None,
                None
            )
            .await
            .status(),
        401
    );
    // Logging out the prototype clears only its cookie and leaves the default session live.
    let response = prototype
        .request(
            &client,
            &jar,
            Method::POST,
            "/v1/auth/logout",
            Some(json!({})),
            pl["csrf_token"].as_str(),
        )
        .await;
    assert_eq!(response.status(), 200);
    receive(&mut jar, &response, &prototype.config);
    assert_eq!(jar.len(), 1);
    assert_eq!(
        local
            .request(&client, &jar, Method::GET, "/v1/auth/session", None, None)
            .await
            .status(),
        200
    );
    // And the other direction, with another prototype login still active.
    let pc = challenge(&prototype, &client, &mut jar, &wallet).await;
    let pl = login(&prototype, &client, &mut jar, &key, &pc).await;
    let response = local
        .request(
            &client,
            &jar,
            Method::POST,
            "/v1/auth/logout",
            Some(json!({})),
            ll["csrf_token"].as_str(),
        )
        .await;
    assert_eq!(response.status(), 200);
    receive(&mut jar, &response, &local.config);
    assert_eq!(
        prototype
            .request(&client, &jar, Method::GET, "/v1/auth/session", None, None)
            .await
            .status(),
        200
    );
    let response = prototype
        .request(
            &client,
            &jar,
            Method::POST,
            "/v1/auth/logout",
            Some(json!({})),
            pl["csrf_token"].as_str(),
        )
        .await;
    assert_eq!(response.status(), 200);
    receive(&mut jar, &response, &prototype.config);
    assert!(jar.is_empty());
}
