use crate::{
    auth,
    error::{ApiError, ApiResult},
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
pub const DEPLOYMENT: &str = "p30-devnet-rehearsal-v1";
pub const FORMAT: &str = "setl8-purchase-read-v1";
pub fn deployment(s: &str) -> ApiResult<()> {
    if s == DEPLOYMENT {
        Ok(())
    } else {
        Err(ApiError::invalid())
    }
}
pub fn hex_id(s: &str) -> ApiResult<()> {
    auth::hex_id(s)
}
pub fn decimal(s: &str) -> ApiResult<u64> {
    if s.is_empty()
        || s.len() > 20
        || (s.len() > 1 && s.starts_with('0'))
        || !s.bytes().all(|x| x.is_ascii_digit())
    {
        return Err(ApiError::invalid());
    }
    s.parse().map_err(|_| ApiError::invalid())
}
pub fn base58(s: &str, n: usize) -> ApiResult<()> {
    if s.len() > 88 {
        return Err(ApiError::invalid());
    }
    let b = bs58::decode(s)
        .into_vec()
        .map_err(|_| ApiError::invalid())?;
    if b.len() != n || bs58::encode(b).into_string() != s {
        return Err(ApiError::invalid());
    }
    Ok(())
}
pub fn charge(price: u64, bps: u16) -> ApiResult<(u64, u64)> {
    let n = u128::from(price) * u128::from(bps);
    let fee = u64::try_from(n.div_ceil(10_000)).map_err(|_| ApiError::invalid())?;
    Ok((fee, price.checked_add(fee).ok_or_else(ApiError::invalid)?))
}
pub fn conflict() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "idempotency_conflict",
        "Request identity or public attempt context conflicts",
    )
}
pub fn capacity() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "tracking_storage_capacity",
        "Purchase evidence capacity reached; no acknowledged evidence was deleted",
    )
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteRequest {
    pub deployment_id: String,
    pub request_id: String,
    pub tier_index: String,
    pub mint: String,
}
impl QuoteRequest {
    pub fn validate(&self) -> ApiResult<()> {
        deployment(&self.deployment_id)?;
        hex_id(&self.request_id)?;
        if decimal(&self.tier_index)? > 9 {
            return Err(ApiError::invalid());
        }
        base58(&self.mint, 32)
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptRequest {
    pub deployment_id: String,
    pub request_id: String,
    pub quote_id: String,
    pub message_sha256: String,
    pub expected_account: String,
    pub recent_blockhash: Option<String>,
    pub last_valid_block_height: Option<String>,
}
impl AttemptRequest {
    pub fn validate(&self) -> ApiResult<()> {
        deployment(&self.deployment_id)?;
        for s in [
            &self.request_id,
            &self.quote_id,
            &self.message_sha256,
            &self.expected_account,
        ] {
            hex_id(s)?;
        }
        match (&self.recent_blockhash, &self.last_valid_block_height) {
            (Some(b), Some(h)) => {
                base58(b, 32)?;
                decimal(h)?;
            }
            (None, None) => {}
            _ => return Err(ApiError::invalid()),
        };
        Ok(())
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest {
    pub attempt_id: String,
    pub deployment_id: String,
    pub request_id: String,
    pub quote_id: String,
    pub transaction_signature: String,
    pub message_sha256: String,
    pub expected_account: String,
}
impl ReportRequest {
    pub fn validate(&self) -> ApiResult<()> {
        deployment(&self.deployment_id)?;
        for s in [
            &self.attempt_id,
            &self.request_id,
            &self.quote_id,
            &self.message_sha256,
            &self.expected_account,
        ] {
            hex_id(s)?;
        }
        base58(&self.transaction_signature, 64)
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UncertainRequest {
    pub request_id: String,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_charge_and_bounds() {
        assert_eq!(charge(30_000_000, 40).unwrap(), (120_000, 30_120_000));
        assert_eq!(
            charge(9_007_199_254_740_993, 40).unwrap(),
            (36_028_797_018_964, 9_043_228_051_759_957)
        );
        assert_eq!(charge(1, 1).unwrap(), (1, 2));
        assert!(charge(u64::MAX, 40).is_err());
        for s in ["01", "-1", "1.0", "1e3", "18446744073709551616", ""] {
            assert!(decimal(s).is_err());
        }
    }
}
