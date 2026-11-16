//! Explicit historical practice fixture. Never on-chain ownership or phase transition.
use anyhow::{Context, Result};
use serde_json::Value;
use setl8_common::*;
use setl8_evaluator_service::Runtime;
use setl8_ingestion::LAUNCH_BYTES;
pub const T: i64 = 1_791_813_600;
fn number<T: std::str::FromStr>(v: &Value) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    v.as_str()
        .context("launch decimal missing")?
        .parse()
        .map_err(|e| anyhow::anyhow!("launch integer: {e}"))
}
pub fn config(trader: [u8; 32]) -> Result<AccountConfig> {
    let launch: Value = serde_json::from_slice(LAUNCH_BYTES)?;
    let m = &launch["markets"][0];
    let p = &m["params"];
    let r = &launch["ruleset"];
    // The historical development PDA derivation is source-only, with synthetic genesis.
    let development = setl8_sdk::DevelopmentConfig::new(
        "setl8-sdk-dev-v1",
        "localnet",
        [1; 32],
        "9NAdnJ7ySQqPYuPKu6d6wCbcaHHMnzwFT6xEcRfXX2a7".parse()?,
        "2Z6WNsj4hNhKhmK9Cj3sXV5San9VYhh8gwtyvBfpP6ft".parse()?,
    )
    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let account = setl8_sdk::derive_trading_account(
        &development,
        &setl8_sdk::Pubkey::new_from_array(trader),
        0,
    )
    .0
    .to_bytes();
    let c = AccountConfig {
        version: 1,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account,
            trader,
            challenge_id: 0,
            size_micro: number(&r["tier_size"][8])?,
            phase: 2,
            tier_index: 8,
            opened_time: T,
        },
        rules: Rules {
            ruleset_version: number(&r["version"])?,
            leverage_x: (0..8)
                .map(|i| number(&r["leverage_x"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            holding_fee_e6: (0..8)
                .map(|i| number(&r["holding_fee_e6"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            commission_e6: (0..8)
                .map(|i| number(&r["commission_e6"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            markets: vec![Market {
                id: number(&m["market_id"])?,
                class: number(&m["class"])?,
                source: number(&m["meta"]["source"])?,
                feed_id: hex::decode(p["feed_id"].as_str().context("feed")?)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("feed length"))?,
                max_age_secs: number(&p["max_age_secs"])?,
                status: number(&p["status"])?,
                qty_step: number(&p["qty_step"])?,
                qty_min: number(&p["qty_min"])?,
                max_notional_micro: number(&p["max_notional_usd"])?,
                sessions: p["sessions"]
                    .as_array()
                    .context("sessions")?
                    .iter()
                    .take(number(&p["session_count"])?)
                    .map(|x| Ok((number(&x[0])?, number(&x[1])?)))
                    .collect::<Result<_>>()?,
                half_spread_e6: number(&r["spread_e6"][0])?,
            }],
        },
    };
    Runtime::new(&c)?;
    Ok(c)
}
