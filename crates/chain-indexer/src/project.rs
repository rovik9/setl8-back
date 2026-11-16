//! Finalized origins/configuration and unsupported-config barriers share the chain transaction.
//! Lifecycle effects remain immutable observations for explicit operator review.
use crate::{decode::Effect, Policy};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use setl8_common::{
    AccountConfig, AccountParams, Input, Market, Rules, ENVELOPE_VERSION, RUNTIME_FINGERPRINT,
    SDK_FINGERPRINT,
};
use setl8_sdk::bindings_lev::{self, DecodedInstruction, MarketParams};
use setl8_storage::Store;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

pub async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    policy: &Policy,
    slot: i64,
    index: i32,
    effect: &Effect,
) -> Result<()> {
    let reference = format!("chain:{}:{slot}:{index}", policy.network);
    match effect {
        Effect::Config { identity, wire_hex } => {
            if identity.starts_with("ruleset:") {
                let old:Option<String>=sqlx::query_scalar("SELECT wire_hex FROM chain_config_history WHERE network=$1 AND identity=$2 LIMIT 1").bind(&policy.network).bind(identity).fetch_optional(&mut **tx).await?;
                ensure!(
                    old.as_deref().is_none_or(|old| old == wire_hex),
                    "immutable ruleset changed"
                );
            }
            sqlx::query("INSERT INTO chain_config_history(network,identity,slot,event_index,wire_hex) VALUES($1,$2,$3,$4,$5)")
                .bind(&policy.network).bind(identity).bind(slot).bind(index).bind(wire_hex).execute(&mut **tx).await?;
        }
        Effect::Origin {
            account,
            trader,
            challenge_id,
            size_s,
            tier,
            phase,
            ruleset,
            opened_time,
        } => {
            let config = origin_config(
                tx,
                policy,
                account,
                trader,
                challenge_id,
                size_s,
                *tier,
                *phase,
                *ruleset,
                opened_time,
            )
            .await?;
            setl8_evaluator_service::Runtime::new(&config)?;
            Store::register_in(tx, &config).await?;
            sqlx::query("INSERT INTO chain_account_origins(network,account,slot,event_index,origin) VALUES($1,$2,$3,$4,$5)")
                .bind(&policy.network).bind(account).bind(slot).bind(index).bind(serde_json::to_value(&config)?).execute(&mut **tx).await?;
        }
        Effect::AccountInput { input, .. } => {
            // commit_block archives the decoded effect and finalized provenance
            // atomically with its cursor. chain_lifecycle_review exposes that
            // immutable history, including any earlier delivery receipt.
            // Finality authenticates an observation; it does not authorize an
            // evaluator lifecycle mutation. Keep application operator-only until
            // the reviewed combined runtime candidate/lifecycle contract arrives.
            ensure!(
                matches!(
                    input,
                    Input::Held { .. }
                        | Input::PassRequested { .. }
                        | Input::PassResolved { .. }
                        | Input::PhaseStarted { .. }
                        | Input::Ended { .. }
                ),
                "unsupported chain input type"
            );
        }
        Effect::BarrierAll { reason } => {
            let accounts: Vec<String> = sqlx::query_scalar(
                "SELECT account FROM chain_account_origins WHERE network=$1 ORDER BY account",
            )
            .bind(&policy.network)
            .fetch_all(&mut **tx)
            .await?;
            for account in accounts {
                deliver_barrier(tx, policy, slot, index, &account, reason, &reference).await?;
            }
        }
        Effect::Audit { .. } => {}
    }
    Ok(())
}
async fn deliver_barrier(
    tx: &mut Transaction<'_, Postgres>,
    policy: &Policy,
    slot: i64,
    index: i32,
    account: &str,
    reason: &str,
    key: &str,
) -> Result<()> {
    let input = Input::ObservationBarrier {
        kind: reason.into(),
        evidence: key.into(),
    };
    let receipt = Store::append_in(tx, account, key, &input).await?;
    sqlx::query("INSERT INTO chain_deliveries(network,slot,event_index,account,input_seq) VALUES($1,$2,$3,$4,$5)")
        .bind(&policy.network).bind(slot).bind(index).bind(account).bind(receipt.input_seq).execute(&mut **tx).await?;
    Ok(())
}
#[allow(clippy::too_many_arguments)]
async fn origin_config(
    tx: &mut Transaction<'_, Postgres>,
    policy: &Policy,
    account: &str,
    trader: &str,
    challenge_id: &str,
    size_s: &str,
    tier: u8,
    phase: u8,
    ruleset: u16,
    opened_time: &str,
) -> Result<AccountConfig> {
    let sdk = policy.sdk()?;
    let wire:String=sqlx::query_scalar("SELECT wire_hex FROM chain_config_history WHERE network=$1 AND identity=$2 ORDER BY version_id DESC LIMIT 1")
        .bind(&policy.network).bind(format!("ruleset:{ruleset}")).fetch_one(&mut **tx).await.context("historical ruleset missing; backfill required")?;
    let DecodedInstruction::CreateRuleset(rules) =
        bindings_lev::decode_instruction(&sdk, sdk.lev_program_id(), &hex::decode(wire)?)?
    else {
        anyhow::bail!("invalid ruleset evidence")
    };
    let r = rules.args;
    ensure!(
        tier < r.tier_count && r.tier_size[usize::from(tier)] == size_s.parse::<u64>()?,
        "Opened tier/size disagrees with its historical ruleset"
    );
    let all:Vec<String>=sqlx::query_scalar("SELECT wire_hex FROM chain_config_history WHERE network=$1 AND identity LIKE 'market:%' ORDER BY version_id").bind(&policy.network).fetch_all(&mut **tx).await?;
    let mut markets: BTreeMap<u16, (u8, MarketParams)> = BTreeMap::new();
    for wire in all {
        match bindings_lev::decode_instruction(&sdk, sdk.lev_program_id(), &hex::decode(wire)?)? {
            DecodedInstruction::CreateMarket(m) => {
                ensure!(!markets.contains_key(&m.args.market_id), "market recreated");
                markets.insert(m.args.market_id, (m.args.class, m.args.params));
            }
            DecodedInstruction::UpdateMarket(m) => {
                let current = markets
                    .get_mut(&m.args.market_id)
                    .context("market update before creation")?;
                current.1 = m.args.params;
            }
            _ => anyhow::bail!("unrecognized market configuration evidence"),
        }
    }
    ensure!(!markets.is_empty(), "origin market configuration missing");
    let launch: Value =
        serde_json::from_slice(include_bytes!("../../../vendor/lev/config/launch.json"))?;
    let mut runtime_markets = Vec::new();
    for (id, (class, m)) in markets {
        let known = launch["markets"]
            .as_array()
            .context("accepted launch catalog")?
            .iter()
            .find(|v| {
                v["market_id"].as_str() == Some(&id.to_string())
                    && v["params"]["feed_id"].as_str() == Some(&hex::encode(m.feed_id))
            })
            .context(
                "unknown feed/source mapping; canonical configuration reconciliation required",
            )?;
        let source: u8 = known["meta"]["source"]
            .as_str()
            .context("source")?
            .parse()?;
        ensure!(
            class < 8 && m.session_count <= 6,
            "invalid historical market shape"
        );
        runtime_markets.push(Market {
            id,
            class,
            source,
            feed_id: m.feed_id,
            max_age_secs: m.max_age_secs,
            status: m.status,
            qty_step: m.qty_step,
            qty_min: m.qty_min,
            max_notional_micro: m.max_notional_usd,
            sessions: m.sessions[..usize::from(m.session_count)]
                .iter()
                .map(|s| (s.start_min, s.end_min))
                .collect(),
            half_spread_e6: u32::from(
                *r.spread_e6
                    .get(usize::from(id))
                    .context("market spread index")?,
            ),
        });
    }
    Ok(AccountConfig {
        version: ENVELOPE_VERSION,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account: hex::decode(account)?
                .try_into()
                .map_err(|_| anyhow::anyhow!("account length"))?,
            trader: hex::decode(trader)?
                .try_into()
                .map_err(|_| anyhow::anyhow!("trader length"))?,
            challenge_id: challenge_id.parse()?,
            size_micro: size_s
                .parse::<i64>()?
                .checked_mul(1_000_000)
                .context("size scale overflow")?,
            phase,
            tier_index: tier,
            opened_time: opened_time.parse()?,
        },
        rules: Rules {
            ruleset_version: ruleset,
            leverage_x: r.leverage_x,
            holding_fee_e6: r.holding_fee_e6,
            commission_e6: r.commission_e6,
            markets: runtime_markets,
        },
    })
}
