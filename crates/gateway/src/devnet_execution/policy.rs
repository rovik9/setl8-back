//! Exact finite source/initial-state policy. Facts must come from the reviewed trusted SDK driver.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use setl8_common::{AccountConfig, Input};
pub const FEED: &str = "c9970690cb8f84ccf28015018833aa73ca3566177b52a85ab6f18593e45f65c8";
pub const AGE: u64 = 15_000_000_000;
fn decimal(v: &Value) -> Result<u64> {
    let s = v.as_str().context("exact decimal string required")?;
    ensure!(
        !s.is_empty()
            && s.len() <= 20
            && (s == "0" || !s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit()),
        "noncanonical decimal"
    );
    Ok(s.parse()?)
}
/// No timestamp rewrite. `backend_received_ns` is captured by the host, never browser input.
pub fn map_source(
    sample: &Value,
    config: &AccountConfig,
    backend_received_ns: u64,
    previous_ns: Option<u64>,
    actor_clock: i64,
) -> Result<Input> {
    let m = config
        .rules
        .markets
        .iter()
        .find(|m| m.id == 0)
        .context("BTC config absent")?;
    ensure!(
        m.class == 6
            && m.source == 2
            && hex::encode(m.feed_id) == FEED
            && m.max_age_secs == 15
            && m.status == 1
            && m.sessions == vec![(0, 10080)],
        "actual Market/RuleSet/catalog mismatch"
    );
    ensure!(
        sample["market_id"] == "0"
            && sample["symbol"] == "BTC"
            && sample["launch_source"] == "2"
            && sample["provider"] == "gmx"
            && sample["feed_id"] == FEED
            && sample["currency"] == "USD"
            && sample["instrument"] == "gmx:arbitrum:0x47904963fc8b2340414262125af798b9655e58cd"
            && sample["timestamp_basis"] == "provider_updatedAt_ms"
            && sample["recording_only"] == true
            && sample["price_meaning"] == "GMX unsigned min/max arithmetic midpoint"
            && sample["independent_equivalent_corroboration"] == "unavailable"
            && sample
                .get("duplicate_of_capture_seq")
                .is_some_and(Value::is_null)
            && sample["metadata_ref"].is_object(),
        "source identity/basis mismatch"
    );
    let ns = decimal(&sample["source_ns"])?;
    ensure!(
        ns % 1_000_000 == 0,
        "GMX millisecond timestamp not preserved"
    );
    let verifier = decimal(&sample["recv_ns"])?;
    ensure!(
        sample["provider_time_ns"] == sample["source_ns"],
        "provider/source timestamp mismatch"
    );
    ensure!(
        ns <= verifier
            && verifier <= backend_received_ns
            && backend_received_ns - ns <= AGE
            && backend_received_ns - verifier <= AGE,
        "future/stale/clock-regressed source evidence"
    );
    ensure!(
        previous_ns.is_none_or(|p| ns > p),
        "source regression/duplicate requires original receipt reconciliation"
    );
    ensure!(
        i64::try_from(ns / 1_000_000_000)? >= actor_clock,
        "sample behind admitted source second"
    );
    let s = sample["price_e18"].as_str().context("exact price string")?;
    ensure!(
        !s.is_empty()
            && s.len() <= 39
            && !s.starts_with('0')
            && s.bytes().all(|b| b.is_ascii_digit()),
        "invalid price integer"
    );
    let price: i128 = s.parse()?;
    ensure!(price > 0, "nonpositive price");
    Ok(Input::Sample {
        market: 0,
        ts_ns: ns,
        value: price,
        recv_ns: backend_received_ns,
        digest: [0; 32],
    })
}
/// Market/Close signed time never sets the clock; validate against actual host admission.
pub fn order_time_is_admissible(client_time: i64, arrival_second: i64) -> bool {
    client_time.saturating_sub(arrival_second).unsigned_abs() <= 5
}
/// Reviewed finite presentation ceiling is an armed policy, never a production sizing rule.
pub fn check_market_quantity(qty: u64, step: u64, min: u64, ceiling: u64) -> Result<()> {
    ensure!(
        step > 0
            && min > 0
            && ceiling > 0
            && ceiling <= 10_000
            && qty > 0
            && qty >= min
            && qty <= ceiling
            && qty.is_multiple_of(step),
        "finite Market quantity outside armed ceiling/step/minimum"
    );
    Ok(())
}
/// Mathematical genesis consistency, separate from raw-RPC/origin authenticity in SDK driver.
pub fn check_genesis(config: &AccountConfig, chain: &Value) -> Result<()> {
    ensure!(
        config.params.phase == 1
            && chain["phase"] == "1"
            && chain["seq"] == "0"
            && chain["status"] == "0"
            && chain["held"] == "0"
            && chain["pass_pending"] == "0"
            && chain["flat"] == true,
        "not a fresh active phase1 genesis"
    );
    let challenge_id = config.params.challenge_id.to_string();
    let balance = config.params.size_micro.to_string();
    let opened = config.params.opened_time.to_string();
    ensure!(
        chain["account"] == hex::encode(config.params.account)
            && chain["trader"] == hex::encode(config.params.trader)
            && chain["challenge_id"].as_str() == Some(challenge_id.as_str())
            && chain["balance_micro"].as_str() == Some(balance.as_str())
            && chain["opened_time"].as_str() == Some(opened.as_str()),
        "origin/config mismatch"
    );
    let view = setl8_evaluator_service::Runtime::new(config)?.view();
    ensure!(
        chain["journal_hash"] == view["journal_hash"],
        "genesis head mismatch"
    );
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rand_core::OsRng;
    use serde_json::json;
    use setl8_common::*;
    const T: u64 = 1_793_640_000_000_000_000;
    pub(crate) fn fixture() -> (AccountConfig, SigningKey, Value) {
        let key = SigningKey::generate(&mut OsRng);
        // Actual P30 address BYTES test only. This fabricated config is never enrolled or chain evidence.
        let account = bs58::decode("A3ncHBKQRrRNKVaeH9WuhMmwZ22BNoKyeCFsxK6ZwpvU")
            .into_vec()
            .unwrap()
            .try_into()
            .unwrap();
        let c = AccountConfig {
            version: 1,
            runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
            sdk_fingerprint: SDK_FINGERPRINT.into(),
            params: AccountParams {
                account,
                trader: key.verifying_key().to_bytes(),
                challenge_id: 9,
                size_micro: 100_000_000_000,
                phase: 1,
                tier_index: 8,
                opened_time: (T / 1_000_000_000) as i64,
            },
            rules: Rules {
                ruleset_version: 1,
                leverage_x: [50, 20, 20, 20, 10, 5, 5, 2],
                holding_fee_e6: [100, 200, 400, 200, 400, 400, 1000, 1600],
                commission_e6: [0; 8],
                markets: vec![Market {
                    id: 0,
                    class: 6,
                    source: 2,
                    feed_id: hex::decode(FEED).unwrap().try_into().unwrap(),
                    max_age_secs: 15,
                    status: 1,
                    qty_step: 1000,
                    qty_min: 1000,
                    max_notional_micro: 1_000_000_000_000_000,
                    sessions: vec![(0, 10080)],
                    half_spread_e6: 30,
                }],
            },
        };
        let sample = json!({"market_id":"0","symbol":"BTC","feed_id":FEED,"launch_source":"2","provider":"gmx","currency":"USD","instrument":"gmx:arbitrum:0x47904963fc8b2340414262125af798b9655e58cd","timestamp_basis":"provider_updatedAt_ms","recording_only":true,"source_ns":T.to_string(),"provider_time_ns":T.to_string(),"recv_ns":(T+1_000_000).to_string(),"price_e18":"100123456789012345678901","price_meaning":"GMX unsigned min/max arithmetic midpoint","independent_equivalent_corroboration":"unavailable","duplicate_of_capture_seq":null,"metadata_ref":{"capture_seq":"1","body_sha256":"11".repeat(32),"chain_sha256":"22".repeat(32)}});
        (c, key, sample)
    }
    #[test]
    fn market_clock_is_actual_admission_not_provider_or_wallet_time() {
        let arrival = 1_793_640_000;
        assert!(order_time_is_admissible(arrival, arrival));
        assert!(order_time_is_admissible(arrival - 5, arrival));
        assert!(order_time_is_admissible(arrival + 5, arrival));
        assert!(!order_time_is_admissible(arrival - 6, arrival));
        assert!(!order_time_is_admissible(arrival - 20, arrival));
        assert!(!order_time_is_admissible(arrival + 6, arrival));
        assert!(!order_time_is_admissible(i64::MIN, arrival));
    }
    #[test]
    fn exact_source_unsigned_digest_and_distinct_receives() {
        let (c, _, s) = fixture();
        let n = T + 2_000_000;
        assert_eq!(
            map_source(&s, &c, n, None, (T / 1_000_000_000) as i64).unwrap(),
            Input::Sample {
                market: 0,
                ts_ns: T,
                value: 100123456789012345678901,
                recv_ns: n,
                digest: [0; 32]
            }
        );
        assert_ne!(s["recv_ns"], n.to_string());
    }
    #[test]
    fn source_freshness_regression_timestamp_and_identity_fail_closed() {
        let (c, _, s) = fixture();
        let clock = (T / 1_000_000_000) as i64;
        assert!(map_source(&s, &c, T + AGE, None, clock).is_ok());
        for (n, previous, actor) in [
            (T + AGE + 1, None, clock),
            (T, None, clock),
            (T + 2_000_000, Some(T), clock),
            (T + 2_000_000, None, clock + 1),
        ] {
            assert!(map_source(&s, &c, n, previous, actor).is_err());
        }
        for (field, value) in [
            ("provider_time_ns", Value::Null),
            ("provider", json!("hyperliquid")),
            ("feed_id", json!("00".repeat(32))),
            (
                "timestamp_basis",
                json!("local_receive_provider_time_absent"),
            ),
            ("duplicate_of_capture_seq", json!("1")),
            ("recording_only", json!(false)),
            (
                "price_e18",
                json!("170141183460469231731687303715884105728"),
            ),
            ("source_ns", json!(T)),
            ("metadata_ref", Value::Null),
        ] {
            let mut bad = s.clone();
            bad[field] = value;
            assert!(
                map_source(&bad, &c, T + 2_000_000, None, clock).is_err(),
                "{field}"
            );
        }
    }
    #[test]
    fn genesis_rejects_nonzero_head_or_display_balance_restore() {
        let (c, _, _) = fixture();
        let view = setl8_evaluator_service::Runtime::new(&c).unwrap().view();
        let chain = json!({"phase":"1","seq":"0","status":"0","held":"0","pass_pending":"0","flat":true,"account":hex::encode(c.params.account),"trader":hex::encode(c.params.trader),"challenge_id":"9","balance_micro":"100000000000","opened_time":c.params.opened_time.to_string(),"journal_hash":view["journal_hash"]});
        assert!(check_genesis(&c, &chain).is_ok());
        for (field, value) in [
            ("seq", json!("1")),
            ("journal_hash", json!("00".repeat(32))),
            ("balance_micro", json!("100000000001")),
            ("trader", json!("00".repeat(32))),
            ("flat", json!(false)),
            ("held", json!("1")),
        ] {
            let mut bad = chain.clone();
            bad[field] = value;
            assert!(check_genesis(&c, &bad).is_err(), "{field}");
        }
    }
    #[test]
    fn pure_dev4_codec_binds_p30_bytes_nonce_and_actual_trader_without_pda_remap() {
        let (c, key, _) = fixture();
        let order = setl8_sdk::encode_order(&setl8_sdk::OrderIntent {
            kind: setl8_sdk::IntentKind::Market,
            market: 0,
            side: 0,
            qty: 1000,
            price_e12: 0,
            sl_e12: 0,
            tp_e12: 0,
            target_nonce: 0,
            client_time: c.params.opened_time,
        })
        .unwrap();
        let message = setl8_sdk::signing_message(&c.params.account, 17, &order).unwrap();
        assert_eq!(order.len(), 48);
        assert_eq!(message.len(), 93);
        assert!(message.windows(32).any(|s| s == c.params.account));
        let intent = SignedIntent {
            nonce: 17,
            order,
            signature: key.sign(&message).to_bytes(),
        };
        assert!(setl8_evaluator_service::verify_intent(&c, &intent).is_ok());
        let mut other = c.clone();
        other.params.account[0] ^= 1;
        assert!(setl8_evaluator_service::verify_intent(&other, &intent).is_err());
        other = c.clone();
        other.params.trader = SigningKey::generate(&mut OsRng).verifying_key().to_bytes();
        assert!(setl8_evaluator_service::verify_intent(&other, &intent).is_err());
        let mut changed = intent;
        changed.nonce += 1;
        assert!(setl8_evaluator_service::verify_intent(&c, &changed).is_err());
    }
}
