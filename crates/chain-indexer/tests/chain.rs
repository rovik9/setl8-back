//! Disposable signatures and two local RPC fixtures. No deployed-chain/validator evidence.
#[path = "../../../tools/test_database.rs"]
mod test_database;
use axum::{extract::State, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::{json, Value};
use setl8_chain_indexer::{
    decode::{decode_block, transaction_message},
    rpc::Session,
    Commitment, Indexer, Policy,
};
use setl8_common::{digest, Input};
use setl8_sdk::{
    bindings::BindingOptions,
    bindings_lev::*,
    transaction::{compile_unsigned_transaction, TransactionFormat, UnsignedTransactionInput},
    *,
};
use setl8_storage::Store;
use sqlx::Row;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

fn sdk() -> DevelopmentConfig {
    DevelopmentConfig::new(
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
fn event(name: &str, fields: Vec<u8>) -> Vec<u8> {
    let mut data = setl8_sdk::generated::EVENT_CPI_TAG.to_vec();
    data.extend_from_slice(&hex::decode(digest(format!("event:{name}").as_bytes())).unwrap()[..8]);
    data.extend(fields);
    data
}
fn packet(
    sdk: &DevelopmentConfig,
    key: &SigningKey,
    ix: Instruction,
    events: Vec<Vec<u8>>,
) -> Value {
    let compiled = compile_unsigned_transaction(
        sdk,
        &UnsignedTransactionInput {
            fee_payer: Pubkey::new_from_array(key.verifying_key().to_bytes()),
            recent_blockhash: [19; 32],
            instructions: vec![ix],
            compute_unit_limit: 400000,
            priority_fee_micro_lamports: None,
            format: TransactionFormat::Legacy,
            lookup_tables: vec![],
        },
    )
    .unwrap();
    assert_eq!(compiled.required_signers.len(), 1);
    let mut wire = compiled.unsigned_transaction.clone();
    wire[1..65].copy_from_slice(&key.sign(&compiled.serialized_message).to_bytes());
    let keys = compiled.message.static_account_keys();
    let emitter = keys.iter().position(|k| k == sdk.lev_program_id()).unwrap();
    let authority = keys
        .iter()
        .position(|k| k == &derive_event_authority(sdk).0)
        .unwrap();
    let inner=events.into_iter().map(|data|json!({"programIdIndex":emitter,"accounts":[authority],"data":bs58::encode(data).into_string(),"stackHeight":2})).collect::<Vec<_>>();
    json!({"transaction":[STANDARD.encode(wire),"base64"],"meta":{"err":null,"innerInstructions":[{"index":1,"instructions":inner}],"loadedAddresses":{"writable":[],"readonly":[]}}})
}
fn params() -> MarketParams {
    MarketParams {
        status: 1,
        feed_id: journal::feed_id(&journal::NativeSha256, 2, "BTC"),
        max_age_secs: 15,
        qty_step: 200,
        qty_min: 200,
        max_notional_usd: 1_000_000_000_000,
        session_count: 1,
        sessions: std::array::from_fn(|i| SessionMarket {
            start_min: 0,
            end_min: if i == 0 { 10080 } else { 0 },
        }),
        quote_conv_market: 65535,
    }
}
// Name disambiguation from RPC Session.
use setl8_sdk::bindings_lev::Session as SessionMarket;
struct Fixture {
    sdk: DevelopmentConfig,
    key: SigningKey,
    account: Pubkey,
    create: Vec<Value>,
    open: Value,
    hold: Value,
    update: Value,
}
fn fixture() -> Fixture {
    let sdk = sdk();
    let key = SigningKey::generate(&mut OsRng);
    let trader = Pubkey::new_from_array(key.verifying_key().to_bytes());
    let account = derive_trading_account(&sdk, &trader, 0).0;
    let config = derive_sector_config(&sdk).0;
    let authority = derive_event_authority(&sdk).0;
    let program = *sdk.lev_program_id();
    let system = "11111111111111111111111111111111".parse().unwrap();
    let options = BindingOptions::default();
    let market = build_create_market_instruction(
        &sdk,
        &CreateMarketAccounts {
            payer: trader,
            config,
            admin_a: trader,
            admin_b: trader,
            market: derive_market(&sdk, 0).0,
            system_program: system,
            event_authority: authority,
            program,
        },
        &CreateMarketInstructionArgs {
            args: CreateMarketArgs {
                market_id: 0,
                class: 6,
                params: params(),
            },
        },
        &options,
    )
    .unwrap();
    let mut sizes = [0; 10];
    sizes[0] = 100000;
    let mut spreads = [0; 128];
    spreads[0] = 50;
    let rules = build_create_ruleset_instruction(
        &sdk,
        &CreateRulesetAccounts {
            payer: trader,
            config,
            admin_a: trader,
            admin_b: trader,
            ruleset: derive_ruleset(&sdk, 1).0,
            system_program: system,
            event_authority: authority,
            program,
        },
        &CreateRulesetInstructionArgs {
            args: RuleSetArgs {
                version: 1,
                fee_bps: 40,
                tier_count: 1,
                ladder_len: 1,
                leverage_x: [50; 8],
                holding_fee_e6: [0; 8],
                commission_e6: [0; 8],
                tier_size: sizes,
                tier_cost: [0; 10],
                reset_ladder_bps: [0; 5],
                spread_e6: spreads,
            },
        },
        &options,
    )
    .unwrap();
    let purchase = PurchaseAccounts {
        trader,
        next_challenge_id: 0,
        ruleset_version: 1,
        vault_build_profile: VaultBuildProfile::Default,
        trader_token_account: trader,
        mint: "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
            .parse()
            .unwrap(),
        vault_sl8_token_account: trader,
        fee_token_account: trader,
    };
    let open_ix = build_open_account(&sdk, &purchase, 0);
    let mut fields = Vec::new();
    fields.extend_from_slice(&account.to_bytes());
    fields.extend_from_slice(&trader.to_bytes());
    fields.extend_from_slice(&0_u64.to_le_bytes());
    fields.extend_from_slice(&100000_u64.to_le_bytes());
    fields.extend_from_slice(&[0, 1]);
    fields.extend_from_slice(&1_u16.to_le_bytes());
    fields.extend_from_slice(&journal::genesis_hash(
        &journal::NativeSha256,
        &account.to_bytes(),
    ));
    fields.extend_from_slice(&1_791_813_600_i64.to_le_bytes());
    let opened = event("Opened", fields);
    let hold_ix = build_hold_account_instruction(
        &sdk,
        &HoldAccountAccounts {
            evaluator: trader,
            trading_account: account,
            wallet: derive_wallet_profile(&sdk, &trader).0,
            config,
            event_authority: authority,
            program,
        },
        &HoldAccountInstructionArgs {
            evidence_hash: [33; 32],
        },
        &options,
    )
    .unwrap();
    let mut fields = Vec::new();
    fields.extend_from_slice(&account.to_bytes());
    fields.extend_from_slice(&trader.to_bytes());
    fields.extend_from_slice(&[33; 32]);
    let held = event("AccountHeld", fields);
    let update_ix = build_update_market_instruction(
        &sdk,
        &UpdateMarketAccounts {
            config,
            admin_a: trader,
            admin_b: trader,
            market: derive_market(&sdk, 0).0,
            event_authority: authority,
            program,
        },
        &UpdateMarketInstructionArgs {
            args: UpdateMarketArgs {
                market_id: 0,
                params: MarketParams {
                    status: 2,
                    ..params()
                },
            },
        },
        &options,
    )
    .unwrap();
    Fixture {
        create: vec![
            packet(&sdk, &key, market, vec![]),
            packet(&sdk, &key, rules, vec![]),
        ],
        open: packet(&sdk, &key, open_ix, vec![opened]),
        hold: packet(&sdk, &key, hold_ix, vec![held]),
        update: packet(&sdk, &key, update_ix, vec![]),
        sdk,
        key,
        account,
    }
}
fn hash(n: u8) -> String {
    bs58::encode([n; 32]).into_string()
}
fn block(slot: u8, transactions: Vec<Value>) -> Value {
    json!({"blockhash":hash(slot),"parentSlot":u64::from(slot-1),"previousBlockhash":hash(slot-1),"blockTime":1791813600,"blockHeight":u64::from(slot),"transactions":transactions})
}
#[test]
fn signed_wire_and_event_envelope_validation() {
    let f = fixture();
    let b = block(102, vec![f.open.clone()]);
    let out = decode_block(&f.sdk, &b).unwrap();
    assert!(matches!(
        out[0],
        setl8_chain_indexer::decode::Effect::Origin { .. }
    ));
    let mut failed = b.clone();
    failed["transactions"][0]["meta"]["err"] = json!({"InstructionError":[1,1]});
    assert!(decode_block(&f.sdk, &failed).unwrap().is_empty());
    let mut corrupt = b.clone();
    let mut wire = STANDARD
        .decode(
            corrupt["transactions"][0]["transaction"][0]
                .as_str()
                .unwrap(),
        )
        .unwrap();
    wire[1] ^= 1;
    assert!(transaction_message(&wire).is_err());
    corrupt["transactions"][0]["transaction"][0] = json!(STANDARD.encode(wire));
    assert!(decode_block(&f.sdk, &corrupt).is_err());
    let mut spoof = b;
    spoof["transactions"][0]["meta"]["innerInstructions"][0]["instructions"][0]["accounts"] =
        json!([0]);
    assert!(decode_block(&f.sdk, &spoof).is_err());
    let mut invalid_policy = Policy {
        network: "test".into(),
        cluster: "devnet".into(),
        genesis_hash: hash(1),
        rpc_endpoints: ["https://one.example".into(), "https://two.example".into()],
        checkpoint_slot: 100,
        checkpoint_blockhash: hash(100),
        purpose: "synthetic_test".into(),
    };
    assert!(invalid_policy.sdk().is_err());
    invalid_policy.cluster = "localnet".into();
    invalid_policy.rpc_endpoints[0] = "https://user:secret@example.com".into();
    assert!(invalid_policy.sdk().is_err());
}
#[derive(Clone)]
struct RpcFixture {
    genesis: String,
    blocks: Arc<Mutex<BTreeMap<(String, i64), Value>>>,
}
async fn rpc_handler(State(state): State<RpcFixture>, Json(request): Json<Value>) -> Json<Value> {
    let result = match request["method"].as_str().unwrap() {
        "getGenesisHash" => json!(state.genesis),
        "getSlot" => {
            let level = request["params"][0]["commitment"].as_str().unwrap();
            json!(state
                .blocks
                .lock()
                .unwrap()
                .keys()
                .filter(|(l, _)| l == level)
                .map(|(_, slot)| *slot)
                .max()
                .unwrap_or(100))
        }
        "getBlocks" => {
            let level = request["params"][2]["commitment"].as_str().unwrap();
            let start = request["params"][0].as_i64().unwrap();
            let end = request["params"][1].as_i64().unwrap();
            json!(state
                .blocks
                .lock()
                .unwrap()
                .keys()
                .filter(|(l, s)| l == level && *s >= start && *s <= end)
                .map(|(_, s)| *s)
                .collect::<Vec<_>>())
        }
        "getBlock" => state
            .blocks
            .lock()
            .unwrap()
            .get(&(
                request["params"][1]["commitment"].as_str().unwrap().into(),
                request["params"][0].as_i64().unwrap(),
            ))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
}
async fn serve(state: RpcFixture) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/", post(rpc_handler))
                .with_state(state),
        )
        .await
        .unwrap();
    });
    (format!("http://{address}/"), handle)
}
async fn db() -> Store {
    test_database::store().await
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL; synthetic lifecycle projection boundary"]
async fn lifecycle_projection_never_appends_even_without_an_account_origin() {
    let store = db().await;
    let key = SigningKey::generate(&mut OsRng);
    let account = hex::encode(key.verifying_key().to_bytes());
    let policy = Policy {
        network: format!("operator-boundary-{account}"),
        cluster: "localnet".into(),
        genesis_hash: hash(1),
        rpc_endpoints: ["http://127.0.0.1:1/".into(), "http://127.0.0.1:2/".into()],
        checkpoint_slot: 100,
        checkpoint_blockhash: hash(100),
        purpose: "synthetic_test".into(),
    };
    let evidence = "synthetic decoded observation; no operator application".to_owned();
    let inputs = [
        Input::Held {
            held: true,
            evidence: evidence.clone(),
        },
        Input::PassRequested {
            now: 1_791_813_600,
            chain: setl8_common::ChainView {
                seq: 0,
                journal_hash: [0; 32],
                b: 100_000_000_000,
                flat: true,
                phase: 1,
            },
            replay: setl8_common::ReplayVerdict::Skipped,
            evidence: evidence.clone(),
        },
        Input::PassResolved {
            evidence: evidence.clone(),
        },
        Input::PhaseStarted {
            phase: 2,
            evidence: evidence.clone(),
        },
        Input::Ended { evidence },
    ];
    // Exercise every decoded lifecycle type at the projection boundary. Raw
    // capture/event durability is covered separately by the signed RPC test.
    let mut tx = store.pool().begin().await.unwrap();
    for (index, input) in inputs.into_iter().enumerate() {
        setl8_chain_indexer::project::apply(
            &mut tx,
            &policy,
            101,
            index as i32,
            &setl8_chain_indexer::decode::Effect::AccountInput {
                account: account.clone(),
                input,
            },
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    assert!(store.config(&account).await.is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ordered_inputs WHERE account=$1")
        .bind(&account)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "dedicated PostgreSQL and two local synthetic RPCs"]
async fn rpc_corroboration_finality_origin_recovery_and_configuration_barrier() {
    let f = fixture();
    let store = db().await;
    let blocks = Arc::new(Mutex::new(BTreeMap::new()));
    blocks
        .lock()
        .unwrap()
        .insert(("finalized".into(), 101), block(101, f.create.clone()));
    blocks
        .lock()
        .unwrap()
        .insert(("confirmed".into(), 101), block(101, f.create.clone()));
    let mut provisional = block(102, vec![]);
    provisional["blockhash"] = json!(hash(77));
    blocks
        .lock()
        .unwrap()
        .insert(("confirmed".into(), 102), provisional);
    let mut provisional_hold = block(103, vec![f.hold.clone()]);
    provisional_hold["blockhash"] = json!(hash(78));
    provisional_hold["previousBlockhash"] = json!(hash(77));
    blocks
        .lock()
        .unwrap()
        .insert(("confirmed".into(), 103), provisional_hold);
    blocks
        .lock()
        .unwrap()
        .insert(("finalized".into(), 102), block(102, vec![f.open.clone()]));
    blocks
        .lock()
        .unwrap()
        .insert(("finalized".into(), 103), block(103, vec![f.hold.clone()]));
    blocks.lock().unwrap().insert(
        ("finalized".into(), 104),
        block(104, vec![f.update.clone()]),
    );
    let state = RpcFixture {
        genesis: hash(1),
        blocks: blocks.clone(),
    };
    let (a, task_a) = serve(state.clone()).await;
    let (b, task_b) = serve(state).await;
    let network = format!("test-{}", hex::encode(f.key.verifying_key().to_bytes()));
    let policy = Policy {
        network: network.clone(),
        cluster: "localnet".into(),
        genesis_hash: hash(1),
        rpc_endpoints: [a, b],
        checkpoint_slot: 100,
        checkpoint_blockhash: hash(100),
        purpose: "synthetic_test".into(),
    };
    let indexer = Indexer::new(store.clone(), policy.clone()).await.unwrap();
    let mut rpc = Session::open(indexer.clone()).await.unwrap();
    let c = rpc.fetch_block(101, Commitment::Confirmed).await.unwrap();
    indexer.commit_block(c).await.unwrap();
    let c = rpc.fetch_block(102, Commitment::Confirmed).await.unwrap();
    indexer.commit_block(c).await.unwrap();
    let c = rpc.fetch_block(103, Commitment::Confirmed).await.unwrap();
    indexer.commit_block(c).await.unwrap();
    let account = hex::encode(f.account.to_bytes());
    assert!(store.config(&account).await.is_err());
    let provisional_review: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chain_lifecycle_review WHERE network=$1")
            .bind(&network)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(
        provisional_review, 0,
        "confirmed lifecycle evidence is not a finalized review item"
    );
    for slot in [101, 102, 103] {
        let c = rpc.fetch_block(slot, Commitment::Finalized).await.unwrap();
        indexer.commit_block(c).await.unwrap();
    }
    let config = store.config(&account).await.unwrap();
    assert_eq!(config.params.trader, f.key.verifying_key().to_bytes());
    assert_eq!(config.params.size_micro, 100_000_000_000);
    assert_eq!(config.rules.markets[0].source, 2);
    assert!(store.inputs(&account).await.unwrap().is_empty());
    let parked = sqlx::query("SELECT * FROM chain_lifecycle_review WHERE network=$1")
        .bind(&network)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(parked.get::<String, _>("account"), account);
    assert_eq!(parked.get::<String, _>("lifecycle_type"), "held");
    assert_eq!(
        parked.get::<String, _>("review_state"),
        "parked_operator_review"
    );
    assert!(parked.get::<Option<i64>, _>("prior_input_seq").is_none());
    assert_eq!(
        parked.get::<String, _>("observation_ref"),
        format!("chain:{network}:103:0")
    );
    let decoded = parked.get::<Value, _>("decoded_effect");
    assert_eq!(decoded["input"]["held"], true);
    assert_eq!(parked.get::<String, _>("blockhash"), hash(103));
    let raw_evidence = parked.get::<Value, _>("block_evidence");
    assert_eq!(raw_evidence["rpc_captures"].as_array().unwrap().len(), 2);
    let received: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE account=$1")
        .bind(&account)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(
        received, 0,
        "indexing a lifecycle observation cannot wake an account worker"
    );
    let orphan: String = sqlx::query_scalar(
        "SELECT state FROM chain_block_status WHERE network=$1 AND slot=102 AND blockhash=$2",
    )
    .bind(&network)
    .bind(hash(77))
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(orphan, "orphaned");
    let view =
        setl8_execution::run_once(store.clone(), account.clone(), "chain-test".into(), 30000)
            .await
            .unwrap();
    assert_eq!(
        view,
        setl8_evaluator_service::Runtime::new(&config)
            .unwrap()
            .view()
    );
    assert_eq!(
        view,
        setl8_execution::verify_recovery(store.clone(), account.clone())
            .await
            .unwrap()
    );
    // Reconstruct indexer/process state entirely from SQL, then deduplicate a finalized retry.
    let restarted = Indexer::new(store.clone(), policy).await.unwrap();
    let mut new_rpc = Session::open(restarted.clone()).await.unwrap();
    let retry = new_rpc
        .fetch_block(103, Commitment::Finalized)
        .await
        .unwrap();
    restarted.commit_block(retry).await.unwrap();
    assert!(store.inputs(&account).await.unwrap().is_empty());
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chain_lifecycle_review WHERE network=$1")
            .bind(&network)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(rows, 1, "recovery must retain one parked observation");

    // The existing explicit local operator append path still works. This is a
    // separate operator input, not automatic consumption of the parked event.
    let operator_input = Input::Held {
        held: true,
        evidence: "synthetic explicit local operator input".into(),
    };
    let receipt = store
        .append(&account, "explicit-operator-hold", &operator_input)
        .await
        .unwrap();
    let duplicate = store
        .append(&account, "explicit-operator-hold", &operator_input)
        .await
        .unwrap();
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.input_seq, receipt.input_seq);
    let view = setl8_execution::run_once(
        store.clone(),
        account.clone(),
        "operator-test".into(),
        30000,
    )
    .await
    .unwrap();
    assert!(matches!(
        store.inputs(&account).await.unwrap()[0].event,
        Input::Held { held: true, .. }
    ));
    assert_eq!(
        store.status(&account).await.unwrap()["processed_through"],
        "1"
    );
    assert_eq!(
        view,
        setl8_execution::verify_recovery(store.clone(), account.clone())
            .await
            .unwrap()
    );
    let c = new_rpc
        .fetch_block(104, Commitment::Finalized)
        .await
        .unwrap();
    restarted.commit_block(c).await.unwrap();
    assert!(matches!(
        store.inputs(&account).await.unwrap()[1].event,
        Input::ObservationBarrier { .. }
    ));
    assert!(setl8_execution::run_once(
        store.clone(),
        account.clone(),
        "after-config".into(),
        30000
    )
    .await
    .is_err());
    assert_eq!(
        store.status(&account).await.unwrap()["processed_through"],
        "1"
    );
    // Conflicting supposedly finalized history blocks indexing without undoing committed effects.
    blocks
        .lock()
        .unwrap()
        .insert(("finalized".into(), 102), block(102, vec![]));
    let mut contradiction = block(102, vec![]);
    contradiction["blockhash"] = json!(hash(88));
    blocks
        .lock()
        .unwrap()
        .insert(("finalized".into(), 102), contradiction);
    let c = new_rpc
        .fetch_block(102, Commitment::Finalized)
        .await
        .unwrap();
    assert!(restarted.commit_block(c).await.is_err());
    assert!(restarted.blocked().await.is_err());
    assert_eq!(restarted.head(Commitment::Finalized).await.unwrap().0, 104);
    task_a.abort();
    task_b.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "dedicated PostgreSQL and local RPC fixtures"]
async fn rpc_disagreement_wrong_genesis_and_long_skipped_ranges_do_not_lose_history() {
    let store = db().await;
    let key = SigningKey::generate(&mut OsRng);
    let id = hex::encode(key.verifying_key().to_bytes());
    let blocks = Arc::new(Mutex::new(BTreeMap::new()));
    let late = json!({"blockhash":hash(201),"parentSlot":100,"previousBlockhash":hash(100),"blockTime":1791813600,"transactions":[]});
    for level in ["confirmed", "finalized"] {
        blocks
            .lock()
            .unwrap()
            .insert((level.into(), 1001), late.clone());
    }
    let state = RpcFixture {
        genesis: hash(1),
        blocks: blocks.clone(),
    };
    let (a, ta) = serve(state.clone()).await;
    let (b, tb) = serve(state).await;
    let policy = Policy {
        network: format!("skips-{id}"),
        cluster: "localnet".into(),
        genesis_hash: hash(1),
        rpc_endpoints: [a, b],
        checkpoint_slot: 100,
        checkpoint_blockhash: hash(100),
        purpose: "synthetic_test".into(),
    };
    let indexer = Indexer::new(store.clone(), policy.clone()).await.unwrap();
    let mut session = Session::open(indexer.clone()).await.unwrap();
    session.sync_once().await.unwrap();
    assert_eq!(indexer.head(Commitment::Finalized).await.unwrap().0, 100);
    session.sync_once().await.unwrap();
    assert_eq!(indexer.head(Commitment::Finalized).await.unwrap().0, 1001);
    let scan: i64 = sqlx::query_scalar(
        "SELECT through_slot FROM chain_scan_cursors WHERE network=$1 AND commitment='finalized'",
    )
    .bind(&policy.network)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(scan, 1001);
    ta.abort();
    tb.abort();
    let left = RpcFixture {
        genesis: hash(1),
        blocks: Arc::new(Mutex::new(BTreeMap::from([(
            ("finalized".into(), 101),
            block(101, vec![]),
        )]))),
    };
    let mut wrong = block(101, vec![]);
    wrong["blockhash"] = json!(hash(55));
    let right = RpcFixture {
        genesis: hash(1),
        blocks: Arc::new(Mutex::new(BTreeMap::from([(
            ("finalized".into(), 101),
            wrong,
        )]))),
    };
    let (a, ta) = serve(left.clone()).await;
    let (b, tb) = serve(right).await;
    let policy = Policy {
        network: format!("disagree-{id}"),
        rpc_endpoints: [a, b],
        ..policy
    };
    let indexer = Indexer::new(store.clone(), policy.clone()).await.unwrap();
    let mut session = Session::open(indexer.clone()).await.unwrap();
    assert!(session
        .fetch_block(101, Commitment::Finalized)
        .await
        .is_err());
    assert_eq!(indexer.head(Commitment::Finalized).await.unwrap().0, 100);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chain_reconciliation_evidence WHERE network=$1")
            .bind(&policy.network)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(count, 1);
    ta.abort();
    tb.abort();
    let (a, ta) = serve(left).await;
    let (b, tb) = serve(RpcFixture {
        genesis: hash(2),
        blocks,
    })
    .await;
    let policy = Policy {
        network: format!("genesis-{id}"),
        rpc_endpoints: [a, b],
        ..policy
    };
    let indexer = Indexer::new(store.clone(), policy).await.unwrap();
    assert!(Session::open(indexer.clone()).await.is_err());
    assert!(indexer.blocked().await.is_err());
    ta.abort();
    tb.abort();
}
