//! Generates disposable test authority in memory; persists public config/signatures only.
use anyhow::{ensure, Result};
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::json;
use setl8_common::*;
use setl8_evaluator_service::{verify_intent, Runtime};
use setl8_sdk::{IntentKind, OrderIntent, Pubkey};
use setl8_storage::Store;

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::var("SETL8_TEST_DATABASE_URL")?;
    ensure!(
        url == "postgresql://127.0.0.1:55438/setl8_back_local",
        "dedicated test database required"
    );
    let store = Store::connect(&url).await?;
    store.migrate().await?;
    let key = SigningKey::generate(&mut OsRng);
    let sdk = setl8_sdk::DevelopmentConfig::new(
        "setl8-sdk-dev-v1",
        "localnet",
        [1; 32],
        "9NAdnJ7ySQqPYuPKu6d6wCbcaHHMnzwFT6xEcRfXX2a7".parse()?,
        "2Z6WNsj4hNhKhmK9Cj3sXV5San9VYhh8gwtyvBfpP6ft".parse()?,
    )?;
    let account = setl8_sdk::derive_trading_account(
        &sdk,
        &Pubkey::new_from_array(key.verifying_key().to_bytes()),
        0,
    )
    .0
    .to_bytes();
    let t = 1_791_813_600;
    let config = AccountConfig {
        version: 1,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account,
            trader: key.verifying_key().to_bytes(),
            challenge_id: 0,
            size_micro: 100_000_000_000,
            phase: 2,
            tier_index: 8,
            opened_time: t,
        },
        rules: Rules {
            ruleset_version: 1,
            leverage_x: [50, 20, 20, 20, 10, 5, 5, 2],
            holding_fee_e6: [100, 200, 400, 200, 400, 400, 1000, 1600],
            commission_e6: [0; 8],
            markets: vec![Market {
                id: 0,
                class: 0,
                source: 2,
                feed_id: setl8_sdk::journal::feed_id(
                    &setl8_sdk::journal::NativeSha256,
                    2,
                    "EURUSD",
                ),
                max_age_secs: 60,
                status: 1,
                qty_step: 1000,
                qty_min: 1000,
                max_notional_micro: 1_000_000_000_000_000,
                sessions: vec![(0, 10_080)],
                half_spread_e6: 30,
            }],
        },
    };
    Runtime::new(&config)?;
    store.register(&config).await?;
    let sample = |sec: i64, value: i128| Input::Sample {
        market: 0,
        ts_ns: sec as u64 * 1_000_000_000,
        value,
        recv_ns: sec as u64 * 1_000_000_000 + 1_000_000,
        digest: [0; 32],
    };
    let sign = |nonce, kind, time| -> Result<SignedIntent> {
        let order = setl8_sdk::encode_order(&OrderIntent {
            kind,
            market: 0,
            side: 0,
            qty: 1_000_000_000,
            price_e12: 0,
            sl_e12: 0,
            tp_e12: 0,
            target_nonce: 0,
            client_time: time,
        })?;
        let message = setl8_sdk::signing_message(&account, nonce, &order)?;
        Ok(SignedIntent {
            nonce,
            order,
            signature: key.sign(&message).to_bytes(),
        })
    };
    let first = sign(1, IntentKind::Market, t)?;
    let events = vec![
        sample(t, 1_100_000_000_000_000_000),
        Input::Intent {
            intent: first.clone(),
        },
        sample(t, 1_101_000_000_000_000_000),
        Input::Drain {
            policy: DrainPolicy::default(),
        },
        Input::Tick { now: t + 1 },
        Input::Drain {
            policy: DrainPolicy::default(),
        },
        sample(t + 10, 1_102_000_000_000_000_000),
        Input::Intent {
            intent: sign(2, IntentKind::Close, t + 10)?,
        },
        Input::Tick { now: t + 11 },
        Input::Drain {
            policy: DrainPolicy::default(),
        },
    ];
    let id = hex::encode(account);
    for (i, e) in events.iter().enumerate() {
        if let Input::Intent { intent } = e {
            verify_intent(&config, intent)?;
        }
        store.append(&id, &format!("demo-{i}"), e).await?;
    }
    let view =
        setl8_execution::run_once(store.clone(), id.clone(), "demo-worker".into(), 30_000).await?;
    ensure!(
        view["balance_micro"] == "100000466955",
        "unexpected canonical balance"
    );
    let replay = setl8_execution::verify_recovery(store.clone(), id.clone()).await?;
    ensure!(view == replay, "recovery differs");
    let journals = store.journals(&id).await?;
    let result = json!({"account":id,"synthetic":true,"inputs":events.len(),"journals":journals,"view":view,"recovery_equal":true});
    std::fs::create_dir_all(".local/demo")?;
    std::fs::write(
        ".local/demo/account.json",
        serde_json::to_vec_pretty(&config)?,
    )?;
    std::fs::write(
        ".local/demo/intent.json",
        serde_json::to_vec_pretty(&first)?,
    )?;
    std::fs::write(
        ".local/demo/result.json",
        serde_json::to_vec_pretty(&result)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
