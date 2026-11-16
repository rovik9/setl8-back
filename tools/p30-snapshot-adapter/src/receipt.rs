//! Offline historical origin evidence. RPC metadata is corroborated, not signed by the trader.
use anyhow::{ensure, Context as _, Result};
use p30_sdk::{
    p30_devnet::{self, Context, PurchaseInput, ReceiptExpectation, TestMint},
    Pubkey,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_message::{compiled_instruction::CompiledInstruction, Message, MessageHeader};
use solana_sanitize::Sanitize;
use solana_signature::Signature;
use solana_transaction::Transaction;
use spl_token::instruction::TokenInstruction;
use std::collections::{BTreeMap, BTreeSet};

pub const LIMIT: usize = 600_000;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedOrigin {
    pub signature: String,
    pub wallet: String,
    pub challenge_id: String,
    pub tier_index: String,
    pub mint: String,
    pub size_s: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcReceiptSource {
    pub label: String,
    pub genesis_hash: String,
    pub transaction: Value,
    pub signature_status: Value,
    pub program_observation: Value,
    pub program_context_slot: String,
    pub raw_transaction_sha256: String,
    pub raw_status_sha256: String,
    pub raw_program_capture_sha256: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRequest {
    pub schema_version: String,
    pub evidence_purpose: String,
    pub expected: ExpectedOrigin,
    pub sources: [RpcReceiptSource; 2],
}
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn n(v: &Value) -> Result<u64> {
    v.as_u64().context("integer_required")
}
fn dec(s: &str) -> Result<u64> {
    ensure!(
        !s.is_empty()
            && s.len() <= 20
            && (!s.starts_with('0') || s == "0")
            && s.bytes().all(|b| b.is_ascii_digit()),
        "decimal"
    );
    Ok(s.parse()?)
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().context("string_required")
}
fn array(v: &Value, max: usize) -> Result<&Vec<Value>> {
    let a = v.as_array().context("array_required")?;
    ensure!(a.len() <= max, "array_limit");
    Ok(a)
}
fn key(s: &str) -> Result<Pubkey> {
    let k: Pubkey = s.parse()?;
    ensure!(k.to_string() == s, "pubkey_canonical");
    Ok(k)
}
fn b58(s: &str, max: usize) -> Result<Vec<u8>> {
    ensure!(s.len() <= max * 2, "base58_limit");
    let b = bs58::decode(s).into_vec()?;
    ensure!(
        b.len() <= max && bs58::encode(&b).into_string() == s,
        "base58_canonical"
    );
    Ok(b)
}
fn index(v: &Value, len: usize) -> Result<usize> {
    let i = usize::try_from(n(v)?)?;
    ensure!(i < len, "account_index");
    Ok(i)
}
fn instruction(v: &Value, len: usize) -> Result<CompiledInstruction> {
    Ok(CompiledInstruction {
        program_id_index: u8::try_from(index(&v["programIdIndex"], len)?)?,
        accounts: array(&v["accounts"], 64)?
            .iter()
            .map(|i| Ok(u8::try_from(index(i, len)?)?))
            .collect::<Result<_>>()?,
        data: b58(text(&v["data"])?, 1232)?,
    })
}
fn message(v: &Value) -> Result<Message> {
    let keys = array(&v["accountKeys"], 64)?
        .iter()
        .map(|v| key(text(v)?))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !keys.is_empty() && keys.iter().collect::<BTreeSet<_>>().len() == keys.len(),
        "duplicate_message_keys"
    );
    let h = &v["header"];
    let m = Message {
        header: MessageHeader {
            num_required_signatures: u8::try_from(n(&h["numRequiredSignatures"])?)?,
            num_readonly_signed_accounts: u8::try_from(n(&h["numReadonlySignedAccounts"])?)?,
            num_readonly_unsigned_accounts: u8::try_from(n(&h["numReadonlyUnsignedAccounts"])?)?,
        },
        account_keys: keys.clone(),
        recent_blockhash: text(&v["recentBlockhash"])?.parse()?,
        instructions: array(&v["instructions"], 3)?
            .iter()
            .map(|i| instruction(i, keys.len()))
            .collect::<Result<_>>()?,
    };
    m.sanitize()?;
    ensure!(!m.instructions.is_empty(), "missing_open");
    Ok(m)
}
fn program_evidence(s: &RpcReceiptSource, slot: u64, d: &p30_devnet::Descriptor) -> Result<()> {
    let context = dec(&s.program_context_slot)?;
    ensure!(context >= slot, "program_observation_before_transaction");
    let programs = array(&s.program_observation["programs"], 2)?;
    ensure!(programs.len() == 2, "program_evidence_count");
    for prefix in ["lev", "vault"] {
        let p = programs
            .iter()
            .find(|p| p["program"] == d[&format!("{prefix}ProgramId")])
            .context("program_evidence_identity")?;
        let program = key(&d[&format!("{prefix}ProgramId")])?;
        let loader = key("BPFLoaderUpgradeab1e11111111111111111111111")?;
        let pd = Pubkey::find_program_address(&[program.as_ref()], &loader).0;
        ensure!(
            p["loader"] == loader.to_string()
                && p["program_data"] == pd.to_string()
                && p["upgrade_authority"] == d["upgradeAuthority"]
                && p["image_sha256"] == d[&format!("{prefix}ImageSha256")]
                && p["image_size"] == d[&format!("{prefix}ImageSize")]
                && dec(text(&p["upgrade_slot"])?)? <= slot,
            "program_image_upgrade_evidence"
        );
    }
    Ok(())
}
fn finalized(s: &RpcReceiptSource, slot: u64, signature: &str) -> Result<()> {
    let v = array(&s.signature_status["value"], 1)?;
    ensure!(v.len() == 1, "status_count");
    let v = &v[0];
    ensure!(
        n(&v["slot"])? == slot
            && v.get("err") == Some(&Value::Null)
            && v["confirmationStatus"] == "finalized"
            && v.get("confirmations") == Some(&Value::Null),
        "successful_finalized_status_required"
    );
    ensure!(
        n(&s.signature_status["context"]["slot"])? >= slot,
        "status_context"
    );
    ensure!(
        s.transaction["meta"].is_object() && s.transaction["meta"].get("err") == Some(&Value::Null),
        "successful_transaction_required"
    );
    ensure!(
        s.transaction["transaction"]["signatures"][0] == signature,
        "signature_identity"
    );
    for h in [
        &s.raw_transaction_sha256,
        &s.raw_status_sha256,
        &s.raw_program_capture_sha256,
    ] {
        ensure!(
            h.len() == 64
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "source_hash"
        );
    }
    Ok(())
}
fn logs(meta: &Value, expected: &[(Pubkey, u64)]) -> Result<()> {
    let mut calls = Vec::new();
    let mut stack = Vec::new();
    for v in array(&meta["logMessages"], 512)? {
        let line = text(v)?;
        ensure!(
            line.len() <= 2048 && !line.contains("Log truncated"),
            "incomplete_logs"
        );
        if let Some(rest) = line.strip_prefix("Program ") {
            if let Some((program, level)) = rest.split_once(" invoke [") {
                let depth: u64 = level.strip_suffix(']').context("invocation_log")?.parse()?;
                ensure!(
                    depth == stack.len() as u64 + 1 && depth <= 8,
                    "invocation_depth"
                );
                let p = key(program)?;
                stack.push(p);
                calls.push((p, depth));
            } else if let Some(program) = rest.strip_suffix(" success") {
                ensure!(stack.pop() == Some(key(program)?), "runtime_success_stack");
            } else {
                ensure!(!rest.contains(" failed:"), "runtime_failure");
            }
        }
    }
    ensure!(
        stack.is_empty() && calls == expected,
        "runtime_invocation_trace_mismatch"
    );
    Ok(())
}
fn balances(
    meta: &Value,
    keys: &[Pubkey],
    mint: Pubkey,
    roles: &BTreeMap<&str, (Pubkey, Pubkey)>,
) -> Result<BTreeMap<String, (u64, u64)>> {
    let mut out = BTreeMap::new();
    for (field, post) in [("preTokenBalances", false), ("postTokenBalances", true)] {
        let rows = array(&meta[field], 4)?;
        ensure!(rows.len() == 4, "token_balance_coverage");
        let mut seen = BTreeSet::new();
        for row in rows {
            let address = keys[index(&row["accountIndex"], keys.len())?];
            let (role, (_, authority)) = roles
                .iter()
                .find(|(_, p)| p.0 == address)
                .context("unexpected_token_balance_account")?;
            ensure!(seen.insert(*role), "duplicate_token_balance");
            ensure!(
                row["mint"] == mint.to_string()
                    && row["owner"] == authority.to_string()
                    && row["programId"] == spl_token::id().to_string()
                    && n(&row["uiTokenAmount"]["decimals"])? == 6,
                "token_balance_identity"
            );
            let amount = dec(text(&row["uiTokenAmount"]["amount"])?)?;
            let e = out.entry(role.to_string()).or_insert((0, 0));
            if post {
                e.1 = amount;
            } else {
                e.0 = amount;
            }
        }
    }
    Ok(out)
}
pub fn observe(r: &ReceiptRequest) -> Result<Value> {
    ensure!(r.schema_version == "1", "schema");
    ensure!(
        ["chain_observation", "synthetic_test"].contains(&r.evidence_purpose.as_str()),
        "evidence_purpose"
    );
    let labels: BTreeSet<_> = r.sources.iter().map(|s| s.label.as_str()).collect();
    ensure!(
        labels
            == if r.evidence_purpose == "chain_observation" {
                BTreeSet::from(["solana_public_devnet", "onfinality_public_devnet"])
            } else {
                BTreeSet::from(["fixture_alpha", "fixture_beta"])
            },
        "named_operator_or_fixture_pair"
    );
    let d = p30_devnet::reviewed_descriptor();
    let ctx = Context::new(&d)?;
    let e = &r.expected;
    let wallet = key(&e.wallet)?;
    let challenge = dec(&e.challenge_id)?;
    let tier = u8::try_from(dec(&e.tier_index)?)?;
    let mint = match e.mint.as_str() {
        "usdc" => TestMint::Usdc,
        "usdt" => TestMint::Usdt,
        _ => anyhow::bail!("mint"),
    };
    let p = PurchaseInput {
        trader: wallet,
        next_challenge_id: challenge,
        tier_index: tier,
        mint,
    };
    let canonical = ctx.build_open_account(&p)?;
    let tx = &r.sources[0].transaction;
    let slot = n(&tx["slot"])?;
    for s in &r.sources {
        ensure!(
            s.genesis_hash == d["genesisHash"] && s.transaction == *tx,
            "rpc_transaction_sources_disagree"
        );
        finalized(s, slot, &e.signature)?;
        program_evidence(s, slot, &d)?;
    }
    ensure!(tx["version"] == "legacy", "unsupported_transaction_version");
    let msg = message(&tx["transaction"]["message"])?;
    let signatures = array(&tx["transaction"]["signatures"], 64)?
        .iter()
        .map(|s| Ok(text(s)?.parse::<Signature>()?))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        signatures.len() == usize::from(msg.header.num_required_signatures)
            && !signatures.is_empty(),
        "signature_count"
    );
    let transaction = Transaction {
        signatures,
        message: msg,
    };
    transaction.sanitize()?;
    transaction.verify()?;
    let msg = &transaction.message;
    let wire = bincode::serialize(&transaction)?;
    let wire_len = wire.len();
    ensure!(wire_len <= 1232, "packet_size");
    ensure!(
        msg.account_keys[0] == wallet && msg.is_signer(0),
        "wallet_signer"
    );
    let open_index = msg.instructions.len() - 1;
    let mut priority_price = None;
    if open_index > 0 {
        use solana_compute_budget_interface::ComputeBudgetInstruction as Budget;
        let limit = ctx.build_open_account_plan(&p)?.instructions[0].clone();
        for (i, compiled) in msg.instructions[..open_index].iter().enumerate() {
            let expected = if i == 0 {
                limit.clone()
            } else {
                let parsed: Budget = borsh::from_slice(&compiled.data)?;
                let value = match parsed {
                    Budget::SetComputeUnitPrice(v) => v,
                    _ => anyhow::bail!("budget_price_required"),
                };
                priority_price = Some(value);
                Budget::set_compute_unit_price(value)
            };
            let program_index = usize::from(compiled.program_id_index);
            ensure!(
                compiled.accounts.is_empty()
                    && msg.account_keys[program_index] == expected.program_id
                    && compiled.data == expected.data
                    && !msg.is_signer(program_index)
                    && !msg.is_maybe_writable(program_index, None),
                "exact_sdk_budget_prefix"
            );
        }
    }
    let top = &msg.instructions[open_index];
    ensure!(
        msg.account_keys[usize::from(top.program_id_index)] == canonical.program_id
            && top.data == canonical.data
            && top.accounts.len() == canonical.accounts.len(),
        "signed_open_instruction"
    );
    for (index, expected) in top.accounts.iter().zip(&canonical.accounts) {
        let i = usize::from(*index);
        ensure!(
            msg.account_keys[i] == expected.pubkey
                && msg.is_signer(i) == expected.is_signer
                && msg.is_maybe_writable(i, None) == expected.is_writable,
            "signed_open_account_meta"
        );
    }
    let mut used = BTreeSet::from([wallet]);
    for ix in &msg.instructions {
        used.insert(msg.account_keys[usize::from(ix.program_id_index)]);
        for i in &ix.accounts {
            used.insert(msg.account_keys[usize::from(*i)]);
        }
    }
    ensure!(
        used.len() == msg.account_keys.len(),
        "unrelated_message_accounts"
    );
    let account = ctx.trading_account(&wallet, challenge).0;
    let journal_genesis = p30_sdk::journal::genesis_hash(
        &|parts: &[&[u8]]| {
            let mut h = Sha256::new();
            for part in parts {
                h.update(part);
            }
            h.finalize().into()
        },
        &account.to_bytes(),
    );
    let expectation = ReceiptExpectation {
        purchase: p,
        size_s: dec(&e.size_s)?,
        genesis_hash: journal_genesis,
    };
    let meta = &tx["meta"];
    let groups = array(&meta["innerInstructions"], 1)?;
    ensure!(
        groups.len() == 1 && n(&groups[0]["index"])? == open_index as u64,
        "inner_group"
    );
    let lev = canonical.program_id;
    let vault = key(&d["vaultProgramId"])?;
    let token = key(&spl_token::id().to_string())?;
    let mint_key = ctx.mint(mint);
    let fee_owner = key(&d["feeWallet"])?;
    let platform = key(&d["vaultSl8Wallet"])?;
    let roles = BTreeMap::from([
        ("trader", (ctx.token_account(&wallet, mint), wallet)),
        ("pool", (ctx.pool(mint).0, ctx.vault_state().0)),
        ("platform", (ctx.token_account(&platform, mint), platform)),
        ("fee", (ctx.token_account(&fee_owner, mint), fee_owner)),
    ]);
    let mut expected_calls = msg.instructions[..open_index]
        .iter()
        .map(|ix| (msg.account_keys[usize::from(ix.program_id_index)], 1))
        .collect::<Vec<_>>();
    expected_calls.push((lev, 1));
    let mut stack = vec![lev];
    let mut opened = None;
    let mut transfers = BTreeMap::new();
    for raw in array(&groups[0]["instructions"], 64)? {
        let depth = usize::try_from(n(&raw["stackHeight"])?)?;
        ensure!(
            (2..=8).contains(&depth) && depth <= stack.len() + 1,
            "inner_depth"
        );
        stack.truncate(depth - 1);
        let parent = *stack.last().context("cpi_parent")?;
        let ix = instruction(raw, msg.account_keys.len())?;
        let program = msg.account_keys[usize::from(ix.program_id_index)];
        stack.push(program);
        expected_calls.push((program, depth as u64));
        if program == lev {
            ensure!(
                opened.is_none()
                    && depth == 2
                    && parent == lev
                    && ix.accounts.len() == 1
                    && msg.account_keys[usize::from(ix.accounts[0])] == ctx.event_authority().0,
                "opened_cpi_origin"
            );
            opened = Some(ctx.decode_opened_receipt(&program, &ix.data, &expectation)?);
        } else if program == token {
            let (amount, decimals) = match TokenInstruction::unpack(&ix.data)? {
                TokenInstruction::TransferChecked { amount, decimals } => (amount, decimals),
                _ => anyhow::bail!("unsupported_token_instruction"),
            };
            ensure!(decimals == 6 && ix.accounts.len() == 4, "transfer_shape");
            let accounts = ix
                .accounts
                .iter()
                .map(|i| msg.account_keys[usize::from(*i)])
                .collect::<Vec<_>>();
            ensure!(
                accounts[0] == roles["trader"].0
                    && accounts[1] == mint_key
                    && accounts[3] == wallet,
                "token_transfer_source"
            );
            let role = roles
                .iter()
                .find(|(role, p)| **role != "trader" && p.0 == accounts[2])
                .map(|(role, _)| *role)
                .context("transfer_destination")?;
            ensure!(
                (role == "fee" && parent == lev && depth == 2)
                    || (role != "fee" && parent == vault && depth == 3),
                "token_transfer_cpi_parent"
            );
            ensure!(
                transfers.insert(role.to_string(), amount).is_none(),
                "duplicate_transfer"
            );
        } else {
            ensure!(
                program == vault || program == key("11111111111111111111111111111111")?,
                "unexpected_cpi_program"
            );
        }
    }
    logs(meta, &expected_calls)?;
    let opened = opened.context("missing_opened_cpi")?;
    let b = balances(meta, &msg.account_keys, mint_key, &roles)?;
    ensure!(transfers.len() == 3, "transfer_coverage");
    let mut total = 0u64;
    for role in ["fee", "pool", "platform"] {
        let amount = transfers[role];
        ensure!(
            b[role].1.checked_sub(b[role].0) == Some(amount),
            "destination_token_delta"
        );
        total = total.checked_add(amount).context("delta_overflow")?;
    }
    ensure!(
        b["trader"].0.checked_sub(b["trader"].1) == Some(total),
        "trader_token_delta"
    );
    Ok(
        json!({"format":"setl8-p30-historical-origin-observation-v1","evidence_purpose":r.evidence_purpose,"transaction_signature":e.signature,"transaction_slot":slot.to_string(),"open_instruction_index":open_index.to_string(),"compute_unit_limit":if open_index>0{Some("400000")}else{None},"priority_fee_micro_lamports":priority_price.map(|v|v.to_string()),"message_sha256":hash(&msg.serialize()),"wire_transaction_sha256":hash(&wire),"wire_transaction_size":wire_len.to_string(),"transaction_signatures_verified":true,"execution_finality_basis":if r.evidence_purpose=="chain_observation"{"two_named_operator_finalized_rpc_reports"}else{"synthetic_fixture"},"metadata_cryptographic_proof":false,"raw_capture_binding":"offline_driver_manifest_validation_required","operator_infrastructure_independence":"not_established","opened_cpi_correlated":true,"account":opened.account.to_string(),"wallet":opened.trader.to_string(),"challenge_id":opened.challenge_id.to_string(),"tier_index":opened.tier_index.to_string(),"account_size_micro_usd":opened.size_s.to_string(),"opened_time_unix_s":opened.time.to_string(),"journal_genesis_hash_hex":journal_genesis.iter().map(|b|format!("{b:02x}")).collect::<String>(),"network_genesis_hash":d["genesisHash"],"token_mint":mint_key.to_string(),"token_decimals":"6","reported_token_debit_atoms":total.to_string(),"reported_fee_atoms":transfers["fee"].to_string(),"reported_pool_credit_atoms":transfers["pool"].to_string(),"reported_platform_credit_atoms":transfers["platform"].to_string(),"origin_observed":true,"current_owned_account_verified":false,"ownership_sql_written":false,"quote_match":"not_attempted_historical_origin_only","payment_match":null,"serving_capability":"disabled","evaluator_registration":false,"lifecycle_application":false,"deduplication_key":format!("{}:{}:0",e.signature,account),"source_evidence":r.sources.iter().map(|s|json!({"label":s.label,"raw_transaction_sha256":s.raw_transaction_sha256,"raw_status_sha256":s.raw_status_sha256,"raw_program_capture_sha256":s.raw_program_capture_sha256,"program_context_slot":s.program_context_slot})).collect::<Vec<_>>() }),
    )
}
