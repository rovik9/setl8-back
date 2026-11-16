use crate::AccountSnapshot;
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use bincode::Options;
use p30_sdk::{
    p30_devnet::{self, Context, TestMint},
    Pubkey,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_loader_v3_interface::state::UpgradeableLoaderState as State;
use std::collections::BTreeMap;

const LOADER: &str = "BPFLoaderUpgradeab1e11111111111111111111111";
fn key(s: &str) -> Result<Pubkey> {
    let k: Pubkey = s.parse().map_err(|_| anyhow::anyhow!("pubkey"))?;
    ensure!(k.to_string() == s, "pubkey_canonical");
    Ok(k)
}
fn unpack(a: &AccountSnapshot, address: Pubkey, executable: bool) -> Result<Vec<u8>> {
    ensure!(
        a.address == address.to_string() && a.executable == executable,
        "account_identity"
    );
    let s = a.data_base64.as_deref().context("absent_account")?;
    ensure!(s.len() <= 4 * 1024 * 1024, "data_limit");
    let b = STANDARD.decode(s)?;
    ensure!(STANDARD.encode(&b) == s, "base64_canonical");
    Ok(b)
}
pub fn plan(wallet_text: &str, a: Option<&AccountSnapshot>) -> Result<Value> {
    let d = p30_devnet::reviewed_descriptor();
    let c = Context::new(&d)?;
    let wallet = key(wallet_text)?;
    let counter = if let Some(a) = a {
        ensure!(
            a.role == "wallet_profile" && a.address == c.wallet(&wallet).0.to_string(),
            "profile_identity"
        );
        if a.owner.is_none() && a.data_base64.is_none() {
            ensure!(!a.executable, "absence_shape");
            0
        } else {
            let b = unpack(a, c.wallet(&wallet).0, false)?;
            let v = c.decode_wallet_profile(
                &c.wallet(&wallet).0,
                &key(a.owner.as_deref().context("owner")?)?,
                &b,
            )?;
            ensure!(v.trader == wallet, "foreign_wallet");
            v.next_challenge_id
        }
    } else {
        0
    };
    ensure!(counter < u64::MAX, "counter_overflow");
    let loader = key(LOADER)?;
    let mut programs = Vec::new();
    for prefix in ["lev", "vault"] {
        let program = key(&d[&format!("{prefix}ProgramId")])?;
        let pd = Pubkey::find_program_address(&[program.as_ref()], &loader).0;
        programs.push(json!({"role":format!("{prefix}_program"),"address":program.to_string()}));
        programs.push(json!({"role":format!("{prefix}_program_data"),"address":pd.to_string()}));
    }
    let mut bundles = BTreeMap::new();
    for (name, mint) in [("usdc", TestMint::Usdc)] {
        let roles = [
            ("sector_config", c.config().0),
            ("ruleset", c.ruleset().0),
            ("registry", c.registry().0),
            ("vault_state", c.vault_state().0),
            ("wallet_profile", c.wallet(&wallet).0),
            ("mint", c.mint(mint)),
            ("trader_token", c.token_account(&wallet, mint)),
            ("pool_token", c.pool(mint).0),
            (
                "vault_platform_token",
                c.token_account(&key(&d["vaultSl8Wallet"])?, mint),
            ),
            ("fee_token", c.token_account(&key(&d["feeWallet"])?, mint)),
            ("next_account", c.trading_account(&wallet, counter).0),
            ("next_vault_record", c.trader_state(&wallet, counter).0),
            ("payer", wallet),
        ];
        bundles.insert(
            name,
            roles
                .iter()
                .map(|(role, k)| json!({"role":role,"address":k.to_string()}))
                .collect::<Vec<_>>(),
        );
    }
    Ok(
        json!({"wallet":wallet_text,"wallet_hex":wallet.to_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>(),"owned_account_hex":c.trading_account(&wallet,0).0.to_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>(),"next_challenge_id":counter.to_string(),"descriptor":d,"programs":programs,"bundles":bundles,"owned_records":[{"role":"owned_account","address":c.trading_account(&wallet,0).0.to_string()},{"role":"owned_vault_record","address":c.trader_state(&wallet,0).0.to_string()}]}),
    )
}
fn state(b: &[u8]) -> Result<State> {
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .with_limit(64)
        .deserialize(b)?)
}
pub fn programs(accounts: &[AccountSnapshot], context: u64) -> Result<Value> {
    programs_for(accounts, context, &p30_devnet::reviewed_descriptor())
}
fn programs_for(
    accounts: &[AccountSnapshot],
    context: u64,
    d: &p30_devnet::Descriptor,
) -> Result<Value> {
    ensure!(accounts.len() == 4, "program_count");
    let mut map = BTreeMap::new();
    for a in accounts {
        ensure!(
            map.insert(a.role.as_str(), a).is_none(),
            "duplicate_program"
        );
    }
    let loader = key(LOADER)?;
    let mut out = Vec::new();
    for prefix in ["lev", "vault"] {
        let program = key(&d[&format!("{prefix}ProgramId")])?;
        let pd = Pubkey::find_program_address(&[program.as_ref()], &loader).0;
        let a = map
            .get(format!("{prefix}_program").as_str())
            .context("program")?;
        let b = map
            .get(format!("{prefix}_program_data").as_str())
            .context("programdata")?;
        ensure!(
            a.owner.as_deref() == Some(LOADER) && b.owner.as_deref() == Some(LOADER),
            "loader_owner"
        );
        let root = unpack(a, program, true)?;
        let data = unpack(b, pd, false)?;
        ensure!(root.len() == State::size_of_program(), "program_size");
        ensure!(
            state(&root)?
                == State::Program {
                    programdata_address: pd
                },
            "programdata_link"
        );
        let n = State::size_of_programdata_metadata();
        ensure!(data.len() >= n, "programdata_length");
        let (slot, authority) = match state(&data[..n])? {
            State::ProgramData {
                slot,
                upgrade_authority_address,
            } => (slot, upgrade_authority_address),
            _ => anyhow::bail!("programdata_variant"),
        };
        ensure!(
            slot <= context && authority == Some(key(&d["upgradeAuthority"])?),
            "upgrade_tuple"
        );
        let size: usize = d[&format!("{prefix}ImageSize")].parse()?;
        ensure!(
            size <= 2 * 1024 * 1024 && data.len() >= n + size,
            "image_size"
        );
        let image = &data[n..n + size];
        let image_hash = format!("{:x}", Sha256::digest(image));
        ensure!(
            image.starts_with(b"\x7fELF")
                && image_hash == d[&format!("{prefix}ImageSha256")]
                && data[n + size..].iter().all(|b| *b == 0),
            "image_mismatch_or_nonzero_padding"
        );
        out.push(json!({"program":program.to_string(),"program_data":pd.to_string(),"loader":LOADER,"upgrade_slot":slot.to_string(),"upgrade_authority":authority.map(|k|k.to_string()),"image_sha256":image_hash,"image_size":size.to_string(),"allocated_data_size":data.len().to_string(),"zero_padding_size":(data.len()-n-size).to_string(),"program_data_sha256":format!("{:x}",Sha256::digest(&data))}));
    }
    Ok(json!({"programs":out,"admission":false}))
}
