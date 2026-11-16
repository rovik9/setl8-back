//! Login signatures authenticate a browser only; SDK trading bytes remain separate.
use crate::{
    error::{ApiError, ApiResult},
    App,
};
use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use ed25519_dalek::{Signature, VerifyingKey};
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use serde_json::{json, Value};
use setl8_common::digest;
use sqlx::Row;
use std::collections::BTreeSet;
use subtle::ConstantTimeEq;

pub const SESSION_COOKIE: &str = "setl8_local_session";
const LOGIN_COOKIE: &str = "setl8_local_login";
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub audience: String,
    pub browser_origin: String,
    pub admin_wallets: Vec<String>,
}
impl Config {
    pub fn local() -> Self {
        Self {
            audience: "http://127.0.0.1:8788".into(),
            browser_origin: "http://127.0.0.1:5173".into(),
            admin_wallets: Vec::new(),
        }
    }
    pub fn authority(&self) -> &str {
        self.audience
            .strip_prefix("http://")
            .expect("validated audience")
    }
    pub fn session_cookie(&self) -> &'static str {
        if self.audience == crate::dev3000::AUDIENCE {
            return "setl8_dev3000_session";
        }
        if self.audience == "http://127.0.0.1:8791" {
            return "setl8_p30_session";
        }
        if self.audience == "http://127.0.0.1:8790" {
            "setl8_prototype_session"
        } else {
            SESSION_COOKIE
        }
    }
    pub fn login_cookie(&self) -> &'static str {
        if self.audience == crate::dev3000::AUDIENCE {
            return "setl8_dev3000_login";
        }
        if self.audience == "http://127.0.0.1:8791" {
            return "setl8_p30_login";
        }
        if self.audience == "http://127.0.0.1:8790" {
            "setl8_prototype_login"
        } else {
            LOGIN_COOKIE
        }
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            matches!(
                self.audience.as_str(),
                "http://127.0.0.1:8788"
                    | "http://127.0.0.1:8790"
                    | "http://127.0.0.1:8791"
                    | "http://localhost:8792"
            ),
            "only the explicit local or prototype loopback audience is supported"
        );
        anyhow::ensure!(
            self.audience != "http://127.0.0.1:8791"
                || (self.browser_origin == "http://127.0.0.1:5174"
                    && self.admin_wallets.is_empty()),
            "fixed P30 origin and no admin wallets"
        );
        if self.audience == crate::dev3000::AUDIENCE {
            anyhow::ensure!(
                self.browser_origin == crate::dev3000::ORIGIN && self.admin_wallets.is_empty(),
                "fixed localhost3000 origin and no administrators"
            );
            return Ok(());
        }
        // Explicit numeric loopback origin: no wildcard, credentials, path, DNS or null origin.
        let port = self
            .browser_origin
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.parse::<u16>().ok());
        anyhow::ensure!(
            port.is_some_and(|p| p > 0)
                && self.browser_origin == format!("http://127.0.0.1:{}", port.unwrap()),
            "browser_origin must be an exact loopback HTTP origin"
        );
        anyhow::ensure!(self.admin_wallets.len() <= 32, "admin list limit");
        for w in &self.admin_wallets {
            wallet_bytes(w).map_err(|_| anyhow::anyhow!("invalid admin wallet"))?;
        }
        let unique: BTreeSet<_> = self.admin_wallets.iter().collect();
        anyhow::ensure!(
            unique.len() == self.admin_wallets.len(),
            "duplicate admin wallet"
        );
        Ok(())
    }
}
pub fn random_hex() -> ApiResult<String> {
    let mut bytes = [0u8; 32];
    OsRng.try_fill_bytes(&mut bytes).map_err(|_| {
        ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "entropy_unavailable",
            "Authentication unavailable",
        )
    })?;
    Ok(hex::encode(bytes))
}
pub fn wallet_bytes(s: &str) -> ApiResult<[u8; 32]> {
    if !(32..=44).contains(&s.len()) {
        return Err(ApiError::invalid());
    }
    let b: [u8; 32] = bs58::decode(s)
        .into_vec()
        .map_err(|_| ApiError::invalid())?
        .try_into()
        .map_err(|_| ApiError::invalid())?;
    let k = VerifyingKey::from_bytes(&b).map_err(|_| ApiError::invalid())?;
    if k.is_weak() || bs58::encode(b).into_string() != s {
        return Err(ApiError::invalid());
    }
    Ok(b)
}
pub fn hex_id(s: &str) -> ApiResult<()> {
    if s.len() != 64
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(ApiError::invalid());
    }
    Ok(())
}
pub fn cookie(headers: &HeaderMap, name: &str) -> ApiResult<Option<String>> {
    let mut found = None;
    for h in headers.get_all("cookie") {
        let h = h.to_str().map_err(|_| ApiError::invalid())?;
        if h.len() > 4096 {
            return Err(ApiError::invalid());
        }
        for p in h.split(';') {
            if let Some((n, v)) = p.trim().split_once('=') {
                if n == name {
                    if found.is_some() {
                        return Err(ApiError::auth());
                    }
                    hex_id(v).map_err(|_| ApiError::auth())?;
                    found = Some(v.to_owned());
                }
            }
        }
    }
    Ok(found)
}
fn set_cookie(name: &str, value: &str, max_age: u32) -> HeaderValue {
    // Explicit HTTP-loopback development cookie; future TLS hosting is a new configuration contract.
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}")
        .parse()
        .unwrap()
}
pub fn csrf(token: &str) -> String {
    digest(format!("Setl8/browser-csrf/v1:{token}").as_bytes())
}
#[derive(Clone)]
pub struct Identity {
    pub wallet_hex: String,
    pub wallet: String,
    pub admin: bool,
    pub token_hash: String,
    pub csrf: String,
    pub expires_unix_s: String,
}
impl Identity {
    pub fn json(&self) -> Value {
        json!({"api_version":"1","wallet":self.wallet,"wallet_hex":self.wallet_hex,"admin_read":self.admin,"expires_unix_s":self.expires_unix_s,"csrf_token":self.csrf,"trading_authority":"actual_trader_signature_per_intent","lifecycle_application":"operator_only"})
    }
}
pub async fn identity(app: &App, headers: &HeaderMap) -> ApiResult<Identity> {
    let token = cookie(headers, app.config.session_cookie())?.ok_or_else(ApiError::auth)?;
    let token_hash = digest(token.as_bytes());
    let row=sqlx::query("SELECT wallet,floor(extract(epoch FROM expires_at))::bigint::text AS expiry FROM auth_sessions WHERE token_sha256=$1 AND audience=$2 AND revoked_at IS NULL AND expires_at>clock_timestamp()")
        .bind(&token_hash).bind(&app.config.audience).fetch_optional(app.store.pool()).await?.ok_or_else(ApiError::auth)?;
    let wallet_hex: String = row.get("wallet");
    let bytes = hex::decode(&wallet_hex).map_err(|_| ApiError::auth())?;
    let wallet = bs58::encode(bytes).into_string();
    let admin = app.config.admin_wallets.contains(&wallet);
    Ok(Identity {
        wallet_hex,
        wallet,
        admin,
        token_hash,
        csrf: csrf(&token),
        expires_unix_s: row.get("expiry"),
    })
}
pub async fn session_live(app: &App, id: &Identity) -> ApiResult<()> {
    let live:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM auth_sessions WHERE token_sha256=$1 AND audience=$2 AND revoked_at IS NULL AND expires_at>clock_timestamp())")
        .bind(&id.token_hash).bind(&app.config.audience).fetch_one(app.store.pool()).await?;
    if !live {
        return Err(ApiError::auth());
    }
    Ok(())
}
pub fn require_csrf(headers: &HeaderMap, id: &Identity) -> ApiResult<()> {
    let supplied = headers
        .get("x-setl8-csrf")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if supplied.as_bytes().ct_eq(id.csrf.as_bytes()).unwrap_u8() != 1 {
        return Err(ApiError::forbidden());
    }
    Ok(())
}
// Database-wide counters serialize concurrent attempts, persist across restarts,
// and retain at most ten minutes of bounded per-wallet challenge scopes.
async fn rate(app: &App, scope: &str, max: i32) -> ApiResult<()> {
    let n:i32=sqlx::query_scalar("INSERT INTO auth_rate_limits(scope,bucket,attempts) VALUES($1,floor(extract(epoch FROM clock_timestamp())/60)::bigint,1) ON CONFLICT(scope) DO UPDATE SET attempts=CASE WHEN auth_rate_limits.bucket=EXCLUDED.bucket THEN least(auth_rate_limits.attempts+1,10000) ELSE 1 END,bucket=EXCLUDED.bucket RETURNING attempts")
        .bind(scope).fetch_one(app.store.pool()).await?;
    if n > max {
        return Err(ApiError::busy());
    }
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChallengeRequest {
    pub wallet: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub challenge_id: String,
    pub wallet: String,
    pub message: String,
    pub signature_hex: String,
}
pub async fn challenge(
    State(app): State<App>,
    Json(body): Json<ChallengeRequest>,
) -> ApiResult<Response> {
    rate(&app, "challenge-global", 120).await?;
    let wallet = wallet_bytes(&body.wallet)?;
    rate(&app, &format!("challenge:{}", hex::encode(wallet)), 5).await?;
    let mut tx = app.store.pool().begin().await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM auth_rate_limits WHERE bucket<floor(extract(epoch FROM clock_timestamp())/60)::bigint-10").execute(&mut *tx).await?;
    sqlx::query("DELETE FROM auth_challenges WHERE expires_at<=clock_timestamp()")
        .execute(&mut *tx)
        .await?;
    // Bound global challenge/session tables under a shared capacity lock.
    sqlx::query("SELECT pg_advisory_xact_lock(7041001)")
        .execute(&mut *tx)
        .await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM auth_challenges")
        .fetch_one(&mut *tx)
        .await?;
    if n >= 256 {
        return Err(ApiError::busy());
    }
    let t = sqlx::query("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint AS issued")
        .fetch_one(&mut *tx)
        .await?;
    let issued: i64 = t.get("issued");
    let expiry = issued + 120;
    let challenge_id = random_hex()?;
    let nonce = random_hex()?;
    let browser = random_hex()?;
    let message=format!("Setl8 Wallet Login v1\nPurpose: authenticate browser reads; no order or transaction authorization\nWallet: {}\nAudience: {}\nBrowser-Origin: {}\nChallenge: {}\nNonce: {}\nIssued-Unix-Seconds: {}\nExpires-Unix-Seconds: {}",body.wallet,app.config.audience,app.config.browser_origin,challenge_id,nonce,issued,expiry);
    sqlx::query("INSERT INTO auth_challenges(challenge_id,wallet,browser_sha256,audience,message,issued_at,expires_at) VALUES($1,$2,$3,$4,$5,timestamptz 'epoch'+$6::bigint*interval '1 second',timestamptz 'epoch'+$7::bigint*interval '1 second')")
        .bind(&challenge_id).bind(hex::encode(wallet)).bind(digest(browser.as_bytes())).bind(&app.config.audience).bind(&message).bind(issued).bind(expiry).execute(&mut *tx).await?;
    tx.commit().await?;
    let mut r=Json(json!({"api_version":"1","challenge_id":challenge_id,"wallet":body.wallet,"audience":app.config.audience,"browser_origin":app.config.browser_origin,"issued_unix_s":issued.to_string(),"expires_unix_s":expiry.to_string(),"message":message,"encoding":"utf8","signature_encoding":"hex_ed25519_64_bytes"})).into_response();
    r.headers_mut().append(
        "set-cookie",
        set_cookie(app.config.login_cookie(), &browser, 120),
    );
    Ok(r)
}
pub async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> ApiResult<Response> {
    rate(&app, "login-global", 240).await?;
    hex_id(&body.challenge_id)?;
    let wallet = wallet_bytes(&body.wallet)?;
    let browser = cookie(&headers, app.config.login_cookie())?.ok_or_else(ApiError::auth)?;
    if body.message.len() > 2048
        || body.signature_hex.len() != 128
        || !body
            .message
            .lines()
            .any(|line| line == format!("Browser-Origin: {}", app.config.browser_origin))
    {
        return Err(ApiError::auth());
    }
    let mut tx = app.store.pool().begin().await?;
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut *tx)
        .await?;
    let row=sqlx::query("SELECT wallet,browser_sha256,audience,message FROM auth_challenges WHERE challenge_id=$1 AND consumed_at IS NULL AND expires_at>clock_timestamp() FOR UPDATE")
        .bind(&body.challenge_id).fetch_optional(&mut *tx).await?.ok_or_else(ApiError::auth)?;
    if row.get::<String, _>("wallet") != hex::encode(wallet)
        || row.get::<String, _>("browser_sha256") != digest(browser.as_bytes())
        || row.get::<String, _>("audience") != app.config.audience
        || row.get::<String, _>("message") != body.message
    {
        return Err(ApiError::auth());
    }
    let signature = hex::decode(&body.signature_hex)
        .ok()
        .and_then(|b| Signature::from_slice(&b).ok())
        .ok_or_else(ApiError::auth)?;
    VerifyingKey::from_bytes(&wallet)
        .map_err(|_| ApiError::auth())?
        .verify_strict(body.message.as_bytes(), &signature)
        .map_err(|_| ApiError::auth())?;
    sqlx::query("SELECT pg_advisory_xact_lock(7041001)")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM auth_sessions WHERE expires_at<=clock_timestamp() OR revoked_at IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?;
    let counts = sqlx::query(
        "SELECT count(*) AS total,count(*) FILTER(WHERE wallet=$1) AS own FROM auth_sessions",
    )
    .bind(hex::encode(wallet))
    .fetch_one(&mut *tx)
    .await?;
    if counts.get::<i64, _>("total") >= 4096 || counts.get::<i64, _>("own") >= 16 {
        return Err(ApiError::busy());
    }
    // Recheck database time after the row/capacity locks, immediately before consumption.
    let n=sqlx::query("UPDATE auth_challenges SET consumed_at=clock_timestamp() WHERE challenge_id=$1 AND consumed_at IS NULL AND expires_at>clock_timestamp()")
        .bind(&body.challenge_id).execute(&mut *tx).await?;
    if n.rows_affected() != 1 {
        return Err(ApiError::auth());
    }
    let token = random_hex()?;
    let expiry:String=sqlx::query_scalar("INSERT INTO auth_sessions(token_sha256,wallet,audience,expires_at) VALUES($1,$2,$3,clock_timestamp()+interval '1 hour') RETURNING floor(extract(epoch FROM expires_at))::bigint::text")
        .bind(digest(token.as_bytes())).bind(hex::encode(wallet)).bind(&app.config.audience).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    let mut r=Json(json!({"api_version":"1","wallet":body.wallet,"expires_unix_s":expiry,"csrf_token":csrf(&token)})).into_response();
    r.headers_mut().append(
        "set-cookie",
        set_cookie(app.config.session_cookie(), &token, 3600),
    );
    r.headers_mut()
        .append("set-cookie", set_cookie(app.config.login_cookie(), "", 0));
    Ok(r)
}
pub async fn session(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    Ok(Json(identity(&app, &headers).await?.json()))
}
pub async fn logout(State(app): State<App>, headers: HeaderMap) -> ApiResult<Response> {
    let id = identity(&app, &headers).await?;
    require_csrf(&headers, &id)?;
    sqlx::query("UPDATE auth_sessions SET revoked_at=clock_timestamp() WHERE token_sha256=$1")
        .bind(&id.token_hash)
        .execute(app.store.pool())
        .await?;
    let mut r = Json(json!({"api_version":"1","logged_out":true})).into_response();
    r.headers_mut()
        .append("set-cookie", set_cookie(app.config.session_cookie(), "", 0));
    Ok(r)
}
pub async fn logout_all(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let id = identity(&app, &headers).await?;
    require_csrf(&headers, &id)?;
    sqlx::query("UPDATE auth_sessions SET revoked_at=clock_timestamp() WHERE wallet=$1 AND revoked_at IS NULL").bind(&id.wallet_hex).execute(app.store.pool()).await?;
    Ok(Json(
        json!({"api_version":"1","all_wallet_sessions_revoked":true}),
    ))
}
