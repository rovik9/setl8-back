//! Pure current-vault read projection over authenticated public account bytes.
#[path = "../../p30-actions-adapter/src/programs.rs"]
mod programs;
pub const SOURCE: &str = "7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2";
pub const DESCRIPTOR: &str = "00d100163f8d246156d4419cae7ba972ae2b005828069aa359693a543c9a517e";
pub const PROFILE: &str = "p30-devnet-actions-2026-11-02-v1";
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use p30_sdk::{p30_devnet, Pubkey};
use serde_json::{json, Value};
use solana_program_pack::Pack;
use spl_token::state::{Account, AccountState, Mint};
use std::io::{Read, Write};

fn key(v: &Value) -> Result<Pubkey> {
    let s = v.as_str().context("public key")?;
    let k: Pubkey = s.parse()?;
    ensure!(k.to_string() == s, "canonical public key");
    Ok(k)
}
fn raw(record: &Value, address: &Pubkey, owner: &Pubkey, size: usize) -> Result<Vec<u8>> {
    ensure!(
        key(&record["address"])? == *address
            && key(&record["owner"])? == *owner
            && record["executable"] == false,
        "account identity"
    );
    let encoded = record["data_base64"].as_str().context("base64 bytes")?;
    ensure!(encoded.len() <= size.div_ceil(3) * 4, "account bound");
    let data = STANDARD.decode(encoded)?;
    ensure!(
        data.len() == size && STANDARD.encode(&data) == encoded,
        "account layout/encoding"
    );
    Ok(data)
}
fn project(input: &Value) -> Result<Value> {
    ensure!(
        input["format"] == "setl8-vault-status-reader-v1",
        "reader format"
    );
    let d = p30_devnet::reviewed_descriptor();
    let c = p30_devnet::Context::new(&d).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let r = &input["records"];
    let vault_address = c.vault_state().0;
    let vault_program = key(&json!(d["vaultProgramId"]))?;
    let lev = key(&json!(d["levProgramId"]))?;
    let data = raw(&r["vault"], &vault_address, &vault_program, 290)?;
    let v = c
        .decode_vault_state(&vault_address, &vault_program, &data)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    ensure!(
        v.cycle_processed_count <= v.cycle_eligible_count
            && v.cycle_started_at >= 0
            && ((v.cycle_id == 0 && v.cycle_started_at == 0 && !v.cycle_active)
                || (v.cycle_id > 0 && v.cycle_started_at > 0)),
        "cycle evidence consistency"
    );
    let cfg_data = raw(&r["config"], &c.config().0, &lev, 270)?;
    let cfg = c
        .decode_sector_config(&c.config().0, &lev, &cfg_data)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let reg = &r["registry"];
    let encoded = reg["data_base64"].as_str().context("registry bytes")?;
    ensure!(
        encoded.len() <= 1024 && reg["executable"] == false,
        "registry bound"
    );
    let reg_data = STANDARD.decode(encoded)?;
    ensure!(STANDARD.encode(&reg_data) == encoded, "registry encoding");
    let registry = c
        .decode_product_registry(&key(&reg["address"])?, &key(&reg["owner"])?, &reg_data)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut pools = Vec::new();
    for (symbol, mint_address, pool_address) in [
        ("USDC", v.usdc_mint, v.usdc_pool),
        ("USDT", v.usdt_mint, v.usdt_pool),
    ] {
        let lower = symbol.to_ascii_lowercase();
        let mint = Mint::unpack(&raw(
            &r[format!("{lower}_mint")],
            &mint_address,
            &spl_token::id(),
            Mint::LEN,
        )?)?;
        let pool = Account::unpack(&raw(
            &r[format!("{lower}_pool")],
            &pool_address,
            &spl_token::id(),
            Account::LEN,
        )?)?;
        ensure!(
            mint.is_initialized
                && mint.decimals == 6
                && pool.mint == mint_address
                && pool.owner == vault_address
                && pool.is_native.is_none(),
            "mint/pool binding"
        );
        pools.push(json!({"symbol":symbol,"mint":mint_address.to_string(),"address":pool_address.to_string(),
            "balance_atoms":pool.amount.to_string(),"decimals":"6","frozen":pool.state==AccountState::Frozen}));
    }
    let clock = raw(
        &r["clock"],
        &"SysvarC1ock11111111111111111111111111111111".parse()?,
        &"Sysvar1111111111111111111111111111111111111".parse()?,
        40,
    )?;
    let now = i64::from_le_bytes(clock[32..40].try_into()?);
    ensure!(
        now >= 0 && (v.cycle_started_at == 0 || v.cycle_started_at <= now),
        "chain Clock consistency"
    );
    let boundary = if v.cycle_started_at == 0 {
        None
    } else {
        Some(
            v.cycle_started_at
                .checked_add(432_000)
                .context("cycle boundary overflow")?
                .to_string(),
        )
    };
    let images = programs::verify(input["programs"].clone())?;
    Ok(json!({"pools":pools,
        "cycle":{"id":v.cycle_id.to_string(),"active":v.cycle_active,"started_at_unix_s":if v.cycle_started_at==0{None}else{Some(v.cycle_started_at.to_string())},
            "minimum_gap_s":"432000","next_cycle_eligible_at_unix_s":boundary,"next_payout_at_unix_s":null,
            "eligible_count":v.cycle_eligible_count.to_string(),"processed_count":v.cycle_processed_count.to_string(),
            "status":if v.cycle_id==0{"never_started"}else if v.cycle_active{"processing"}else{"closed"}},
        "observed_chain_unix_s":now.to_string(),
        "trading_config":{"paused":cfg.paused.to_string()},
        "product":{"active":registry.active,"pause_reason":registry.pause_reason.to_string()},
        "open_claims_count":v.open_claims_count.to_string(),"open_claims_total_atoms":v.open_claims_total.to_string(),
        "programs":images["programs"]}))
}
fn main() {
    let result = (|| -> Result<Vec<u8>> {
        let mut body = Vec::new();
        std::io::stdin().take(6_291_457).read_to_end(&mut body)?;
        ensure!(body.len() <= 6_291_456, "input limit");
        serde_json::to_vec(&project(&serde_json::from_slice(&body)?)?).map_err(Into::into)
    })();
    match result {
        Ok(body) => {
            let _ = std::io::stdout().write_all(&body);
        }
        Err(e) => {
            eprintln!("vault evidence rejected: {e:#}");
            std::process::exit(1);
        }
    }
}
