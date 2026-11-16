//! Official SDK compilation and semantic comparison of the actual browser legacy message.
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use bincode::Options;
use p30_sdk::{
    p30_devnet::{self, Context, PurchaseInput, TestMint},
    Pubkey,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_message::Message;
use solana_sanitize::Sanitize;
use solana_signature::Signature;
use solana_transaction::Transaction;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub wallet: String,
    pub counter: String,
    pub tier_index: String,
    pub blockhash: String,
    pub priority_fee_micro_lamports: Option<String>,
    pub browser_message_base64: Option<String>,
}
fn decimal(s: &str) -> Result<u64> {
    ensure!(
        !s.is_empty()
            && s.len() <= 20
            && (s == "0" || !s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit()),
        "decimal"
    );
    Ok(s.parse()?)
}
fn decode(b: &[u8]) -> Result<Message> {
    ensure!(!b.is_empty() && b.len() <= 1167, "message_size");
    let m: Message = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(1232)
        .reject_trailing_bytes()
        .deserialize(b)?;
    m.sanitize()?;
    ensure!(m.serialize() == b, "canonical_message");
    Ok(m)
}
fn privileges(m: &Message) -> Result<BTreeMap<Pubkey, (bool, bool)>> {
    ensure!(
        m.header.num_required_signatures == 1 && m.header.num_readonly_signed_accounts == 0,
        "one_writable_payer"
    );
    let mut keys = BTreeMap::new();
    for (i, k) in m.account_keys.iter().enumerate() {
        let signer = i < usize::from(m.header.num_required_signatures);
        let writable = if signer {
            i < usize::from(
                m.header.num_required_signatures - m.header.num_readonly_signed_accounts,
            )
        } else {
            i < m.account_keys.len() - usize::from(m.header.num_readonly_unsigned_accounts)
        };
        ensure!(
            keys.insert(*k, (signer, writable)).is_none(),
            "duplicate_keys"
        );
    }
    let mut used = BTreeSet::from([0usize]);
    for ix in &m.instructions {
        used.insert(usize::from(ix.program_id_index));
        used.extend(ix.accounts.iter().map(|i| usize::from(*i)));
    }
    ensure!(used.len() == m.account_keys.len(), "unused_keys");
    Ok(keys)
}
pub fn compare(actual: &Message, expected: &Message) -> Result<()> {
    actual.sanitize()?;
    expected.sanitize()?;
    ensure!(
        actual.account_keys[0] == expected.account_keys[0]
            && actual.recent_blockhash == expected.recent_blockhash,
        "payer_or_blockhash"
    );
    ensure!(
        privileges(actual)? == privileges(expected)?,
        "privilege_or_key_mismatch"
    );
    ensure!(
        actual.instructions.len() == expected.instructions.len(),
        "instruction_count"
    );
    for (a, e) in actual.instructions.iter().zip(&expected.instructions) {
        ensure!(
            actual.account_keys[usize::from(a.program_id_index)]
                == expected.account_keys[usize::from(e.program_id_index)]
                && a.data == e.data,
            "instruction_program_or_data"
        );
        let aa = a
            .accounts
            .iter()
            .map(|i| actual.account_keys[usize::from(*i)])
            .collect::<Vec<_>>();
        let ee = e
            .accounts
            .iter()
            .map(|i| expected.account_keys[usize::from(*i)])
            .collect::<Vec<_>>();
        ensure!(aa == ee, "instruction_account_order");
    }
    Ok(())
}
pub fn build(i: &Input) -> Result<Value> {
    let wallet: Pubkey = i.wallet.parse()?;
    ensure!(wallet.to_string() == i.wallet, "wallet_canonical");
    let hash: Pubkey = i.blockhash.parse()?;
    ensure!(hash.to_string() == i.blockhash, "hash_canonical");
    let ctx = Context::new(&p30_devnet::reviewed_descriptor())?;
    let input = PurchaseInput {
        trader: wallet,
        next_challenge_id: decimal(&i.counter)?,
        tier_index: u8::try_from(decimal(&i.tier_index)?)?,
        mint: TestMint::Usdc,
    };
    let priority = i
        .priority_fee_micro_lamports
        .as_deref()
        .map(decimal)
        .transpose()?;
    let built = ctx.compile_purchase(&input, hash.to_bytes(), priority)?;
    let expected = decode(&built.serialized_message)?;
    let raw = if let Some(s) = &i.browser_message_base64 {
        ensure!(s.len() <= 1644, "base64_size");
        let b = STANDARD.decode(s)?;
        ensure!(STANDARD.encode(&b) == *s, "base64_canonical");
        b
    } else {
        built.serialized_message
    };
    let actual = decode(&raw)?;
    compare(&actual, &expected)?;
    let tx = bincode::serialize(&Transaction {
        signatures: vec![Signature::default()],
        message: actual,
    })?;
    ensure!(tx.len() <= 1232, "transaction_size");
    Ok(
        json!({"format":"legacy","unsigned_message_base64":STANDARD.encode(&raw),"message_sha256":format!("{:x}",Sha256::digest(&raw)),"unsigned_transaction_base64":STANDARD.encode(tx),"required_signers":[i.wallet],"compute_unit_limit":"400000","priority_fee_micro_lamports":i.priority_fee_micro_lamports,"browser_key_order":"may_differ_but_exact_browser_message_requires_server_revalidation"}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> Input {
        Input {
            wallet: Pubkey::new_unique().to_string(),
            counter: "0".into(),
            tier_index: "0".into(),
            blockhash: Pubkey::new_unique().to_string(),
            priority_fee_micro_lamports: Some("9007199254740993".into()),
            browser_message_base64: None,
        }
    }
    #[test]
    fn actual_bytes_and_exact_large_priority() {
        let mut i = input();
        let v = build(&i).unwrap();
        i.browser_message_base64 = Some(v["unsigned_message_base64"].as_str().unwrap().into());
        assert_eq!(build(&i).unwrap(), v);
        i.counter = "1".into();
        assert!(build(&i).is_err());
        i.counter = "0".into();
        i.priority_fee_micro_lamports = Some(u64::MAX.to_string());
        assert!(build(&i).is_err());
    }
    #[test]
    fn accepts_permuted_keys_but_rejects_privileges_data_trailing() {
        let mut i = input();
        let v = build(&i).unwrap();
        let b = STANDARD
            .decode(v["unsigned_message_base64"].as_str().unwrap())
            .unwrap();
        let mut m = decode(&b).unwrap();
        // Two writable unsigned keys can have different stable ordering in TS and Rust.
        let (a, z) = (1usize, 2usize);
        m.account_keys.swap(a, z);
        for ix in &mut m.instructions {
            for index in std::iter::once(&mut ix.program_id_index).chain(ix.accounts.iter_mut()) {
                if usize::from(*index) == a {
                    *index = z as u8;
                } else if usize::from(*index) == z {
                    *index = a as u8;
                }
            }
        }
        i.browser_message_base64 = Some(STANDARD.encode(m.serialize()));
        assert!(build(&i).is_ok());
        m.instructions.last_mut().unwrap().data[8] ^= 1;
        i.browser_message_base64 = Some(STANDARD.encode(m.serialize()));
        assert!(build(&i).is_err());
        let mut m = decode(&b).unwrap();
        m.header.num_readonly_unsigned_accounts += 1;
        i.browser_message_base64 = Some(STANDARD.encode(m.serialize()));
        assert!(build(&i).is_err());
        let mut b = b;
        b.push(0);
        i.browser_message_base64 = Some(STANDARD.encode(b));
        assert!(build(&i).is_err());
    }
}
