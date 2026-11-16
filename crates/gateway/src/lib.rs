//! Loopback wallet authentication and authorized recording/account reads.
pub mod auth;
pub mod dev3000;
pub mod devnet_execution;
mod devnet_history;
pub mod error;
pub mod history;
#[cfg(feature = "practice-presentation")]
pub mod practice;
#[cfg(feature = "practice-presentation")]
mod practice_config;
pub mod preparation;
pub mod purchase;
pub mod reads;
pub mod updates;
mod vault_status;
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Request, State},
    http::{HeaderMap, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use error::{ApiError, ApiResult};
use serde_json::{json, Value};
use setl8_common::{Input, SignedIntent};
use setl8_evaluator_service::verify_intent;
use setl8_storage::Store;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
#[derive(Clone)]
pub struct App {
    pub store: Store,
    pub config: Arc<auth::Config>,
    pub connections: updates::Connections,
    pub stopping: Arc<AtomicBool>,
    pub(crate) purchase: purchase::Capability,
    pub(crate) preparation: Option<Arc<preparation::Candidate>>,
    vault_status: vault_status::Cache,
    requests: Arc<Semaphore>,
    rate: Arc<Mutex<(Instant, u32)>>,
}
pub fn router(store: Store) -> Router {
    router_with_config(store, auth::Config::local()).expect("static local configuration")
}
pub fn router_with_config(store: Store, config: auth::Config) -> anyhow::Result<Router> {
    router_with_control(store, config).map(|(router, _)| router)
}
pub fn router_with_control(
    store: Store,
    config: auth::Config,
) -> anyhow::Result<(Router, Arc<AtomicBool>)> {
    router_with_purchase_control(store, config, purchase::Capability::Disabled)
}
fn router_with_purchase_control(
    store: Store,
    config: auth::Config,
    purchase: purchase::Capability,
) -> anyhow::Result<(Router, Arc<AtomicBool>)> {
    router_with_candidate_control(store, config, purchase, None)
}
fn router_with_candidate_control(
    store: Store,
    config: auth::Config,
    purchase: purchase::Capability,
    preparation: Option<Arc<preparation::Candidate>>,
) -> anyhow::Result<(Router, Arc<AtomicBool>)> {
    config.validate()?;
    let stopping = Arc::new(AtomicBool::new(false));
    let app = App {
        store,
        config: Arc::new(config),
        connections: updates::Connections::default(),
        stopping: stopping.clone(),
        purchase,
        preparation,
        vault_status: vault_status::Cache::default(),
        requests: Arc::new(Semaphore::new(32)),
        rate: Arc::new(Mutex::new((Instant::now(), 0))),
    };
    Ok((
        Router::new()
            .route(
                "/healthz",
                get(|| async { Json(json!({"status":"alive"})) }),
            )
            .route("/readyz", get(ready))
            .route("/dev3000/ready", get(dev3000::ready))
            .route("/v1/auth/challenge", post(auth::challenge))
            .route("/v1/auth/login", post(auth::login))
            .route("/v1/auth/session", get(auth::session))
            .route("/v1/auth/logout", post(auth::logout))
            .route("/v1/auth/logout-all", post(auth::logout_all))
            .route("/v1/status", get(reads::profile))
            .route("/v1/vault/status", get(vault_status::status))
            .route("/v1/accounts", get(reads::accounts))
            .route("/v1/accounts/{account}", get(reads::overview))
            .route("/v1/accounts/{account}/positions", get(reads::positions))
            .route("/v1/accounts/{account}/pending-orders", get(reads::pending))
            .route("/v1/accounts/{account}/activity", get(reads::activity))
            .route("/v1/accounts/{account}/intents", post(intake))
            .route("/v1/accounts/{account}/intents/{nonce}", get(reads::intent))
            .route("/v1/accounts/{account}/journals", get(reads::journals))
            .route(
                "/v1/accounts/{account}/publication-attempts",
                get(reads::attempts),
            )
            .route(
                "/v1/accounts/{account}/chain-observations",
                get(reads::chain_observations),
            )
            .route("/v1/accounts/{account}/updates", get(updates::subscribe))
            .route("/v1/markets", get(reads::catalog))
            .route("/v1/markets/{market}/history", get(history::history))
            .route("/v1/markets/{market}/candles", get(history::chart_candles))
            .route("/v1/market-recordings", get(reads::market_recordings))
            .route(
                "/v1/markets/{market}/observations",
                get(reads::market_observations),
            )
            .route("/v1/admin/recorder-runs", get(reads::recorder_runs))
            .route("/v1/admin/recorders/{run}", get(reads::recorder_health))
            .route("/v1/admin/lifecycle-observations", get(reads::review))
            .route(
                "/v1/admin/reconciliation/{network}",
                get(reads::reconciliation),
            )
            .merge(practice_routes())
            .merge(devnet_history::routes())
            .merge(devnet_execution::routes())
            .merge(purchase::routes())
            .merge(preparation::routes())
            .fallback(|| async { ApiError::missing() })
            .layer(axum::extract::DefaultBodyLimit::max(16384))
            .layer(middleware::from_fn_with_state(app.clone(), boundary))
            .with_state(app),
        stopping,
    ))
}
fn practice_routes() -> Router<App> {
    #[cfg(feature = "practice-presentation")]
    {
        practice::routes()
    }
    #[cfg(not(feature = "practice-presentation"))]
    {
        Router::new()
    }
}
async fn ready(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    if !id.admin {
        return Err(ApiError::forbidden());
    }
    app.store.health().await?;
    Ok(Json(
        json!({"api_version":"1","status":"ready","scope":"local_database_only"}),
    ))
}
async fn intake(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Json(intent): Json<SignedIntent>,
) -> ApiResult<Json<Value>> {
    let id = auth::identity(&app, &headers).await?;
    auth::require_csrf(&headers, &id)?;
    let mut tx = reads::transaction(&app).await?;
    reads::authorize(&mut tx, &id, &account).await?;
    tx.commit().await?;
    let config = app.store.config(&account).await?;
    // Admin read configuration confers no account mutation authority.
    if id.wallet_hex != hex::encode(config.params.trader) {
        return Err(ApiError::forbidden());
    }
    verify_intent(&config, &intent).map_err(|_| {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "invalid_trader_signature",
            "Canonical trader-signed intent required",
        )
    })?;
    if devnet_execution::registered(&app.store, &account).await? {
        return Ok(reads::response(json!(
            devnet_execution::admit(&app, &id, &account, &intent).await?
        )));
    }
    #[cfg(feature = "practice-presentation")]
    if app.config.audience == dev3000::AUDIENCE
        && practice::is_registered(&app.store, &account).await?
    {
        return Ok(reads::response(json!(
            practice::admit(&app, &id, &account, &intent).await?
        )));
    }
    let receipt = app
        .store
        .append(&account, "", &Input::Intent { intent })
        .await
        .map_err(|e| {
            if e.to_string() == "idempotency conflict" {
                ApiError(
                    StatusCode::CONFLICT,
                    "nonce_conflict",
                    "Nonce already used with different signed content",
                )
            } else {
                e.into()
            }
        })?;
    Ok(reads::response(json!(receipt)))
}
async fn boundary(State(app): State<App>, mut req: Request, next: Next) -> Response {
    if app.stopping.load(Ordering::SeqCst) {
        return ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "server_stopping",
            "Reconnect after local server restart",
        )
        .into_response();
    }
    let origin = req
        .headers()
        .get("origin")
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let permit = app.requests.clone().try_acquire_owned();
    let result = if permit.is_err() {
        Err(ApiError::busy())
    } else {
        guarded(&app, &mut req, origin.as_deref()).await
    };
    let mut response = if let Err(e) = result {
        e.into_response()
    } else if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        match tokio::time::timeout(Duration::from_secs(8), next.run(req)).await {
            Ok(r) => r,
            Err(_) => ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "dependency_unavailable",
                "Request timed out; mutation outcome may require retry",
            )
            .into_response(),
        }
    };
    // Normalize framework extraction/method errors to the same error envelope.
    let json = response
        .headers()
        .get("content-type")
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if response.status().is_client_error() && !json {
        let code = response.status();
        response = ApiError(
            code,
            if code == StatusCode::METHOD_NOT_ALLOWED {
                "method_not_allowed"
            } else {
                "invalid_request"
            },
            "Request does not match this API contract",
        )
        .into_response();
    }
    if !response
        .headers()
        .get("content-type")
        .is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream"))
    {
        let (parts, body) = response.into_parts();
        response = match to_bytes(body, 262144).await {
            Ok(bytes) => Response::from_parts(parts, Body::from(bytes)),
            Err(_) => ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "response_limit",
                "Response exceeds local response bound; use a smaller page",
            )
            .into_response(),
        };
    }
    let h = response.headers_mut();
    h.insert("cache-control", "no-store".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("vary", "Origin".parse().unwrap());
    if origin.as_deref() == Some(&app.config.browser_origin) {
        h.insert(
            "access-control-allow-origin",
            app.config.browser_origin.parse().unwrap(),
        );
        h.insert("access-control-allow-credentials", "true".parse().unwrap());
        h.insert(
            "access-control-allow-methods",
            "GET, POST, OPTIONS".parse().unwrap(),
        );
        h.insert(
            "access-control-allow-headers",
            "Content-Type, X-Setl8-Csrf, Last-Event-ID".parse().unwrap(),
        );
        h.insert("access-control-max-age", "300".parse().unwrap());
    }
    response
}
async fn guarded(app: &App, req: &mut Request, origin: Option<&str>) -> ApiResult<()> {
    if purchase::is_path(req.uri().path()) && req.uri().to_string().len() > 4096 {
        return Err(ApiError(
            StatusCode::URI_TOO_LONG,
            "request_uri_limit",
            "Purchase URI limit is 4096 bytes",
        ));
    }
    if req.uri().path().starts_with("/v1/markets/")
        && (req.uri().path().ends_with("/history") || req.uri().path().ends_with("/candles"))
        && req.uri().to_string().len() > 4096
    {
        return Err(ApiError(
            StatusCode::URI_TOO_LONG,
            "request_uri_limit",
            "History request URI limit is 4096 bytes",
        ));
    }
    // Reject DNS rebinding/forwarded-host inference. No proxy headers are trusted.
    if req.headers().get_all("host").iter().count() != 1
        || req.headers().get("host").and_then(|h| h.to_str().ok()) != Some(app.config.authority())
    {
        return Err(ApiError::forbidden());
    }
    if req.headers().get_all("origin").iter().count() > 1
        || (req.headers().contains_key("origin") && origin != Some(&app.config.browser_origin))
    {
        return Err(ApiError::forbidden());
    }
    if req.method() != Method::GET && origin != Some(&app.config.browser_origin) {
        return Err(ApiError::forbidden());
    }
    if req
        .headers()
        .get("sec-fetch-site")
        .and_then(|h| h.to_str().ok())
        == Some("cross-site")
    {
        return Err(ApiError::forbidden());
    }
    {
        let mut rate = app.rate.lock().unwrap();
        if rate.0.elapsed() >= Duration::from_secs(60) {
            *rate = (Instant::now(), 0);
        }
        rate.1 = rate.1.saturating_add(1);
        if rate.1 > 2400 {
            return Err(ApiError::busy());
        }
    }
    let header_bytes: usize = req
        .headers()
        .iter()
        .map(|(k, v)| k.as_str().len() + v.as_bytes().len())
        .sum();
    if header_bytes > 16384 {
        return Err(ApiError::invalid());
    }
    if req.method() == Method::POST {
        if req
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .map(|s| s.split(';').next().unwrap_or("").trim())
            != Some("application/json")
        {
            return Err(ApiError(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "invalid_request",
                "application/json required",
            ));
        }
        let body = std::mem::take(req.body_mut());
        let bytes = tokio::time::timeout(Duration::from_secs(3), to_bytes(body, 16384))
            .await
            .map_err(|_| ApiError::invalid())?
            .map_err(|_| {
                ApiError(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "body_limit",
                    "Request body limit is 16384 bytes",
                )
            })?;
        if purchase::is_path(req.uri().path()) && bytes.len() > 4096 {
            return Err(ApiError(
                StatusCode::PAYLOAD_TOO_LARGE,
                "body_limit",
                "Purchase body limit is 4096 bytes",
            ));
        }
        *req.body_mut() = Body::from(bytes);
    }
    Ok(())
}

/// Explicit numeric-loopback serving; callers restrict configuration to their database profile.
pub async fn serve(store: Store, config: auth::Config) -> anyhow::Result<()> {
    config.validate()?;
    anyhow::ensure!(
        config.audience != dev3000::AUDIENCE,
        "use guarded dev3000 serving entry"
    );
    let address = config.authority().to_owned();
    let (router, stopping) = router_with_control(store, config)?;
    serve_router(&address, router, stopping).await
}
async fn serve_router(
    address: &str,
    router: Router,
    stopping: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!("Setl8 local API at http://{address}");
    let (signal_tx, signal_rx) = tokio::sync::oneshot::channel();
    let serving = std::future::IntoFuture::into_future(
        axum::serve(listener, router).with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            stopping.store(true, Ordering::SeqCst);
            let _ = signal_tx.send(());
        }),
    );
    tokio::pin!(serving);
    tokio::select! {
        result = &mut serving => result?,
        _ = signal_rx => { match tokio::time::timeout(Duration::from_secs(8), &mut serving).await {
            Ok(result) => result?,
            Err(_) => eprintln!("local gateway shutdown grace exhausted; closing remaining connections"),
        }}
    }
    Ok(())
}

pub async fn router_with_p30_observed(
    store: Store,
    config: auth::Config,
) -> anyhow::Result<(Router, Arc<AtomicBool>)> {
    let capability = purchase::observed::capability(store.clone(), &config).await?;
    router_with_purchase_control(store, config, capability)
}
pub async fn serve_p30_observed(store: Store) -> anyhow::Result<()> {
    let config = purchase::observed::config();
    let address = config.authority().to_owned();
    let (router, stopping) = router_with_p30_observed(store, config).await?;
    serve_router(&address, router, stopping).await
}
#[cfg(feature = "purchase-fixture")]
pub async fn router_with_p30_fixture(store: Store) -> anyhow::Result<Router> {
    let capability = purchase::observed::fixture_capability(store.clone()).await?;
    Ok(router_with_purchase_control(store, purchase::observed::config(), capability)?.0)
}

/// Explicit synthetic test factory only. There is no production capability constructor or CLI/config switch.
#[cfg(feature = "purchase-fixture")]
pub async fn router_with_purchase_fixture(
    store: Store,
    config: auth::Config,
    fixtures: purchase::fixture::Fixtures,
) -> anyhow::Result<Router> {
    purchase::fixture::guard(&store).await?;
    Ok(router_with_purchase_control(store, config, fixtures.capability())?.0)
}
