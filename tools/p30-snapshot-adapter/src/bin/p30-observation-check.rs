//! Offline acquisition helper. Official loader reader and SDK PDA derivation only.
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use bincode::Options;
use p30_sdk::{
    p30_devnet::{self, Context, TestMint},
    Pubkey,
};
use serde::Deserialize;
use serde_json::{json, Value};
use setl8_p30_snapshot_adapter::AccountSnapshot;
use sha2::{Digest, Sha256};
use solana_loader_v3_interface::state::UpgradeableLoaderState as State;
use std::{collections::BTreeMap, io::Read};

const WALLET: &str = "7urBRSkXz6jAoz7j4QnVjgWWVLUxV6nzjZxNEWhxkLeF";
const LOADER: &str = "BPFLoaderUpgradeab1e11111111111111111111111";
const LIMIT: usize = 6 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    mode: String,
    wallet_profile: Option<AccountSnapshot>,
    accounts: Option<Vec<AccountSnapshot>>,
    context_slot: Option<String>,
}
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
fn plan(a: Option<&AccountSnapshot>) -> Result<Value> {
    let d = p30_devnet::reviewed_descriptor();
    let c = Context::new(&d)?;
    let wallet = key(WALLET)?;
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
    for (name, mint) in [("usdc", TestMint::Usdc), ("usdt", TestMint::Usdt)] {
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
        json!({"wallet":WALLET,"wallet_hex":wallet.to_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>(),"owned_account_hex":c.trading_account(&wallet,0).0.to_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>(),"next_challenge_id":counter.to_string(),"descriptor":d,"programs":programs,"bundles":bundles,"owned_records":[{"role":"owned_account","address":c.trading_account(&wallet,0).0.to_string()},{"role":"owned_vault_record","address":c.trader_state(&wallet,0).0.to_string()}]}),
    )
}
fn state(b: &[u8]) -> Result<State> {
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .with_limit(64)
        .deserialize(b)?)
}
fn programs(accounts: &[AccountSnapshot], context: u64) -> Result<Value> {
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
fn main() {
    let result = (|| -> Result<Value> {
        let mut b = Vec::new();
        std::io::stdin()
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut b)?;
        ensure!(b.len() <= LIMIT, "input_limit");
        let i: Input = serde_json::from_slice(&b)?;
        match i.mode.as_str() {
            "plan" => plan(i.wallet_profile.as_ref()),
            "owned" => {
                let a = i.accounts.context("owned_pair")?;
                ensure!(
                    a.len() == 2
                        && a[0].role == "owned_account"
                        && a[1].role == "owned_vault_record",
                    "owned_pair_roles"
                );
                let mut result = setl8_p30_snapshot_adapter::decode_owned_pair(
                    &p30_devnet::reviewed_descriptor(),
                    WALLET,
                    &a[0],
                    &a[1],
                )?;
                result["account_hex"] = json!(key(&a[0].address)?
                    .to_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>());
                result["wallet_hex"] = json!(key(WALLET)?
                    .to_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>());
                Ok(result)
            }
            "programs" => programs(
                i.accounts.as_deref().context("accounts")?,
                i.context_slot.context("context")?.parse()?,
            ),
            _ => anyhow::bail!("unsupported_mode"),
        }
    })();
    match result {
        Ok(v) => println!("{}", serde_json::to_string(&v).expect("json")),
        Err(e) => {
            eprintln!("observation_check_unavailable: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_loader_link_authority_slot_and_padding_are_checked() {
        let mut d = p30_devnet::reviewed_descriptor();
        let loader = key(LOADER).unwrap();
        let mut accounts = Vec::new();
        let image = b"\x7fELFsynthetic-image";
        for prefix in ["lev", "vault"] {
            d.insert(format!("{prefix}ImageSize"), image.len().to_string());
            d.insert(
                format!("{prefix}ImageSha256"),
                format!("{:x}", Sha256::digest(image)),
            );
            let program = key(&d[&format!("{prefix}ProgramId")]).unwrap();
            let pd = Pubkey::find_program_address(&[program.as_ref()], &loader).0;
            let root = bincode::serialize(&State::Program {
                programdata_address: pd,
            })
            .unwrap();
            let mut data = bincode::serialize(&State::ProgramData {
                slot: 10,
                upgrade_authority_address: Some(key(&d["upgradeAuthority"]).unwrap()),
            })
            .unwrap();
            data.extend_from_slice(image);
            data.extend_from_slice(&[0; 8]);
            for (role, address, executable, raw) in [
                (format!("{prefix}_program"), program, true, root),
                (format!("{prefix}_program_data"), pd, false, data),
            ] {
                accounts.push(AccountSnapshot {
                    role,
                    address: address.to_string(),
                    owner: Some(LOADER.into()),
                    data_base64: Some(STANDARD.encode(raw)),
                    executable,
                });
            }
        }
        assert!(programs_for(&accounts, 20, &d).is_ok());
        assert!(programs_for(&accounts, 9, &d).is_err());
        let mut wrong = d.clone();
        wrong.insert("upgradeAuthority".into(), Pubkey::new_unique().to_string());
        assert!(programs_for(&accounts, 20, &wrong).is_err());
        for index in [0, 1, 2, 3] {
            let mut bad = accounts.clone();
            bad[index].owner = Some(Pubkey::new_unique().to_string());
            assert!(programs_for(&bad, 20, &d).is_err());
            let mut bad = accounts.clone();
            bad[index].executable = !bad[index].executable;
            assert!(programs_for(&bad, 20, &d).is_err());
        }
        for position in [
            0,
            State::size_of_programdata_metadata(),
            State::size_of_programdata_metadata() + image.len(),
        ] {
            let mut bad = accounts.clone();
            let mut b = STANDARD
                .decode(bad[1].data_base64.as_ref().unwrap())
                .unwrap();
            b[position] ^= 1;
            bad[1].data_base64 = Some(STANDARD.encode(b));
            assert!(programs_for(&bad, 20, &d).is_err());
        }
        let mut bad = accounts.clone();
        let mut root = STANDARD
            .decode(bad[0].data_base64.as_ref().unwrap())
            .unwrap();
        root[4] ^= 1;
        bad[0].data_base64 = Some(STANDARD.encode(root));
        assert!(programs_for(&bad, 20, &d).is_err());
        // Production entry always uses immutable SDK descriptor, never the test's image tuple.
        assert!(programs(&accounts, 20).is_err());
    }
    #[test]
    fn official_loader_rejects_wrong_variant_and_trailing_bytes() {
        let p = State::Program {
            programdata_address: Pubkey::new_unique(),
        };
        let mut b = bincode::serialize(&p).unwrap();
        assert_eq!(state(&b).unwrap(), p);
        b.push(0);
        assert!(state(&b).is_err());
        assert!(state(&[255; 36]).is_err());
        assert!(programs(&[], 0).is_err());
    }
    #[test]
    fn fixed_public_wallet_plan_has_twenty_distinct_dependencies() {
        let p = plan(None).unwrap();
        let mut set = std::collections::BTreeSet::new();
        for name in ["usdc", "usdt"] {
            for a in p["bundles"][name].as_array().unwrap() {
                set.insert(a["address"].as_str().unwrap());
            }
        }
        for a in p["programs"].as_array().unwrap() {
            set.insert(a["address"].as_str().unwrap());
        }
        assert_eq!(set.len(), 20);
        assert_eq!(p["wallet"], WALLET);
    }
}
