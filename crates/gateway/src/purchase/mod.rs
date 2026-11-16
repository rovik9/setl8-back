//! Disabled real-profile purchase boundary. Synthetic fixture injection is feature- and DB-guarded.
pub mod dto;
#[cfg(feature = "purchase-fixture")]
pub mod fixture;
pub mod model;
pub mod observed;
pub mod storage;
use crate::{
    auth,
    error::{ApiError, ApiResult},
    App,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use model::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Default)]
pub enum Capability {
    #[default]
    Disabled,
    /// Only constructed by the guarded, optional synthetic fixture module. No approved-profile variant exists.
    Synthetic(Arc<storage::Foundation>),
    /// Read/report-only chain evidence. No quote or pre-wallet preparation authority.
    Observed(Arc<storage::Foundation>),
}
impl Capability {
    fn foundation(&self) -> ApiResult<&storage::Foundation> {
        match self {
            Self::Disabled => Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "purchase_profile_unavailable",
                "Reviewed purchase SDK/profile/trust boundary is unavailable",
            )),
            Self::Synthetic(s) | Self::Observed(s) => Ok(s),
        }
    }
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/purchase-catalog", get(catalog))
        .route("/v1/purchase-quotes", post(quote))
        .route("/v1/purchase-quotes/{id}", get(quote_read))
        .route("/v1/purchase-attempts", post(prepare))
        .route("/v1/purchase-attempts/{id}/uncertain", post(uncertain))
        .route("/v1/purchases", get(purchases).post(report))
        .route("/v1/purchases/{id}", get(purchase_read))
        .route("/v1/owned-accounts", get(owned))
        .route("/v1/owned-accounts/{id}", get(owned_read))
}
pub(crate) fn is_path(path: &str) -> bool {
    [
        "/v2/purchase-contexts",
        "/v2/purchase-quotes",
        "/v2/purchase-attempts",
        "/v2/purchase-jobs",
        "/v1/purchase-catalog",
        "/v1/purchase-quotes",
        "/v1/purchase-attempts",
        "/v1/purchases",
        "/v1/owned-accounts",
    ]
    .iter()
    .any(|p| path == *p || path.strip_prefix(p).is_some_and(|x| x.starts_with('/')))
}
async fn identity(app: &App, h: &HeaderMap, mutation: bool) -> ApiResult<auth::Identity> {
    let id = auth::identity(app, h).await?;
    if mutation {
        auth::require_csrf(h, &id)?;
    }
    Ok(id)
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub deployment_id: String,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}
async fn catalog(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let s = app.purchase.foundation()?;
    deployment(&q.deployment_id)?;
    if q.limit.is_some() || q.cursor.is_some() {
        return Err(ApiError::invalid());
    }
    let out = s.catalog(&id).await?;
    auth::session_live(&app, &id).await?;
    Ok(Json(out))
}
async fn quote(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<QuoteRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let id = identity(&app, &h, true).await?;
    let s = app.purchase.foundation()?;
    q.validate()?;
    let (out, duplicate) = s.quote(&id, &q).await?;
    Ok((
        if duplicate {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(out),
    ))
}
async fn quote_read(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let s = app.purchase.foundation()?;
    hex_id(&key)?;
    let out = s.record(&id, "quote", &key).await?;
    auth::session_live(&app, &id).await?;
    Ok(Json(out))
}
async fn prepare(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<AttemptRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let id = identity(&app, &h, true).await?;
    let s = app.purchase.foundation()?;
    q.validate()?;
    let (out, duplicate) = s.prepare(&id, &q).await?;
    Ok((
        if duplicate {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(ack(out, duplicate)),
    ))
}
async fn report(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<ReportRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let id = identity(&app, &h, true).await?;
    let s = app.purchase.foundation()?;
    q.validate()?;
    let (out, duplicate) = s.report(&id, &q).await?;
    Ok((
        if duplicate {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(ack(out, duplicate)),
    ))
}
async fn uncertain(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(q): Json<UncertainRequest>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, true).await?;
    let s = app.purchase.foundation()?;
    hex_id(&key)?;
    hex_id(&q.request_id)?;
    let (out, duplicate) = s.uncertain(&id, &key, &q).await?;
    Ok(Json(ack(out, duplicate)))
}
fn ack(out: Value, duplicate: bool) -> Value {
    json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":"synthetic_test","duplicate":duplicate,"purchase":out})
}
async fn purchase_read(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let s = app.purchase.foundation()?;
    hex_id(&key)?;
    let out = s.purchase(&id, &key).await?;
    auth::session_live(&app, &id).await?;
    Ok(Json(out))
}
async fn purchases(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Page>,
) -> ApiResult<Json<Value>> {
    page(app, h, q, "purchase").await
}
async fn owned(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Page>,
) -> ApiResult<Json<Value>> {
    page(app, h, q, "ownership").await
}
async fn page(app: App, h: HeaderMap, q: Page, kind: &str) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let s = app.purchase.foundation()?;
    deployment(&q.deployment_id)?;
    let out = s.page(&id, &q, kind).await?;
    auth::session_live(&app, &id).await?;
    Ok(Json(out))
}
async fn owned_read(
    State(app): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Query(q): Query<Page>,
) -> ApiResult<Json<Value>> {
    let id = identity(&app, &h, false).await?;
    let s = app.purchase.foundation()?;
    deployment(&q.deployment_id)?;
    hex_id(&key)?;
    if q.limit.is_some() || q.cursor.is_some() {
        return Err(ApiError::invalid());
    }
    let out = s.ownership(&id, &key).await?;
    auth::session_live(&app, &id).await?;
    Ok(Json(out))
}
