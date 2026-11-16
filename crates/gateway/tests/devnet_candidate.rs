//! Disposable fixtures, not live-provider or deployed-chain execution evidence.
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_storage::Store;
#[tokio::test]
#[ignore = "requires uniquely owned disposable55460 fixture; never an existing history database"]
async fn immutable_schema_and_authenticated_historical_example() {
    let url = std::env::var("SETL8_DEVNET_CANDIDATE_TEST_DATABASE_URL").unwrap();
    assert_eq!(
        url,
        "postgresql://127.0.0.1:55460/setl8_devnet_candidate_test"
    );
    let store = Store::connect(&url).await.unwrap();
    let marker: String = sqlx::query_scalar("SELECT current_setting('setl8.validation_fixture')")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(marker, "devnet-consumer-v1");
    store.migrate().await.unwrap();
    let extension = include_str!("../../../development_migrations/0002_devnet_rehearsal.sql");
    sqlx::raw_sql(extension)
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query("INSERT INTO devnet_rehearsal_schema(version,sha256) VALUES(1,$1)")
        .bind(digest(extension.as_bytes()))
        .execute(store.pool())
        .await
        .unwrap();
    assert!(
        sqlx::query("UPDATE devnet_rehearsal_schema SET sha256='changed'")
            .execute(store.pool())
            .await
            .is_err()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = setl8_gateway::router(store.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap();
    let origin = "http://127.0.0.1:5173";
    let get = |path: &str, cookie: Option<&str>| {
        let r = c
            .get(format!("{url}{path}"))
            .header("host", "127.0.0.1:8788")
            .header("origin", origin);
        if let Some(cookie) = cookie {
            r.header("cookie", cookie)
        } else {
            r
        }
    };
    let post = |path: &str, body: &Value, cookie: Option<&str>| {
        let r = c
            .post(format!("{url}{path}"))
            .header("host", "127.0.0.1:8788")
            .header("origin", origin)
            .json(body);
        if let Some(cookie) = cookie {
            r.header("cookie", cookie)
        } else {
            r
        }
    };
    let path = "/v1/devnet/rehearsal-settlements/A1";
    assert_eq!(get(path, None).send().await.unwrap().status(), 401);
    assert_eq!(
        get("/v1/devnet/execution/context", None)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let key = SigningKey::generate(&mut OsRng);
    let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
    let challenge = post("/v1/auth/challenge", &json!({"wallet":wallet}), None)
        .send()
        .await
        .unwrap();
    assert_eq!(challenge.status(), 200);
    let binding = challenge.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let challenge: Value = challenge.json().await.unwrap();
    let login=post("/v1/auth/login",&json!({"wallet":wallet,"challenge_id":challenge["challenge_id"],"message":challenge["message"],"signature_hex":hex::encode(key.sign(challenge["message"].as_str().unwrap().as_bytes()).to_bytes())}),Some(&binding)).send().await.unwrap();
    assert_eq!(login.status(), 200);
    let cookie = login
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .find(|s| s.starts_with("setl8_local_session="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let session: Value = login.json().await.unwrap();
    let r = get(path, Some(&cookie)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let body = r.bytes().await.unwrap();
    assert_eq!(
        digest(&body),
        "fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f"
    );
    let history: Value = serde_json::from_slice(&body).unwrap();
    assert_ne!(history["trader"], wallet);
    assert_eq!(history["limits"]["connected_owner_history"], false);
    assert_eq!(
        get("/v1/accounts", Some(&cookie))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["rows"],
        json!([])
    );
    let bad_origin = c
        .get(format!("{url}{path}"))
        .header("host", "127.0.0.1:8788")
        .header("origin", "http://unexpected.invalid")
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), 403);
    let oversized = c
        .post(format!("{url}/v1/auth/challenge"))
        .header("host", "127.0.0.1:8788")
        .header("origin", origin)
        .header("content-type", "application/json")
        .body("x".repeat(16385))
        .send()
        .await
        .unwrap();
    assert_eq!(oversized.status(), 413);
    let logout = post("/v1/auth/logout", &json!({}), Some(&cookie))
        .header("x-setl8-csrf", session["csrf_token"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 200);
    assert_eq!(get(path, Some(&cookie)).send().await.unwrap().status(), 401);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM accounts")
            .fetch_one(store.pool())
            .await
            .unwrap(),
        0
    );
    server.abort();
    let _ = server.await;
    store.pool().close().await;
}
