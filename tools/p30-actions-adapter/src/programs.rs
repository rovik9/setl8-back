//! Official loader and immutable SDK descriptor authentication, adapted from accepted backend observer.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use bincode::Options;
use p30_sdk::{p30_devnet, Pubkey};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_loader_v3_interface::state::UpgradeableLoaderState as State;
use std::collections::BTreeMap;
const LOADER: &str = "BPFLoaderUpgradeab1e11111111111111111111111";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountSnapshot {
    role: String,
    address: String,
    owner: Option<String>,
    data_base64: Option<String>,
    executable: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramRequest {
    format: String,
    operation: String,
    accounts: Vec<AccountSnapshot>,
    context_slot: String,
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

pub fn verify(value: Value) -> Result<Value> {
    let r: ProgramRequest = serde_json::from_value(value)?;
    ensure!(
        r.format == "setl8-p30-actions-adapter-v1" && r.operation == "verify_programs",
        "program verification envelope"
    );
    ensure!(
        !r.context_slot.is_empty()
            && r.context_slot.len() <= 20
            && r.context_slot.bytes().all(|b| b.is_ascii_digit()),
        "exact slot"
    );
    let mut out = programs(&r.accounts, r.context_slot.parse()?)?;
    out["format"] = json!("setl8-p30-actions-adapter-result-v1");
    out["sdk_source_sha256"] = json!(super::SOURCE);
    out["descriptor_sha256"] = json!(super::DESCRIPTOR);
    out["sdk_profile"] = json!(super::PROFILE);
    out["action_authority"] = json!("none");
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_or_foreign_programs_fail_closed() {
        assert!(verify(json!({"format":"setl8-p30-actions-adapter-v1","operation":"verify_programs","accounts":[],"context_slot":"1"})).is_err());
    }
}
