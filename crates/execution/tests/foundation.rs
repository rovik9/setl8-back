#[path = "../../../tools/test_database.rs"]
mod test_database;
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::json;
use setl8_common::*;
use setl8_evaluator_service::{verify_intent, Runtime};
use setl8_sdk::{IntentKind, OrderIntent};
use setl8_storage::Store;

const T: i64 = 1_791_813_600;
fn fixture() -> (AccountConfig, SigningKey) {
    let key = SigningKey::generate(&mut OsRng);
    let account = setl8_sdk::derive_trading_account(
        &development(),
        &setl8_sdk::Pubkey::new_from_array(key.verifying_key().to_bytes()),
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
            trader: key.verifying_key().to_bytes(),
            challenge_id: 0,
            size_micro: 100_000_000_000,
            phase: 2,
            tier_index: 8,
            opened_time: T,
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
    (c, key)
}
fn signed(
    c: &AccountConfig,
    key: &SigningKey,
    nonce: u32,
    kind: IntentKind,
    t: i64,
) -> SignedIntent {
    let order = setl8_sdk::encode_order(&OrderIntent {
        kind,
        market: 0,
        side: 0,
        qty: 1_000_000_000,
        price_e12: 0,
        sl_e12: 0,
        tp_e12: 0,
        target_nonce: 0,
        client_time: t,
    })
    .unwrap();
    let message = setl8_sdk::signing_message(&c.params.account, nonce, &order).unwrap();
    SignedIntent {
        nonce,
        order,
        signature: key.sign(&message).to_bytes(),
    }
}
fn sample(t: i64, price: i128) -> Input {
    Input::Sample {
        market: 0,
        ts_ns: t as u64 * 1_000_000_000,
        value: price,
        recv_ns: t as u64 * 1_000_000_000 + 1_000_000,
        digest: [0; 32],
    }
}
fn scenario(c: &AccountConfig, key: &SigningKey) -> Vec<Input> {
    vec![
        sample(T, 1_100_000_000_000_000_000),
        Input::Intent {
            intent: signed(c, key, 1, IntentKind::Market, T),
        },
        // A later sample in the same second must be selected by canonical code.
        sample(T, 1_101_000_000_000_000_000),
        Input::Drain {
            policy: DrainPolicy::default(),
        },
        Input::Tick { now: T + 1 },
        Input::Drain {
            policy: DrainPolicy::default(),
        },
        sample(T + 10, 1_102_000_000_000_000_000),
        Input::Intent {
            intent: signed(c, key, 2, IntentKind::Close, T + 10),
        },
        Input::Tick { now: T + 11 },
        Input::Drain {
            policy: DrainPolicy::default(),
        },
    ]
}
#[test]
fn real_signatures_canonical_execution_and_replay() {
    let (c, key) = fixture();
    let events = scenario(&c, &key);
    let mut runtime = Runtime::new(&c).unwrap();
    let out: Vec<_> = events.iter().map(|e| runtime.apply(e).unwrap()).collect();
    assert_eq!(out[1].outcome, Outcome::EvaluatorAccepted);
    assert!(
        out[3].journals.is_empty(),
        "draining does not close a second"
    );
    assert_eq!(out[4].view["positions"].as_array().unwrap().len(), 1);
    assert_eq!(out[5].journals.len(), 1);
    let fill = setl8_sdk::journal::JournalBatch::decode(
        &hex::decode(&out[5].journals[0].encoded_hex).unwrap(),
    )
    .unwrap();
    match fill.events[0] {
        setl8_sdk::journal::JournalEvent::Fill {
            price_e12, time, ..
        } => {
            assert_eq!(price_e12, 1_101_033_030_000);
            assert_eq!(time, T);
        }
        _ => panic!("expected canonical fill"),
    }
    let close = setl8_sdk::journal::JournalBatch::decode(
        &hex::decode(&out[9].journals[0].encoded_hex).unwrap(),
    )
    .unwrap();
    match close.events[0] {
        setl8_sdk::journal::JournalEvent::Close {
            pnl,
            credited,
            quick,
            ..
        } => {
            assert_eq!(pnl, 933_910);
            assert_eq!(credited, 466_955);
            assert!(quick);
        }
        _ => panic!("expected close"),
    }
    assert_eq!(out[9].view["balance_micro"], "100000466955");
    assert_eq!(out[9].view["q_tally"], "466955");
    assert_eq!(out[9].view["positions"], json!([]));
    let mut recovered = Runtime::new(&c).unwrap();
    for (e, expected) in events.iter().zip(&out) {
        assert_eq!(recovered.apply(e).unwrap(), *expected);
    }
    assert_eq!(recovered.archive(), runtime.archive());
    assert_eq!(recovered.intents(), runtime.intents());
    let mut forged = signed(&c, &key, 9, IntentKind::Market, T);
    forged.signature[0] ^= 1;
    assert!(verify_intent(&c, &forged).is_err());
    assert_eq!(
        Runtime::new(&c)
            .unwrap()
            .apply(&Input::Intent { intent: forged })
            .unwrap()
            .outcome,
        Outcome::Refused {
            reason: "BadSignature".into()
        }
    );
    let (_, wrong) = fixture();
    assert!(verify_intent(&c, &signed(&c, &wrong, 10, IntentKind::Market, T)).is_err());
    let mut other = c.clone();
    other.params.account[0] ^= 1;
    assert!(verify_intent(&other, &signed(&c, &key, 11, IntentKind::Market, T)).is_err());
}
#[test]
fn drain_clock_lifecycle_and_refusals_are_replay_inputs() {
    let (c, key) = fixture();
    let mut rt = Runtime::new(&c).unwrap();
    rt.apply(&sample(T, 1_100_000_000_000_000_000)).unwrap();
    let order = Input::Intent {
        intent: signed(&c, &key, 1, IntentKind::Market, T),
    };
    rt.apply(&order).unwrap();
    assert_eq!(
        rt.apply(&order).unwrap().outcome,
        Outcome::Refused {
            reason: "BadNonce".into()
        }
    );
    rt.apply(&Input::Tick { now: T + 1 }).unwrap();
    let d = Input::Drain {
        policy: DrainPolicy {
            heartbeat: true,
            ..DrainPolicy::default()
        },
    };
    let first = rt.apply(&d).unwrap();
    assert_eq!(first.journals.len(), 1);
    assert!(rt.apply(&d).unwrap().journals.is_empty());
    let before = rt.view();
    rt.apply(&Input::Tick { now: T - 1 }).unwrap();
    assert_eq!(before, rt.view());
    rt.apply(&Input::Held {
        held: true,
        evidence: "synthetic confirmed chain event".into(),
    })
    .unwrap();
    rt.apply(&Input::Ended {
        evidence: "synthetic confirmed abandonment".into(),
    })
    .unwrap();
    assert!(rt.view()["ended"].as_bool().unwrap());
    let p = DrainPolicy {
        compute_budget_ix: false,
        ..DrainPolicy::default()
    };
    assert!(rt.apply(&Input::Drain { policy: p }).is_err());
    assert!(rt
        .apply(&Input::MarketConfigurationChanged {
            market: c.rules.markets[0].clone(),
            evidence: "config change".into()
        })
        .is_err());
    let text = serde_json::to_string(&sample(T, i128::MAX)).unwrap();
    assert!(text.contains(&format!("\"{}\"", i128::MAX)));
    assert_eq!(
        serde_json::from_str::<Input>(&text).unwrap(),
        sample(T, i128::MAX)
    );
}

/// Database tests are explicit: a missing dedicated URL fails instead of passing as a skipped check.
async fn db() -> Store {
    test_database::store().await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated PostgreSQL; run tools/check.sh database"]
async fn postgres_durable_retry_recovery_atomicity_and_fences() {
    let store = db().await;
    let (c, key) = fixture();
    let account = hex::encode(c.params.account);
    Runtime::new(&c).unwrap();
    store.register(&c).await.unwrap();
    store.register(&c).await.unwrap();
    let mut changed = c.clone();
    changed.params.size_micro += 1_000_000;
    assert!(store.register(&changed).await.is_err());
    let events = scenario(&c, &key);
    for (i, e) in events.iter().enumerate() {
        if let Input::Intent { intent } = e {
            verify_intent(&c, intent).unwrap();
        }
        let r = store
            .append(&account, &format!("event-{i}"), e)
            .await
            .unwrap();
        assert_eq!(r.input_seq, i as i64 + 1);
    }
    let (a, b) = tokio::join!(
        store.append(&account, "retry-a", &events[1]),
        store.append(&account, "retry-b", &events[1])
    );
    assert!(a.unwrap().duplicate && b.unwrap().duplicate);
    let conflicting = Input::Intent {
        intent: signed(&c, &key, 1, IntentKind::Close, T),
    };
    assert!(store
        .append(&account, "different", &conflicting)
        .await
        .is_err());
    assert_eq!(store.inputs(&account).await.unwrap().len(), events.len());
    assert_eq!(
        store.intent(&account, 1).await.unwrap()["state"],
        "received"
    );
    let old = store.acquire(&account, "worker-a", 60_000).await.unwrap();
    assert!(store.acquire(&account, "worker-b", 60_000).await.is_err());
    let mut rt = Runtime::new(&c).unwrap();
    let r = rt.apply(&events[0]).unwrap();
    // Invalid output aborts the entire processing transaction, leaving no cursor/result/outbox advance.
    let bad = ProcessingResult {
        journals: vec![
            JournalWork {
                kind: BatchKind::PostJournal,
                encoded_hex: "".into(),
                markets: vec![],
                cu_limit: 1,
                tx_format: TxFormat::Legacy,
                seq: 0,
                journal_hash: "x".into(),
                account_after: json!({}),
                samples_committed: 0,
                intents_committed_bytes: 0
            };
            2
        ],
        ..r.clone()
    };
    assert!(store.commit(&old, 1, &bad, &[]).await.is_err());
    assert_eq!(
        store.status(&account).await.unwrap()["processed_through"],
        "0"
    );
    assert!(store.inputs(&account).await.unwrap()[0].result.is_none());
    store.commit(&old, 1, &r, &[]).await.unwrap();
    assert!(store.commit(&old, 1, &r, &[]).await.is_err());
    store.release(&old).await.unwrap();
    let new = store.acquire(&account, "worker-b", 60_000).await.unwrap();
    assert!(new.epoch > old.epoch);
    assert!(store.commit(&old, 2, &r, &[]).await.is_err());
    assert!(store.renew(&old, 60_000).await.is_err());
    store.release(&new).await.unwrap();
    let after = setl8_execution::run_once(
        store.clone(),
        account.clone(),
        "restarted-worker".into(),
        60_000,
    )
    .await
    .unwrap();
    let recovered = setl8_execution::verify_recovery(store.clone(), account.clone())
        .await
        .unwrap();
    assert_eq!(after, recovered);
    assert_eq!(after["balance_micro"], "100000466955");
    assert_eq!(store.journals(&account).await.unwrap().len(), 2);
    assert_eq!(
        store.intent(&account, 1).await.unwrap()["state"],
        "executed"
    );
    assert_eq!(
        store.intent(&account, 2).await.unwrap()["state"],
        "executed"
    );
    let again = setl8_execution::run_once(
        store.clone(),
        account.clone(),
        "retry-worker".into(),
        60_000,
    )
    .await
    .unwrap();
    assert_eq!(again, after);
    assert_eq!(store.journals(&account).await.unwrap().len(), 2);
    let lease = store.acquire(&account, "publisher", 60_000).await.unwrap();
    let work_id: i64 = sqlx::query_scalar(
        "SELECT work_id FROM journal_work WHERE account=$1 ORDER BY work_id LIMIT 1",
    )
    .bind(&account)
    .fetch_one(store.pool())
    .await
    .unwrap();
    let context = json!({"synthetic":true});
    let id = store
        .prepare_message(&lease, work_id, b"synthetic exact message", &context)
        .await
        .unwrap();
    assert_eq!(
        store
            .prepare_message(&lease, work_id, b"synthetic exact message", &context)
            .await
            .unwrap(),
        id
    );
    assert!(store
        .prepare_message(&old, work_id, b"stale message", &context)
        .await
        .is_err());
    store.release(&lease).await.unwrap();
    assert!(
        sqlx::query("UPDATE ordered_inputs SET input='{}' WHERE account=$1")
            .bind(&account)
            .execute(store.pool())
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE processing_results SET result='{}' WHERE account=$1")
            .bind(&account)
            .execute(store.pool())
            .await
            .is_err()
    );
}

fn development() -> setl8_sdk::DevelopmentConfig {
    setl8_sdk::DevelopmentConfig::new(
        "setl8-sdk-dev-v1",
        "localnet",
        [1; 32],
        "9NAdnJ7ySQqPYuPKu6d6wCbcaHHMnzwFT6xEcRfXX2a7"
            .parse()
            .unwrap(),
        "2Z6WNsj4hNhKhmK9Cj3sXV5San9VYhh8gwtyvBfpP6ft"
            .parse()
            .unwrap(),
    )
    .unwrap()
}
#[test]
fn publisher_preserves_metadata_and_exact_compiled_message() {
    let (c, key) = fixture();
    let mut rt = Runtime::new(&c).unwrap();
    let config = development();
    let accounts = setl8_sdk::JournalInstructionAccounts {
        evaluator: setl8_sdk::Pubkey::new_from_array([17; 32]),
        trader: setl8_sdk::Pubkey::new_from_array(c.params.trader),
        challenge_id: c.params.challenge_id,
        ruleset_version: c.rules.ruleset_version,
    };
    for input in scenario(&c, &key) {
        for work in rt.apply(&input).unwrap().journals {
            let mapped = setl8_publisher::sdk_batch(&work).unwrap();
            assert_eq!(mapped.batch_bytes, hex::decode(&work.encoded_hex).unwrap());
            assert_eq!(mapped.cu_limit, work.cu_limit);
            assert_eq!(mapped.markets, work.markets);
            let compiled =
                setl8_publisher::compile(&work, &config, &accounts, [19; 32], None, vec![])
                    .unwrap();
            assert_eq!(u64::from(compiled.compute_unit_limit), work.cu_limit);
            assert!(compiled.transaction_size <= 1232);
            assert_eq!(compiled.required_signers, vec![accounts.evaluator]);
            let request = setl8_publisher::SignRequest {
                account: c.params.account,
                work_id: 1,
                attempt_id: 1,
                lease_epoch: 1,
                holder: "test".into(),
                message: compiled.serialized_message.clone(),
                message_sha256: digest(&compiled.serialized_message),
                last_valid_block_height: 99,
            };
            request.validate_hash().unwrap();
            let mut changed = request;
            changed.message[0] ^= 1;
            assert!(changed.validate_hash().is_err());
            let mut oversized = work.clone();
            oversized.cu_limit = 1_400_001;
            assert!(setl8_publisher::compile(
                &oversized,
                &config,
                &accounts,
                [19; 32],
                None,
                vec![]
            )
            .is_err());
        }
    }
    assert!(setl8_sdk::DevelopmentConfig::new(
        "setl8-sdk-dev-v1",
        "devnet",
        [1; 32],
        *config.lev_program_id(),
        *config.vault_program_id()
    )
    .is_err());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated PostgreSQL; run tools/check.sh database"]
async fn postgres_concurrent_order_expiry_and_poison_input_recovery() {
    let store = db().await;
    let (c, _) = fixture();
    let account = hex::encode(c.params.account);
    store.register(&c).await.unwrap();
    let a = Input::Tick { now: T + 1 };
    let b = Input::Tick { now: T + 2 };
    let (first, second) = tokio::join!(
        store.append(&account, "clock-a", &a),
        store.append(&account, "clock-b", &b)
    );
    let mut seqs = vec![first.unwrap().input_seq, second.unwrap().input_seq];
    seqs.sort();
    assert_eq!(seqs, vec![1, 2]);
    let lease = store.acquire(&account, "expired-worker", 1).await.unwrap();
    sqlx::query("SELECT pg_sleep(0.02)")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(store.renew(&lease, 10_000).await.is_err());
    let new = store
        .acquire(&account, "replacement", 10_000)
        .await
        .unwrap();
    assert!(new.epoch > lease.epoch);
    store.release(&new).await.unwrap();
    setl8_execution::run_once(store.clone(), account.clone(), "worker".into(), 30_000)
        .await
        .unwrap();
    let before = store.status(&account).await.unwrap();
    let poison = Input::MarketConfigurationChanged {
        market: c.rules.markets[0].clone(),
        evidence: "recorded configuration update".into(),
    };
    store
        .append(&account, "market-update", &poison)
        .await
        .unwrap();
    assert!(
        setl8_execution::run_once(store.clone(), account.clone(), "restart".into(), 30_000)
            .await
            .is_err()
    );
    let status = store.status(&account).await.unwrap();
    assert_eq!(status["processed_through"], before["processed_through"]);
    assert!(status["worker_error"]
        .as_str()
        .unwrap()
        .contains("no public historical market/feed update API"));
    let recovered = setl8_execution::verify_recovery(store.clone(), account.clone())
        .await
        .unwrap();
    assert_eq!(recovered, before["view"]);
    assert!(
        setl8_execution::run_once(store.clone(), account.clone(), "retry".into(), 30_000)
            .await
            .is_err()
    );
    assert_eq!(
        store.status(&account).await.unwrap()["processed_through"],
        "2"
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox WHERE account=$1 AND topic='input_processed'",
    )
    .bind(&account)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(count, 2);
}

#[test]
fn refusal_detail_limit_stops_before_losing_evidence() {
    let (c, key) = fixture();
    let mut rt = Runtime::new(&c).unwrap();
    rt.apply(&sample(T, 1_100_000_000_000_000_000)).unwrap();
    for nonce in 1..=257 {
        assert_eq!(
            rt.apply(&Input::Intent {
                intent: signed(&c, &key, nonce, IntentKind::Market, T)
            })
            .unwrap()
            .outcome,
            Outcome::EvaluatorAccepted
        );
    }
    rt.apply(&Input::Held {
        held: true,
        evidence: "synthetic finalized hold before second closure".into(),
    })
    .unwrap();
    let err = rt.apply(&Input::Tick { now: T + 1 }).unwrap_err();
    assert!(err
        .to_string()
        .contains("refusal detail capacity exhausted"));
}

#[test]
fn lifecycle_sample_rejections_and_drain_boundaries_replay_exactly() {
    let (c, key) = fixture();
    let mut rt = Runtime::new(&c).unwrap();
    let initial = rt.view();
    let chain = ChainView {
        seq: 0,
        journal_hash: hex::decode(initial["journal_hash"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        b: c.params.size_micro,
        flat: true,
        phase: 2,
    };
    let events = vec![
        sample(T, 1_100_000_000_000_000_000),
        sample(T - 1, 1_100_000_000_000_000_000),
        Input::PassRequested {
            now: T + 1,
            chain,
            replay: ReplayVerdict::Valid,
            evidence: "synthetic finalized pass request".into(),
        },
        Input::Intent {
            intent: signed(&c, &key, 1, IntentKind::Market, T + 1),
        },
        Input::PassResolved {
            evidence: "synthetic pass rejection".into(),
        },
        Input::Held {
            held: true,
            evidence: "synthetic finalized hold".into(),
        },
        Input::Intent {
            intent: signed(&c, &key, 2, IntentKind::Market, T + 1),
        },
        Input::Tick { now: T + 2 },
        Input::Held {
            held: false,
            evidence: "synthetic finalized release".into(),
        },
        Input::PhaseStarted {
            phase: 3,
            evidence: "synthetic finalized phase start on flat account".into(),
        },
        Input::Gap {
            market: 0,
            from_ns: 1,
            to_ns: 2,
            evidence: "synthetic archive gap".into(),
        },
        Input::Drain {
            policy: DrainPolicy {
                heartbeat: true,
                ..DrainPolicy::default()
            },
        },
        Input::Ended {
            evidence: "synthetic finalized abandonment".into(),
        },
    ];
    let outputs: Vec<_> = events.iter().map(|e| rt.apply(e).unwrap()).collect();
    assert_eq!(
        outputs[1].outcome,
        Outcome::Refused {
            reason: "OutOfOrder".into()
        }
    );
    assert_eq!(
        outputs[2].outcome,
        Outcome::PassDecision {
            decision: "Reject(TargetNotReached)".into()
        }
    );
    assert_eq!(
        outputs[3].outcome,
        Outcome::Refused {
            reason: "AccountFrozen".into()
        }
    );
    assert_eq!(outputs[6].outcome, Outcome::EvaluatorAccepted);
    assert_eq!(outputs[7].refusals.len(), 1);
    assert_eq!(outputs[7].refusals[0].reason, "AccountHeld");
    assert_eq!(outputs[9].view["phase"], 3);
    let mut replay = Runtime::new(&c).unwrap();
    for (e, expected) in events.iter().zip(&outputs) {
        assert_eq!(replay.apply(e).unwrap(), *expected);
    }
    // Same event queue, different durable drain boundaries changes the commitment.
    let events = scenario(&c, &key);
    let mut split = Runtime::new(&c).unwrap();
    let mut combined = Runtime::new(&c).unwrap();
    for (i, e) in events.iter().enumerate() {
        split.apply(e).unwrap();
        if i != 5 {
            combined.apply(e).unwrap();
        }
    }
    assert_eq!(
        split.view()["balance_micro"],
        combined.view()["balance_micro"]
    );
    assert_ne!(
        split.view()["journal_hash"],
        combined.view()["journal_hash"]
    );
}
