#![recursion_limit = "256"]
//! Pure bounded dev.6 reader/compiler. No network, wall clock, signing, custody or submit.
pub mod programs;
pub mod receipt;
use anyhow::{ensure, Context, Result};
use p30_sdk::{p30_actions as actions, p30_devnet as base, Pubkey};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const SOURCE: &str = "7ac5a6b5f65b45a85c5911e697058cadc362a5cf5ebe6989a988c2522bdde9b2";
pub const DESCRIPTOR: &str = "00d100163f8d246156d4419cae7ba972ae2b005828069aa359693a543c9a517e";
pub const PROFILE: &str = "p30-devnet-actions-2026-11-02-v1";
fn sdk<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|e| anyhow::anyhow!("reviewed SDK rejected evidence: {e:?}"))
}
fn key(s: &str) -> Result<Pubkey> {
    s.parse().map_err(|_| anyhow::anyhow!("invalid public key"))
}
fn bytes(s: &str, max: usize) -> Result<Vec<u8>> {
    ensure!(
        s.len() <= max * 2
            && s.len() % 2 == 0
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "bounded lowercase hex required"
    );
    Ok(hex::decode(s)?)
}
fn number(s: &str) -> Result<u64> {
    ensure!(
        !s.is_empty()
            && s.len() <= 20
            && (s == "0" || !s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit()),
        "canonical unsigned decimal"
    );
    Ok(s.parse()?)
}
fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub address: String,
    pub owner: String,
    pub data_hex: Option<String>,
    pub data_base64: Option<String>,
}
impl Record {
    fn raw(&self) -> Result<actions::AccountRecord> {
        Ok(actions::AccountRecord {
            address: key(&self.address)?,
            owner: key(&self.owner)?,
            data: match (&self.data_hex, &self.data_base64) {
                (Some(h), None) => bytes(h, 8192)?,
                (None, Some(b)) => {
                    use base64::{engine::general_purpose::STANDARD, Engine};
                    ensure!(b.len() <= 10924, "record base64 bound");
                    let data = STANDARD.decode(b)?;
                    ensure!(
                        data.len() <= 8192 && STANDARD.encode(&data) == *b,
                        "canonical record base64"
                    );
                    data
                }
                _ => anyhow::bail!("one exact record encoding required"),
            },
        })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Records {
    pub market: Record,
    pub clock: Option<Record>,
    pub config: Record,
    pub ruleset: Record,
    pub trading: Option<Record>,
    pub wallet: Option<Record>,
    pub trader_state: Option<Record>,
    pub registry: Option<Record>,
    pub vault: Option<Record>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub format: String,
    pub operation: String,
    pub trader: String,
    pub challenge_id: String,
    pub size_micro: String,
    pub records: Records,
    pub observed_slot: Option<String>,
    pub chain_time: Option<String>,
    pub batch_hex: Option<String>,
    pub markets: Option<Vec<u16>>,
    pub compute_units: Option<String>,
    pub blockhash_hex: Option<String>,
}
fn required<T>(v: &Option<T>) -> Result<&T> {
    v.as_ref().context("required snapshot field absent")
}
/// Authenticated finalized Clock may lag actual execution. Caller records a retry state,
/// refreshes within its reviewed budget, and preserves the original batch and timestamps.
pub fn finalized_clock_ready(meta: i64, chain: i64) -> bool {
    chain >= 0 && meta <= chain.saturating_add(2)
}
pub fn evaluate(r: &Request) -> Result<Value> {
    ensure!(
        r.format == "setl8-p30-actions-adapter-v1"
            && ["read_configuration", "read_origin", "compile_post_journal"]
                .contains(&r.operation.as_str()),
        "operation unavailable"
    );
    let trader = key(&r.trader)?;
    let challenge = number(&r.challenge_id)?;
    let size = number(&r.size_micro)?;
    let base = sdk(base::Context::new(&base::reviewed_descriptor()))?;
    let ctx = sdk(actions::Context::new(
        &actions::reviewed_descriptor(),
        &base::reviewed_descriptor(),
        trader,
        challenge,
        size,
    ))?;
    let raw_market = r.records.market.raw()?;
    let m = sdk(ctx.decode_btc_market(&raw_market))?;
    let raw_rules = r.records.ruleset.raw()?;
    let rules = sdk(base.decode_ruleset(&raw_rules.address, &raw_rules.owner, &raw_rules.data))?;
    let raw_config = r.records.config.raw()?;
    let cfg =
        sdk(base.decode_sector_config(&raw_config.address, &raw_config.owner, &raw_config.data))?;
    ensure!(
        m.status == 1
            && m.session_count == 1
            && m.sessions[0].start_min == 0
            && m.sessions[0].end_min == 10080
            && rules.version == 1
            && rules.fee_bps == 40
            && cfg.current_ruleset == 1
            && cfg.paused == 0
            && cfg.evaluator.to_string() == "9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7",
        "actual BTC/configuration barrier"
    );
    let tiers: Vec<_> = rules
        .tier_size
        .iter()
        .take(usize::from(rules.tier_count))
        .enumerate()
        .filter(|(_, s)| **s == size)
        .collect();
    ensure!(tiers.len() == 1, "size missing or ambiguous tier");
    let tier = tiers[0].0;
    let sessions: Vec<_> = m
        .sessions
        .iter()
        .take(usize::from(m.session_count))
        .map(|s| json!([s.start_min, s.end_min]))
        .collect();
    let market = json!({"id":m.market_id,"class":m.class,"source":2,"feed_id":hex::encode(m.feed_id),"max_age_secs":m.max_age_secs,"status":m.status,"qty_step":m.qty_step.to_string(),"qty_min":m.qty_min.to_string(),"max_notional_micro":m.max_notional_usd.to_string(),"sessions":sessions,"half_spread_e6":rules.spread_e6[0]});
    let rule_json = json!({"ruleset_version":rules.version,"leverage_x":rules.leverage_x,"holding_fee_e6":rules.holding_fee_e6,"commission_e6":rules.commission_e6,"markets":[market]});
    let config_bytes = serde_json::to_vec(
        &json!({"market":{"address":r.records.market.address,"owner":r.records.market.owner,"data_hex":hex::encode(&raw_market.data)},"ruleset":{"address":r.records.ruleset.address,"owner":r.records.ruleset.owner,"data_hex":hex::encode(&raw_rules.data)},"config":{"address":r.records.config.address,"owner":r.records.config.owner,"data_hex":hex::encode(&raw_config.data)}}),
    )?;
    let mut out = json!({"format":"setl8-p30-actions-adapter-result-v1","sdk_profile":PROFILE,"sdk_source_sha256":SOURCE,"descriptor_sha256":DESCRIPTOR,"configuration_sha256":sha(&config_bytes),"configuration_json_utf8_hex":hex::encode(&config_bytes),"account_address":ctx.account_address().to_string(),"trader":r.trader,"tier_index":tier.to_string(),"rules":rule_json,"paused":cfg.paused.to_string(),"configured_evaluator":cfg.evaluator.to_string(),"pass_delay_seconds":cfg.pass_delay_secs.to_string(),"evidence_authentication":"consumer_required","action_authority":"none"});
    out["addresses"] = json!({"trading":ctx.account_address().to_string(),"trading_bump":base.trading_account(&trader,challenge).1.to_string(),"wallet":base.wallet(&trader).0.to_string(),"wallet_bump":base.wallet(&trader).1.to_string(),"trader_state":base.trader_state(&trader,challenge).0.to_string(),"trader_state_bump":base.trader_state(&trader,challenge).1.to_string(),"config":base.config().0.to_string(),"ruleset":base.ruleset().0.to_string(),"registry":base.registry().0.to_string(),"vault":base.vault_state().0.to_string(),"market":r.records.market.address});
    let authenticated_clock = if let Some(clock) = &r.records.clock {
        let raw = clock.raw()?;
        ensure!(
            raw.address == solana_sdk_ids::sysvar::clock::id()
                && raw.owner == solana_sdk_ids::sysvar::id()
                && raw.data.len() == 40,
            "official Clock identity/layout"
        );
        let clock: solana_clock::Clock = bincode::deserialize(&raw.data)?;
        ensure!(clock.unix_timestamp >= 0, "negative finalized chain time");
        if let Some(slot) = &r.observed_slot {
            ensure!(
                clock.slot <= number(slot)?,
                "Clock ahead of supplied context slot"
            );
        }
        out["authenticated_clock"] = json!({"unix_s":clock.unix_timestamp.to_string(),"slot":clock.slot.to_string(),"data_sha256":sha(&raw.data)});
        Some(clock.unix_timestamp)
    } else {
        None
    };
    if r.operation == "read_configuration" {
        ensure!(
            r.batch_hex.is_none()
                && r.markets.is_none()
                && r.compute_units.is_none()
                && r.blockhash_hex.is_none(),
            "unexpected action fields"
        );
        return Ok(out);
    }
    let trading = required(&r.records.trading)?.raw()?;
    let a = sdk(base.decode_trading_account(&trading.address, &trading.owner, &trading.data))?;
    let wallet = required(&r.records.wallet)?.raw()?;
    let w = sdk(base.decode_wallet_profile(&wallet.address, &wallet.owner, &wallet.data))?;
    let ts = required(&r.records.trader_state)?.raw()?;
    let t = sdk(base.decode_trader_state(&ts.address, &ts.owner, &ts.data))?;
    ensure!(
        trading.address == ctx.account_address()
            && a.trader == trader
            && a.challenge_id == challenge
            && a.size_s == size
            && a.ruleset_version == rules.version
            && w.trader == trader
            && t.trader_wallet == trader
            && t.challenge_id == challenge
            && t.account_size == size,
        "actual origin tuple mismatch"
    );
    let chain = json!({"account":hex::encode(trading.address.to_bytes()),"trader":hex::encode(trader.to_bytes()),"challenge_id":challenge.to_string(),"phase":a.phase.to_string(),"seq":a.seq.to_string(),"journal_hash":hex::encode(a.journal_hash),"status":a.status.to_string(),"held":a.held.to_string(),"pass_pending":a.pass_pending.to_string(),"flat":a.flat==1,"balance_micro":a.b.to_string(),"opened_time":a.created_at.to_string(),"last_batch_time":a.last_batch_time.to_string(),"ruleset_version":a.ruleset_version.to_string()});
    out["chain"] = chain;
    out["account_snapshot"] = json!({"b":a.b.to_string(),"q_tally":a.q_tally.to_string(),"lock_until":a.lock_until.to_string(),"last_batch_time":a.last_batch_time.to_string(),"seq":a.seq.to_string(),"journal_hash":hex::encode(a.journal_hash),"trades_closed":a.trades_closed,"latch":a.latch==1,"flat":a.flat==1,"tight_on":a.tight_on==1,"r":a.r.to_string(),"g_peak":a.g_peak.to_string(),"l_level":a.l_level.to_string(),"failed":a.status==1});
    out["account_state_hex"] = json!(hex::encode(&trading.data));
    out["account_state_sha256"] = json!(sha(&trading.data));
    out["account_config"] = json!({"version":1,"runtime_fingerprint":"08833eea03f36538bf9fab33e5ab6bc8a2a0b486c972235072b87b7f109a5fe5","sdk_fingerprint":"4467253fc555a2f64822e15341f36297f4b32225078ac6891850b7f270daace1","params":{"account":hex::encode(trading.address.to_bytes()),"trader":hex::encode(trader.to_bytes()),"challenge_id":challenge.to_string(),"size_micro":size.to_string(),"phase":a.phase,"tier_index":tier,"opened_time":a.created_at.to_string()},"rules":rule_json});
    if r.operation == "read_origin" {
        ensure!(
            w.next_challenge_id == challenge.checked_add(1).context("challenge overflow")?,
            "fresh account wallet counter changed"
        );
        ensure!(
            r.batch_hex.is_none()
                && r.markets.is_none()
                && r.compute_units.is_none()
                && r.blockhash_hex.is_none(),
            "unexpected action fields"
        );
        return Ok(out);
    }
    let raw = bytes(required(&r.batch_hex)?, 8192)?;
    let batch = sdk(p30_sdk::journal::JournalBatch::decode(&raw))?;
    ensure!(
        (1..=8).contains(&batch.events.len()) && batch.proofs.len() <= 3,
        "canonical batch bounds"
    );
    let meta = batch
        .events
        .iter()
        .find_map(|e| {
            if let p30_sdk::journal::JournalEvent::Meta { time, .. } = e {
                Some(*time)
            } else {
                None
            }
        })
        .context("canonical Meta absent")?;
    let chain_time = i64::try_from(number(required(&r.chain_time)?)?)?;
    ensure!(
        authenticated_clock == Some(chain_time),
        "publication requires exact authenticated Clock, not host time"
    );
    if !finalized_clock_ready(meta, chain_time) {
        out["state"] = json!("waiting_for_finalized_clock");
        out["meta_time"] = json!(meta.to_string());
        out["chain_time"] = json!(chain_time.to_string());
        return Ok(out);
    }
    let snapshots = actions::Snapshots {
        observed_slot: number(required(&r.observed_slot)?)?,
        chain_time,
        trading,
        wallet,
        config: raw_config,
        ruleset: raw_rules,
        registry: required(&r.records.registry)?.raw()?,
        vault: required(&r.records.vault)?.raw()?,
        trader_state: ts,
    };
    let request = actions::ActionRequest {
        kind: actions::ActionKind::PostJournal,
        batch_bytes: raw.clone(),
        markets: required(&r.markets)?.clone(),
        reason: 0,
        claims: vec![],
    };
    ensure!(request.markets == vec![0], "bounded BTC publisher only");
    let cu = u32::try_from(number(required(&r.compute_units)?)?)?;
    let blockhash: [u8; 32] = bytes(required(&r.blockhash_hex)?, 32)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("blockhash dimensions"))?;
    let plan = sdk(ctx.prepare(&request, cfg.evaluator, &snapshots, cu))?;
    sdk(ctx.validate_instruction(&request, cfg.evaluator, &snapshots, cu, &plan.instruction))?;
    let tx = ctx.compile(&request, cfg.evaluator, &snapshots, cu, blockhash, None)?;
    ensure!(
        tx.transaction_size <= 1232 && tx.required_signers == vec![cfg.evaluator],
        "packet/signer bounds"
    );
    out["state"] = json!("compiled_unsigned");
    out["message_hex"] = json!(hex::encode(&tx.serialized_message));
    out["message_sha256"] = json!(sha(&tx.serialized_message));
    out["unsigned_transaction_hex"] = json!(hex::encode(tx.unsigned_transaction));
    out["packet_bytes"] = json!(tx.transaction_size.to_string());
    out["compute_units"] = json!(cu.to_string());
    out["canonical_batch_sha256"] = json!(sha(&raw));
    out["required_signer"] = json!(cfg.evaluator.to_string());
    out["instruction"] = json!({"program":plan.instruction.program_id.to_string(),"data_hex":hex::encode(plan.instruction.data),"accounts":plan.instruction.accounts.iter().map(|m|json!({"address":m.pubkey.to_string(),"signer":m.is_signer,"writable":m.is_writable})).collect::<Vec<_>>()});
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn committed_journal_publication_has_separate_clock_gate() {
        assert!(!finalized_clock_ready(100, 97));
        assert!(finalized_clock_ready(100, 98));
        assert!(finalized_clock_ready(100, 120));
        assert!(!finalized_clock_ready(100, -1)); /* no source GO timestamp is consulted here: its processing gate already committed */
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginReceiptRequest {
    format: String,
    operation: String,
    receipt: receipt::ReceiptRequest,
}
pub fn verify_origin_receipt(v: Value) -> Result<Value> {
    let mut request: OriginReceiptRequest = serde_json::from_value(v)?;
    ensure!(
        request.format == "setl8-p30-actions-adapter-v1"
            && request.operation == "verify_purchase_origin",
        "origin receipt envelope"
    );
    let d = base::reviewed_descriptor();
    if request.receipt.expected.mint == d["usdcMint"] {
        request.receipt.expected.mint = "usdc".into();
    } else if request.receipt.expected.mint == d["usdtMint"] {
        request.receipt.expected.mint = "usdt".into();
    }
    let result = receipt::observe(&request.receipt)?;
    Ok(
        json!({"format":"setl8-p30-actions-adapter-result-v1","sdk_source_sha256":SOURCE,"descriptor_sha256":DESCRIPTOR,"sdk_profile":PROFILE,"action_authority":"none","receipt_observation":result}),
    )
}
