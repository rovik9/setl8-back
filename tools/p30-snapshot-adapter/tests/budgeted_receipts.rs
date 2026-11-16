//! Synthetic execution metadata and disposable deterministic keys only; never sent to a chain.
use ed25519_dalek::{Keypair, PublicKey, SecretKey, Signer};
use p30_sdk::{
    p30_devnet::{self, Context, PurchaseInput, TestMint},
    Pubkey,
};
use serde_json::{json, Value};
use setl8_p30_snapshot_adapter::receipt::{observe, ReceiptRequest};
use sha2::{Digest, Sha256};
use solana_message::{Message, VersionedMessage};
use std::collections::BTreeMap;

fn keys() -> Keypair {
    // Domain-separated test-only key. Origin explicitly authorized deterministic offline fixtures.
    let seed = Sha256::digest(b"setl8:p30:synthetic-budgeted-receipt:never-fund-or-submit:v1");
    let secret = SecretKey::from_bytes(&seed).unwrap();
    let public = PublicKey::from(&secret);
    Keypair { secret, public }
}
fn message_json(m: &Message) -> Value {
    json!({"accountKeys":m.account_keys.iter().map(|k|k.to_string()).collect::<Vec<_>>(),"header":{"numRequiredSignatures":m.header.num_required_signatures,"numReadonlySignedAccounts":m.header.num_readonly_signed_accounts,"numReadonlyUnsignedAccounts":m.header.num_readonly_unsigned_accounts},"recentBlockhash":m.recent_blockhash.to_string(),"instructions":m.instructions.iter().map(|i|json!({"programIdIndex":i.program_id_index,"accounts":i.accounts,"data":bs58::encode(&i.data).into_string(),"stackHeight":1})).collect::<Vec<_>>()})
}
fn resign(r: &mut ReceiptRequest, m: &Message) {
    let sig = bs58::encode(keys().sign(&m.serialize()).to_bytes()).into_string();
    r.expected.signature = sig.clone();
    for s in &mut r.sources {
        s.transaction["transaction"] = json!({"signatures":[sig],"message":message_json(m)});
    }
}
fn fixture(budget: bool, price: Option<u64>) -> (ReceiptRequest, Message) {
    let mut v: Value =
        serde_json::from_str(include_str!("data/public-a1-historical-receipt.json")).unwrap();
    v["evidence_purpose"] = json!("synthetic_test");
    let mut r: ReceiptRequest = serde_json::from_value(v).unwrap();
    let ctx = Context::new(&p30_devnet::reviewed_descriptor()).unwrap();
    let old: Pubkey = r.expected.wallet.parse().unwrap();
    let wallet = Pubkey::new_from_array(keys().public.to_bytes());
    assert_ne!(wallet, old);
    let input = |w| PurchaseInput {
        trader: w,
        next_challenge_id: 0,
        tier_index: 0,
        mint: TestMint::Usdc,
    };
    let old_ix = ctx.build_open_account(&input(old)).unwrap();
    let new_ix = ctx.build_open_account(&input(wallet)).unwrap();
    let map: BTreeMap<_, _> = old_ix
        .accounts
        .iter()
        .zip(&new_ix.accounts)
        .map(|(a, b)| (a.pubkey, b.pubkey))
        .collect();
    let old_keys = r.sources[0].transaction["transaction"]["message"]["accountKeys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().parse::<Pubkey>().unwrap())
        .collect::<Vec<_>>();
    let blockhash: solana_hash::Hash = r.sources[0].transaction["transaction"]["message"]
        ["recentBlockhash"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let m = if budget {
        match ctx
            .compile_purchase(&input(wallet), blockhash.to_bytes(), price)
            .unwrap()
            .message
        {
            VersionedMessage::Legacy(m) => m,
            _ => panic!("legacy"),
        }
    } else {
        Message::new_with_blockhash(&[new_ix], Some(&wallet), &blockhash)
    };
    let open_index = m.instructions.len() - 1;
    let remap = |i: &Value| {
        let old = old_keys[i.as_u64().unwrap() as usize];
        let new = map.get(&old).unwrap_or(&old);
        json!(m.account_keys.iter().position(|k| k == new).unwrap())
    };
    let account = ctx.trading_account(&wallet, 0).0;
    let genesis = p30_sdk::journal::genesis_hash(
        &|parts: &[&[u8]]| {
            let mut h = Sha256::new();
            for part in parts {
                h.update(part);
            }
            h.finalize().into()
        },
        &account.to_bytes(),
    );
    // Test-only Borsh fixture from the immutable Opened field order; no production event encoder.
    let event_prefix = bs58::decode(
        r.sources[0].transaction["meta"]["innerInstructions"][0]["instructions"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["data"]
            .as_str()
            .unwrap(),
    )
    .into_vec()
    .unwrap()[..16]
        .to_vec();
    let body = borsh::to_vec(&(
        account.to_bytes(),
        wallet.to_bytes(),
        0u64,
        2_500_000_000u64,
        0u8,
        1u8,
        1u16,
        genesis,
        1i64,
    ))
    .unwrap();
    let event = bs58::encode([event_prefix, body].concat()).into_string();
    for (i, s) in r.sources.iter_mut().enumerate() {
        s.label = if i == 0 {
            "fixture_alpha"
        } else {
            "fixture_beta"
        }
        .into();
        s.raw_transaction_sha256 = format!(
            "{:x}",
            Sha256::digest(format!("synthetic {budget} {price:?} {i}"))
        );
        s.raw_status_sha256 = "a".repeat(64);
        s.raw_program_capture_sha256 = "b".repeat(64);
        let group = &mut s.transaction["meta"]["innerInstructions"][0];
        group["index"] = json!(open_index);
        for row in group["instructions"].as_array_mut().unwrap() {
            row["programIdIndex"] = remap(&row["programIdIndex"]);
            for index in row["accounts"].as_array_mut().unwrap() {
                *index = remap(index);
            }
        }
        group["instructions"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["data"] = json!(event);
        for field in ["preTokenBalances", "postTokenBalances"] {
            for row in s.transaction["meta"][field].as_array_mut().unwrap() {
                row["accountIndex"] = remap(&row["accountIndex"]);
                if row["owner"] == old.to_string() {
                    row["owner"] = json!(wallet.to_string());
                }
            }
        }
        let mut logs = Vec::new();
        for _ in 0..open_index {
            logs.push(json!(
                "Program ComputeBudget111111111111111111111111111111 invoke [1]"
            ));
            logs.push(json!(
                "Program ComputeBudget111111111111111111111111111111 success"
            ));
        }
        logs.extend(
            s.transaction["meta"]["logMessages"]
                .as_array()
                .unwrap()
                .clone(),
        );
        s.transaction["meta"]["logMessages"] = json!(logs);
    }
    r.expected.wallet = wallet.to_string();
    resign(&mut r, &m);
    (r, m)
}
#[test]
fn exact_sdk_legacy_shapes_and_u64_prices_pass_as_synthetic_only() {
    for (budget, price) in [
        (false, None),
        (true, None),
        (true, Some(0)),
        (true, Some(9_007_199_254_740_993)),
        (true, Some(u64::MAX)),
    ] {
        let (r, m) = fixture(budget, price);
        let out = observe(&r).unwrap();
        assert_eq!(out["evidence_purpose"], "synthetic_test");
        assert_eq!(out["execution_finality_basis"], "synthetic_fixture");
        assert_eq!(
            out["open_instruction_index"],
            (m.instructions.len() - 1).to_string()
        );
        assert_eq!(
            out["priority_fee_micro_lamports"],
            price.map(|v| json!(v.to_string())).unwrap_or(Value::Null)
        );
        assert_eq!(out["serving_capability"], "disabled");
    }
}
#[test]
fn signed_wrong_prefix_order_duplicate_extra_and_cpi_index_refuse() {
    use solana_compute_budget_interface::ComputeBudgetInstruction as B;
    let (r, m) = fixture(true, Some(5));
    let mut bad = m.clone();
    bad.instructions[0].data = B::set_compute_unit_limit(399999).data;
    let mut x = r.clone();
    resign(&mut x, &bad);
    assert!(observe(&x).is_err());
    let mut bad = m.clone();
    bad.instructions.swap(0, 1);
    let mut x = r.clone();
    resign(&mut x, &bad);
    assert!(observe(&x).is_err());
    let mut bad = m.clone();
    bad.instructions[1] = bad.instructions[0].clone();
    let mut x = r.clone();
    resign(&mut x, &bad);
    assert!(observe(&x).is_err());
    let mut bad = m.clone();
    bad.instructions
        .push(m.instructions.last().unwrap().clone());
    let mut x = r.clone();
    resign(&mut x, &bad);
    assert!(observe(&x).is_err());
    let mut x = r.clone();
    for s in &mut x.sources {
        s.transaction["meta"]["innerInstructions"][0]["index"] = json!(0);
    }
    assert!(observe(&x).is_err());
    let mut x = r.clone();
    for s in &mut x.sources {
        s.transaction["transaction"]["message"]["instructions"][0]["data"] = json!("1");
    }
    assert!(observe(&x).is_err());
    let mut x = r.clone();
    for s in &mut x.sources {
        let extra = s.transaction["meta"]["innerInstructions"][0]["instructions"][2].clone();
        s.transaction["meta"]["innerInstructions"][0]["instructions"]
            .as_array_mut()
            .unwrap()
            .push(extra);
    }
    assert!(observe(&x).is_err());
}
