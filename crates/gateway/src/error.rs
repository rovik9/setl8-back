use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub &'static str, pub &'static str);
pub type ApiResult<T> = Result<T, ApiError>;
impl ApiError {
    pub fn invalid() -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid request or cursor",
        )
    }
    pub fn auth() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Valid wallet session required",
        )
    }
    pub fn forbidden() -> Self {
        Self(StatusCode::FORBIDDEN, "forbidden", "Access denied")
    }
    pub fn missing() -> Self {
        Self(
            StatusCode::NOT_FOUND,
            "not_found",
            "Resource unavailable to this identity",
        )
    }
    pub fn busy() -> Self {
        Self(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Local request or connection limit reached",
        )
    }
    pub fn resync() -> Self {
        Self(
            StatusCode::GONE,
            "resync_required",
            "Fetch a new snapshot; cursor outside bounded catch-up",
        )
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(_: sqlx::Error) -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "dependency_unavailable",
            "Storage unavailable",
        )
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(_: anyhow::Error) -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "dependency_unavailable",
            "Recorded dependency unavailable",
        )
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (
            self.0,
            Json(json!({"api_version":"1","error":{"code":self.1,"message":self.2}})),
        )
            .into_response();
        if self.0 == StatusCode::TOO_MANY_REQUESTS {
            response
                .headers_mut()
                .insert("retry-after", "60".parse().unwrap());
        }
        response
    }
}
