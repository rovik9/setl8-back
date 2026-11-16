//! Offline P30 snapshot adapter. Decoding/calculation is never fresh RPC admission or payment evidence.
#![recursion_limit = "256"]
pub mod message;
pub mod observation;
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use p30_sdk::{
    p30_devnet::{self, Context, Descriptor, TestMint},
    Pubkey,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use spl_token::{
    solana_program::program_pack::Pack,
    state::{Account as TokenAccount, AccountState, Mint},
};
use std::collections::BTreeMap;

pub const MAX_INPUT: usize = 65_536;
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSnapshot {
    pub role: String,
    pub address: String,
    pub owner: Option<String>,
    pub data_base64: Option<String>,
    pub executable: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSnapshot {
    pub label: String,
    pub genesis_hash: String,
    pub commitment: String,
    pub context_slot: String,
    pub received_unix_ns: String,
    pub raw_response_sha256: String,
    pub accounts: Vec<AccountSnapshot>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRequest {
    pub schema_version: String,
    pub evidence_purpose: String,
    #[serde(deserialize_with = "unique_descriptor")]
    pub descriptor: Descriptor,
    pub wallet: String,
    pub mint: String,
    pub tier_index: String,
    pub minimum_context_slot: String,
    pub providers: [ProviderSnapshot; 2],
}
fn unique_descriptor<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Descriptor, D::Error> {
    struct Unique;
    impl<'de> serde::de::Visitor<'de> for Unique {
        type Value = Descriptor;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique bounded P30 descriptor")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut access: M,
        ) -> std::result::Result<Descriptor, M::Error> {
            let mut map = Descriptor::new();
            while let Some((k, v)) = access.next_entry::<String, String>()? {
                if map.len() >= 40 || map.insert(k, v).is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate or oversized descriptor",
                    ));
                }
            }
            Ok(map)
        }
    }
    d.deserialize_map(Unique)
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn decimal(s: &str) -> Result<u64> {
    ensure!(
        !s.is_empty()
            && s.len() <= 20
            && (!s.starts_with('0') || s == "0")
            && s.bytes().all(|b| b.is_ascii_digit()),
        "invalid_decimal"
    );
    Ok(s.parse()?)
}
fn key(s: &str) -> Result<Pubkey> {
    let k: Pubkey = s.parse().map_err(|_| anyhow::anyhow!("invalid_pubkey"))?;
    ensure!(k.to_string() == s, "noncanonical_pubkey");
    Ok(k)
}
fn bytes(s: &str) -> Result<Vec<u8>> {
    ensure!(s.len() <= 4096, "account_bytes_limit");
    let b = STANDARD.decode(s)?;
    ensure!(STANDARD.encode(&b) == s, "noncanonical_base64");
    Ok(b)
}
fn data(a: &AccountSnapshot) -> Result<(Pubkey, Pubkey, Vec<u8>)> {
    ensure!(!a.executable, "data_account_is_executable");
    Ok((
        key(&a.address)?,
        key(a.owner.as_deref().context("missing_account_owner")?)?,
        bytes(
            a.data_base64
                .as_deref()
                .context("required_account_absent")?,
        )?,
    ))
}
fn record<'a>(m: &'a BTreeMap<String, AccountSnapshot>, role: &str) -> Result<&'a AccountSnapshot> {
    m.get(role).context("required_snapshot_role_missing")
}
fn token(
    a: &AccountSnapshot,
    address: Pubkey,
    mint: Pubkey,
    authority: Pubkey,
) -> Result<TokenAccount> {
    let (actual, owner, b) = data(a)?;
    ensure!(
        actual == address && owner.to_bytes() == spl_token::id().to_bytes(),
        "token_identity_mismatch"
    );
    let v =
        TokenAccount::unpack(&b).map_err(|_| anyhow::anyhow!("invalid_classic_token_account"))?;
    ensure!(
        v.state == AccountState::Initialized
            && v.mint.to_bytes() == mint.to_bytes()
            && v.owner.to_bytes() == authority.to_bytes()
            && v.is_native.is_none(),
        "token_state_mint_authority_mismatch"
    );
    Ok(v)
}
pub fn amounts(price: u64, bps: u16) -> Result<(u64, u64)> {
    let n = u128::from(price) * u128::from(bps);
    let fee = u64::try_from(n.div_ceil(10_000))?;
    Ok((fee, price.checked_add(fee).context("token_total_overflow")?))
}
fn checked_records(
    req: &SnapshotRequest,
    ctx: &Context,
) -> Result<(BTreeMap<String, AccountSnapshot>, Value)> {
    ensure!(
        req.schema_version == "1"
            && ["synthetic_test", "unadmitted_rpc"].contains(&req.evidence_purpose.as_str()),
        "unsupported_snapshot_format"
    );
    let minimum = decimal(&req.minimum_context_slot)?;
    let mut maps = Vec::new();
    let mut refs = Vec::new();
    let roles = [
        "sector_config",
        "ruleset",
        "registry",
        "vault_state",
        "wallet_profile",
        "mint",
        "trader_token",
        "pool_token",
        "vault_platform_token",
        "fee_token",
        "next_account",
    ];
    for provider in &req.providers {
        ensure!(
            (1..=80).contains(&provider.label.len())
                && provider
                    .label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "provider_label_not_url_required"
        );
        ensure!(
            provider.commitment == "finalized"
                && provider.genesis_hash == req.descriptor["genesisHash"],
            "snapshot_commitment_genesis_mismatch"
        );
        ensure!(
            decimal(&provider.context_slot)? >= minimum,
            "context_below_minimum"
        );
        decimal(&provider.received_unix_ns)?;
        ensure!(
            provider.raw_response_sha256.len() == 64
                && provider
                    .raw_response_sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid_response_hash"
        );
        ensure!(
            provider.accounts.len() == roles.len(),
            "snapshot_role_count"
        );
        let mut map = BTreeMap::new();
        for a in &provider.accounts {
            ensure!(
                roles.contains(&a.role.as_str()) && map.insert(a.role.clone(), a.clone()).is_none(),
                "duplicate_unknown_snapshot_role"
            );
            key(&a.address)?;
            if let Some(b) = &a.data_base64 {
                bytes(b)?;
            }
        }
        let digest = hash(&serde_json::to_vec(&map)?);
        refs.push(json!({"label":provider.label,"context_slot":provider.context_slot,"received_unix_ns":provider.received_unix_ns,"claimed_raw_response_sha256":provider.raw_response_sha256,"snapshot_set_sha256":digest}));
        maps.push(map);
    }
    ensure!(
        req.providers[0].label != req.providers[1].label,
        "distinct_provider_labels_required"
    );
    ensure!(
        serde_json::to_vec(&maps[0])? == serde_json::to_vec(&maps[1])?,
        "corroborating_account_snapshots_disagree"
    );
    // Context validates only the descriptor tuple. No claim of live genesis/image/RPC authentication follows.
    let _ = ctx;
    Ok((maps.remove(0), Value::Array(refs)))
}
pub fn decode_and_quote(req: &SnapshotRequest) -> Result<Value> {
    ensure!(
        serde_json::to_vec(req)?.len() <= MAX_INPUT,
        "snapshot_input_limit"
    );
    let ctx =
        Context::new(&req.descriptor).map_err(|_| anyhow::anyhow!("p30_descriptor_mismatch"))?;
    let (m, provenance) = checked_records(req, &ctx)?;
    let trader = key(&req.wallet)?;
    let mint = match req.mint.as_str() {
        "usdc" => TestMint::Usdc,

        _ => anyhow::bail!("unsupported_p30_test_mint"),
    };
    let selected = usize::try_from(decimal(&req.tier_index)?)?;
    let a = record(&m, "sector_config")?;
    let (addr, owner, b) = data(a)?;
    let config = ctx
        .decode_sector_config(&addr, &owner, &b)
        .map_err(|_| anyhow::anyhow!("invalid_p30_sector_config"))?;
    let a = record(&m, "ruleset")?;
    let (addr, owner, b) = data(a)?;
    let rules = ctx
        .decode_ruleset(&addr, &owner, &b)
        .map_err(|_| anyhow::anyhow!("invalid_p30_ruleset"))?;
    let a = record(&m, "registry")?;
    let (addr, owner, b) = data(a)?;
    let registry = ctx
        .decode_product_registry(&addr, &owner, &b)
        .map_err(|_| anyhow::anyhow!("invalid_p30_registry"))?;
    let a = record(&m, "vault_state")?;
    let (addr, owner, b) = data(a)?;
    let vault = ctx
        .decode_vault_state(&addr, &owner, &b)
        .map_err(|_| anyhow::anyhow!("invalid_p30_vault_state"))?;
    ensure!(
        config.paused == 0 && registry.active,
        "purchase_configuration_paused"
    );
    ensure!(selected < usize::from(rules.tier_count), "tier_unavailable");
    let wallet = record(&m, "wallet_profile")?;
    ensure!(
        key(&wallet.address)? == ctx.wallet(&trader).0,
        "wallet_profile_address_mismatch"
    );
    let (next, active, absence) = if wallet.data_base64.is_none() {
        ensure!(
            wallet.owner.is_none() && !wallet.executable,
            "ambiguous_wallet_profile_absence"
        );
        (0, 0, true)
    } else {
        let (addr, owner, b) = data(wallet)?;
        let p = ctx
            .decode_wallet_profile(&addr, &owner, &b)
            .map_err(|_| anyhow::anyhow!("invalid_p30_wallet_profile"))?;
        ensure!(p.trader == trader, "wallet_profile_foreign_trader");
        ensure!(
            p.banned == 0 && p.active_count < 5,
            "wallet_not_available_for_purchase"
        );
        (p.next_challenge_id, p.active_count, false)
    };
    next.checked_add(1).context("wallet_counter_exhausted")?;
    let expected = ctx.trading_account(&trader, next).0;
    let next_account = record(&m, "next_account")?;
    ensure!(
        key(&next_account.address)? == expected
            && next_account.owner.is_none()
            && next_account.data_base64.is_none()
            && !next_account.executable,
        "next_account_already_exists_or_mismatch"
    );
    let mint_key = ctx.mint(mint);
    let (addr, owner, b) = data(record(&m, "mint")?)?;
    ensure!(
        addr == mint_key && owner.to_bytes() == spl_token::id().to_bytes(),
        "mint_owner_address_mismatch"
    );
    let mint_state =
        Mint::unpack(&b).map_err(|_| anyhow::anyhow!("invalid_initialized_classic_mint"))?;
    ensure!(mint_state.decimals == 6, "unsupported_token_decimals");
    let source_record = record(&m, "trader_token")?;
    let source = if source_record.data_base64.is_none() {
        ensure!(
            key(&source_record.address)? == ctx.token_account(&trader, mint)
                && source_record.owner.is_none()
                && !source_record.executable,
            "ambiguous_trader_token_absence"
        );
        None
    } else {
        Some(token(
            source_record,
            ctx.token_account(&trader, mint),
            mint_key,
            trader,
        )?)
    };
    token(
        record(&m, "pool_token")?,
        ctx.pool(mint).0,
        mint_key,
        ctx.vault_state().0,
    )?;
    token(
        record(&m, "vault_platform_token")?,
        ctx.token_account(&vault.sl8_wallet, mint),
        mint_key,
        vault.sl8_wallet,
    )?;
    token(
        record(&m, "fee_token")?,
        ctx.token_account(&config.sl8_wallet, mint),
        mint_key,
        config.sl8_wallet,
    )?;
    let mut offers = Vec::new();
    let mut sizes = std::collections::BTreeSet::new();
    for n in 0..usize::from(rules.tier_count) {
        let size = rules.tier_size[n];
        let cost = rules.tier_cost[n];
        ensure!(
            size > 0 && cost > 0 && sizes.insert(size),
            "invalid_duplicate_tier_size"
        );
        let matching = registry
            .challenge_sizes
            .iter()
            .filter(|t| t.size == size)
            .collect::<Vec<_>>();
        ensure!(
            matching.len() == 1 && matching[0].cost == cost,
            "registry_ruleset_tier_price_mismatch"
        );
        let (fee, total) = amounts(cost, rules.fee_bps)?;
        offers.push(json!({"tier_index":n.to_string(),"account_size_micro_usd":size.to_string(),"tier_price_atoms":cost.to_string(),"purchase_fee_bps":rules.fee_bps.to_string(),"purchase_fee_atoms":fee.to_string(),"total_token_debit_atoms":total.to_string()}));
    }
    let candidate = offers[selected].clone();
    let selected_total = amounts(rules.tier_cost[selected], rules.fee_bps)?.1;
    let account_evidence=m.values().map(|a|->Result<Value>{
        let data_sha256=match &a.data_base64 {Some(raw)=>Some(hash(&bytes(raw)?)),None=>None};
        Ok(json!({"role":a.role,"address":a.address,"owner":a.owner,"data_sha256":data_sha256,"presence":if a.data_base64.is_some(){"present"}else{"absent"}}))
    }).collect::<Result<Vec<_>>>()?;

    Ok(
        json!({"format":"setl8-p30-snapshot-candidate-v1","schema_version":"1","evidence_purpose":req.evidence_purpose,"sdk_version":"0.1.0-dev.5","sdk_profile":p30_devnet::PROFILE_ID,"source_archive_sha256":"b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f","candidate_manifest_sha256":"012c1d9bc861d89b3898b3fc1597d2cfa3c6aae4f18b524fa906ed1fc7f70b0b","descriptor_sha256":"077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6","catalogue_price_basis":"supplied_decoded_account_snapshots","authoritative_quote":false,"serving_capability":"disabled","gates":["approved_rpc_independence_missing","fresh_genesis_and_program_images_unverified","fresh_snapshot_trust_unverified","purchase_observer_matcher_not_integrated","serving_activation_not_approved"],"provenance":provenance,"account_evidence":account_evidence,"wallet":trader.to_string(),"wallet_profile_state":if absence{"absent_at_supplied_snapshot"}else{"present_at_supplied_snapshot"},"next_challenge_id":next.to_string(),"active_count":active.to_string(),"expected_account_address":expected.to_string(),"mint_address":mint_key.to_string(),"mint_decimals":"6","offers":offers,"quote_candidate":candidate,"source_token_balance_atoms":source.as_ref().map(|s|s.amount.to_string()),"source_balance_covers_candidate":source.as_ref().is_some_and(|s|s.amount>=selected_total),"sol_costs":{"network_fee_lamports":null,"priority_fee_lamports":null,"account_rent_lamports":null},"reservation":false,"actual_charge":null,"verified_ownership":false}),
    )
}
/// Separate checked owned-record decoding. Caller still authenticates finalized origin/current evidence.
pub fn decode_owned_pair(
    descriptor: &Descriptor,
    wallet: &str,
    account: &AccountSnapshot,
    vault_record: &AccountSnapshot,
) -> Result<Value> {
    let ctx = Context::new(descriptor).map_err(|_| anyhow::anyhow!("p30_descriptor_mismatch"))?;
    let wallet = key(wallet)?;
    let (a, o, b) = data(account)?;
    let v = ctx
        .decode_trading_account(&a, &o, &b)
        .map_err(|_| anyhow::anyhow!("invalid_owned_record"))?;
    let (a, o, b) = data(vault_record)?;
    let t = ctx
        .decode_trader_state(&a, &o, &b)
        .map_err(|_| anyhow::anyhow!("invalid_vault_trader_record"))?;
    ensure!(
        v.trader == wallet
            && t.trader_wallet == wallet
            && v.challenge_id == t.challenge_id
            && v.size_s == t.account_size,
        "owned_pair_wallet_identity_mismatch"
    );
    Ok(
        json!({"account_address":account.address,"trader":wallet.to_string(),"challenge_id":v.challenge_id.to_string(),"tier_index":null,"account_size_micro_usd":v.size_s.to_string(),"phase":v.phase.to_string(),"status_code":v.status.to_string(),"ruleset_version":v.ruleset_version.to_string(),"verified_ownership":false,"basis":"supplied_unadmitted_account_pair","terminal_admission":false}),
    )
}
