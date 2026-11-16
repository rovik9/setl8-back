//! Disposable authentication against only the newly authorized read/report-only local service.
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use reqwest::{Client, Method, RequestBuilder};
use serde_json::{json, Value};

const BASE: &str = "http://127.0.0.1:8791";
const ORIGIN: &str = "http://127.0.0.1:5174";
fn request(c: &Client, method: Method, path: &str) -> RequestBuilder {
    c.request(method, format!("{BASE}{path}"))
        .header("origin", ORIGIN)
}
async fn login(c: &Client) -> (String, String) {
    let key = SigningKey::generate(&mut OsRng);
    let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
    let r = request(c, Method::POST, "/v1/auth/challenge")
        .json(&json!({"wallet":wallet}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let binding = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert!(binding.starts_with("setl8_p30_login="));
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["audience"], BASE);
    let signature = hex::encode(
        key.sign(v["message"].as_str().unwrap().as_bytes())
            .to_bytes(),
    );
    let r=request(c,Method::POST,"/v1/auth/login").header("cookie",binding).json(&json!({"wallet":wallet,"challenge_id":v["challenge_id"],"message":v["message"],"signature_hex":signature})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let cookie = r
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|s| s.starts_with("setl8_p30_session="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let v: Value = r.json().await.unwrap();
    (cookie, v["csrf_token"].as_str().unwrap().to_owned())
}
#[tokio::test]
#[ignore = "requires newly started guarded P30 observer service; never targets source/prototype"]
async fn actual_disabled_profile_auth_cors_owner_scope_and_session_revocation() {
    assert_eq!(std::env::var("SETL8_P30_RUNNING_SMOKE").as_deref(), Ok("1"));
    let c = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap();
    let page = "/v1/owned-accounts?deployment_id=p30-devnet-rehearsal-v1";
    assert_eq!(
        request(&c, Method::GET, "/healthz")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        request(&c, Method::GET, page)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let r = request(&c, Method::OPTIONS, page)
        .header("access-control-request-method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(r.headers()["access-control-allow-origin"], ORIGIN);
    assert_eq!(r.headers()["access-control-allow-credentials"], "true");
    let r = c
        .get(format!("{BASE}{page}"))
        .header("origin", "http://127.0.0.1:5173")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    assert!(!r.headers().contains_key("access-control-allow-origin"));
    assert_eq!(
        request(&c, Method::GET, page)
            .header("host", "localhost:8791")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let (cookie, csrf) = login(&c).await;
    let r = request(&c, Method::GET, page)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["rows"], json!([]));
    assert_eq!(v["evidence_purpose"], "chain_observation");
    assert_eq!(
        v["deployment"]["sdk_artifact_sha256"],
        "b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f"
    );
    let actual_a1="/v1/owned-accounts/866fe9d30897a81d787a5653f481d2a432d4f4fed2d018a0898d464c7427ec49?deployment_id=p30-devnet-rehearsal-v1";
    assert_eq!(
        request(&c, Method::GET, actual_a1)
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let quote = json!({"deployment_id":"p30-devnet-rehearsal-v1","request_id":"a".repeat(64),"tier_index":"0","mint":"2kBKxj3TYz2UbQfVcJ5xBbWscC5hrALq7MLzJi3c1fTx"});
    assert_eq!(
        request(&c, Method::POST, "/v1/purchase-quotes")
            .header("cookie", &cookie)
            .json(&quote)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let r = request(&c, Method::POST, "/v1/purchase-quotes")
        .header("cookie", &cookie)
        .header("x-setl8-csrf", &csrf)
        .json(&quote)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 503);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"]["code"], "purchase_preparation_disabled");
    let r = request(&c, Method::GET, "/v1/status")
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["quote_admission"], "disabled");
    assert_eq!(v["chain_submission"], "disabled");
    assert_eq!(
        request(&c, Method::POST, "/v1/auth/logout")
            .header("cookie", &cookie)
            .header("x-setl8-csrf", &csrf)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        request(&c, Method::GET, page)
            .header("cookie", cookie)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
}
