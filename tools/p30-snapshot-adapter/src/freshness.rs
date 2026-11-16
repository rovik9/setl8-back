//! Reviewed prototype application policy only. Never an on-chain debit cap or a trading reorder rule.
use anyhow::{ensure, Context, Result};
pub const EVIDENCE_MAX_AGE_NS: u64 = 60_000_000_000;
pub const QUOTE_LIFETIME_NS: u64 = 30_000_000_000;
pub fn deadline(now: u64, last_seen: u64, source_receive_times: &[u64]) -> Result<u64> {
    ensure!(
        source_receive_times.len() == 2 && now >= last_seen,
        "missing_evidence_or_backward_clock"
    );
    ensure!(
        source_receive_times.iter().all(|t| *t <= now),
        "future_evidence_or_backward_clock"
    );
    let oldest = *source_receive_times
        .iter()
        .min()
        .context("missing_evidence")?;
    let expiry = oldest
        .checked_add(EVIDENCE_MAX_AGE_NS)
        .context("evidence_clock_overflow")?;
    ensure!(now < expiry, "evidence_expired");
    Ok(now
        .checked_add(QUOTE_LIFETIME_NS)
        .context("quote_clock_overflow")?
        .min(expiry))
}
#[derive(Clone, Copy)]
pub struct ReviewedQuote<'a> {
    pub created: u64,
    pub expires: u64,
    pub values_hash: &'a str,
    pub counter: u64,
}
pub fn pre_wallet_review(
    now: u64,
    last_seen: u64,
    source_receive_times: &[u64],
    reviewed: ReviewedQuote<'_>,
    revalidated_values_hash: &str,
    revalidated_counter: u64,
) -> Result<()> {
    let cap = reviewed
        .created
        .checked_add(QUOTE_LIFETIME_NS)
        .context("quote_clock_overflow")?;
    ensure!(
        reviewed.expires > reviewed.created
            && reviewed.expires <= cap
            && now >= reviewed.created
            && now < reviewed.expires,
        "quote_expired_or_backward_clock"
    );
    deadline(now, last_seen, source_receive_times)?;
    ensure!(
        reviewed.values_hash.len() == 64
            && reviewed
                .values_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && reviewed.values_hash == revalidated_values_hash
            && reviewed.counter == revalidated_counter,
        "explicit_re_review_required"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_boundaries_oldest_expiry_and_large_timestamps() {
        let t = 1_793_500_000_000_000_000;
        assert_eq!(deadline(t, t, &[t, t]).unwrap(), t + QUOTE_LIFETIME_NS);
        assert_eq!(
            deadline(t, t, &[t - 45_000_000_000, t - 1]).unwrap(),
            t + 15_000_000_000
        );
        assert!(deadline(t, t, &[t - EVIDENCE_MAX_AGE_NS, t]).is_err());
        assert!(deadline(t, t + 1, &[t, t]).is_err());
        assert!(deadline(t, t, &[t + 1, t]).is_err());
        assert!(deadline(t, t, &[]).is_err());
        assert!(deadline(u64::MAX, u64::MAX, &[u64::MAX, u64::MAX]).is_err());
    }
    #[test]
    fn pre_wallet_never_silently_changes_counter_values_or_lifetime() {
        let t = 1_793_500_000_000_000_000;
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert!(pre_wallet_review(
            t,
            t,
            &[t, t],
            ReviewedQuote {
                created: t,
                expires: t + 1,
                values_hash: &a,
                counter: 1
            },
            &a,
            1
        )
        .is_ok());
        assert!(pre_wallet_review(
            t,
            t,
            &[t, t],
            ReviewedQuote {
                created: t,
                expires: t + 1,
                values_hash: &a,
                counter: 1
            },
            &b,
            1
        )
        .is_err());
        assert!(pre_wallet_review(
            t,
            t,
            &[t, t],
            ReviewedQuote {
                created: t,
                expires: t + 1,
                values_hash: &a,
                counter: 1
            },
            &a,
            2
        )
        .is_err());
        assert!(pre_wallet_review(
            t + 1,
            t,
            &[t, t],
            ReviewedQuote {
                created: t,
                expires: t + 1,
                values_hash: &a,
                counter: 1
            },
            &a,
            1
        )
        .is_err());
    }
}
