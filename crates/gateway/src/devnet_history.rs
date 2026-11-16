//! Immutable reviewed historical example. This is not the connected wallet's account history.
use crate::{
    auth,
    error::{ApiError, ApiResult},
    App,
};
use axum::{
    extract::State,
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
const BODY: &[u8] = include_bytes!("../../../dependencies/devnet-history/fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f/dto.json");
pub const SHA256: &str = "fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f";
async fn history(State(app): State<App>, headers: HeaderMap) -> ApiResult<Response> {
    auth::identity(&app, &headers).await?;
    if setl8_common::digest(BODY) != SHA256 {
        return Err(ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "history_evidence_unavailable",
            "Reviewed historical evidence hash mismatch",
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "private, no-store"),
            (
                header::ETAG,
                "\"sha256-fd178332f04a1b25748e1e4bd55094d0eb42b53d2a6a4b56965bb5352167852f\"",
            ),
        ],
        BODY,
    )
        .into_response())
}
pub(crate) fn routes() -> Router<App> {
    Router::new().route("/v1/devnet/rehearsal-settlements/A1", get(history))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_body_and_explicit_limits() {
        assert_eq!(setl8_common::digest(BODY), SHA256);
        let v: serde_json::Value = serde_json::from_slice(BODY).unwrap();
        assert_eq!(v["trader"], "7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF");
        assert_eq!(v["visibility"], "public_rehearsal_example");
        assert_eq!(v["limits"]["connected_owner_history"], false);
        assert_eq!(v["limits"]["application_live_execution_proven"], false);
        assert_eq!(v["claim"]["typed_claim_fields_verified"], false);
        let t = &v["transfer"];
        let n = |k: &str| t[k].as_str().unwrap().parse::<u128>().unwrap();
        assert_eq!(
            n("recipient_balance_after_atoms") - n("recipient_balance_before_atoms"),
            n("amount_atoms")
        );
        assert_eq!(v["receipts"].as_array().unwrap().len(), 5);
    }
}
