//! SDK decoding plus exact transaction-signature verification. Logs alone grant no authority.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use setl8_common::{ChainView, Input, ReplayVerdict};
use setl8_sdk::{
    bindings_lev::{self, DecodedInstruction},
    DevelopmentConfig, LevEvent, Pubkey,
};
use solana_message::VersionedMessage;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Effect {
    Config {
        identity: String,
        wire_hex: String,
    },
    Origin {
        account: String,
        trader: String,
        challenge_id: String,
        size_s: String,
        tier: u8,
        phase: u8,
        ruleset: u16,
        opened_time: String,
    },
    AccountInput {
        account: String,
        input: Input,
    },
    BarrierAll {
        reason: String,
    },
    Audit {
        description: String,
    },
}
pub fn transaction_message(wire: &[u8]) -> Result<VersionedMessage> {
    ensure!(
        wire.len() <= 1232 && !wire.is_empty(),
        "invalid transaction packet size"
    );
    // At most 19 signatures fit a Solana packet: canonical shortvec is one byte.
    let count = usize::from(wire[0]);
    ensure!(
        (1..=19).contains(&count),
        "invalid/noncanonical signature count"
    );
    let offset = 1 + 64 * count;
    let message_bytes = wire.get(offset..).context("truncated transaction")?;
    let message: VersionedMessage = bincode::deserialize(message_bytes)?;
    ensure!(
        bincode::serialize(&message)? == message_bytes,
        "noncanonical/trailing message bytes"
    );
    message
        .sanitize()
        .map_err(|e| anyhow::anyhow!("message structure: {e:?}"))?;
    ensure!(
        usize::from(message.header().num_required_signatures) == count,
        "signature header mismatch"
    );
    for i in 0..count {
        let public = message
            .static_account_keys()
            .get(i)
            .context("signer key missing")?;
        let key = VerifyingKey::from_bytes(&public.to_bytes())?;
        let signature = Signature::from_slice(&wire[1 + i * 64..1 + (i + 1) * 64])?;
        key.verify_strict(message_bytes, &signature)?;
    }
    Ok(message)
}
pub fn decode_block(config: &DevelopmentConfig, body: &Value) -> Result<Vec<Effect>> {
    let mut effects = Vec::new();
    for transaction in body["transactions"]
        .as_array()
        .context("full transaction list required")?
    {
        // Failed transactions have no account/lifecycle effects, even if logs/CPI
        // metadata mention events. Their raw bytes still remain in the block archive.
        let meta = &transaction["meta"];
        ensure!(meta.get("err").is_some(), "transaction result missing");
        if !meta["err"].is_null() {
            continue;
        }
        let encoded = transaction["transaction"]
            .as_array()
            .context("base64 transaction pair required")?;
        ensure!(
            encoded.len() == 2 && encoded[1] == "base64",
            "transaction encoding mismatch"
        );
        let wire = STANDARD.decode(encoded[0].as_str().context("transaction base64")?)?;
        let message = transaction_message(&wire)?;
        let mut keys = message.static_account_keys().to_vec();
        let loaded_w = meta["loadedAddresses"]["writable"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let loaded_r = meta["loadedAddresses"]["readonly"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let (need_w, need_r) = match &message {
            VersionedMessage::Legacy(_) => (0, 0),
            VersionedMessage::V0(m) => (
                m.address_table_lookups
                    .iter()
                    .map(|t| t.writable_indexes.len())
                    .sum(),
                m.address_table_lookups
                    .iter()
                    .map(|t| t.readonly_indexes.len())
                    .sum(),
            ),
        };
        ensure!(
            loaded_w.len() == need_w && loaded_r.len() == need_r,
            "lookup metadata length mismatch"
        );
        for key in loaded_w.iter().chain(loaded_r.iter()) {
            keys.push(key.as_str().context("loaded key")?.parse()?);
        }
        let instructions = match &message {
            VersionedMessage::Legacy(m) => &m.instructions,
            VersionedMessage::V0(m) => &m.instructions,
        };
        for (outer_index, instruction) in instructions.iter().enumerate() {
            let program = keys
                .get(usize::from(instruction.program_id_index))
                .context("instruction program key")?;
            if program != config.lev_program_id() {
                let nested = meta["innerInstructions"].as_array().is_some_and(|groups| {
                    groups.iter().any(|g| {
                        g["index"].as_u64() == Some(outer_index as u64)
                            && g["instructions"].as_array().is_some_and(|instructions| {
                                instructions.iter().any(|i| {
                                    i["programIdIndex"]
                                        .as_u64()
                                        .and_then(|n| keys.get(n as usize))
                                        == Some(config.lev_program_id())
                                })
                            })
                    })
                });
                ensure!(!nested,"unsupported non-lev caller invokes lev; authenticated backfill adapter required");
                continue;
            }
            let before = effects.len();
            let decoded = bindings_lev::decode_instruction(config, program, &instruction.data)?;
            let effect = match &decoded {
                DecodedInstruction::CreateMarket(a) => Some(Effect::Config {
                    identity: format!("market:{}", a.args.market_id),
                    wire_hex: hex::encode(&instruction.data),
                }),
                DecodedInstruction::UpdateMarket(a) => Some(Effect::Config {
                    identity: format!("market:{}", a.args.market_id),
                    wire_hex: hex::encode(&instruction.data),
                }),
                DecodedInstruction::CreateRuleset(a) => Some(Effect::Config {
                    identity: format!("ruleset:{}", a.args.version),
                    wire_hex: hex::encode(&instruction.data),
                }),
                DecodedInstruction::InitConfig(_)
                | DecodedInstruction::SetEvaluator(_)
                | DecodedInstruction::SetLimits(_)
                | DecodedInstruction::SetPaused(_) => Some(Effect::Config {
                    identity: "sector".into(),
                    wire_hex: hex::encode(&instruction.data),
                }),
                _ => None,
            };
            if let Some(effect) = effect {
                effects.push(effect);
            }
            if matches!(
                decoded,
                DecodedInstruction::UpdateMarket(_)
                    | DecodedInstruction::CreateMarket(_)
                    | DecodedInstruction::SetPaused(_)
            ) {
                effects.push(Effect::BarrierAll{reason:"historical market/sector configuration application requires canonical runtime API".into()});
            }
            // A top-level lev instruction is the supported envelope. Other CPI
            // callers are retained in raw evidence, never inferred from log text.
            for group in meta["innerInstructions"]
                .as_array()
                .context("inner instruction metadata missing")?
            {
                if group["index"].as_u64() != Some(outer_index as u64) {
                    continue;
                }
                for ix in group["instructions"]
                    .as_array()
                    .context("inner instruction list")?
                {
                    let index = usize::try_from(
                        ix["programIdIndex"].as_u64().context("inner program id")?,
                    )?;
                    let emitter = keys
                        .get(index)
                        .context("inner program index outside message")?;
                    if emitter != config.lev_program_id() {
                        continue;
                    }
                    let data =
                        bs58::decode(ix["data"].as_str().context("inner data")?).into_vec()?;
                    if !data.starts_with(&setl8_sdk::generated::EVENT_CPI_TAG) {
                        bail!(
                            "unsupported nested lev call; retain and reconcile rather than ignore"
                        );
                    }
                    let accounts = ix["accounts"]
                        .as_array()
                        .context("event CPI accounts missing")?;
                    ensure!(accounts.len() == 1, "event CPI account shape mismatch");
                    let authority =
                        usize::try_from(accounts[0].as_u64().context("event authority index")?)?;
                    ensure!(
                        keys.get(authority) == Some(&setl8_sdk::derive_event_authority(config).0),
                        "event authority mismatch"
                    );
                    let event = setl8_sdk::decode_lev_event_cpi(config, emitter, &data)?;
                    if matches!(event, LevEvent::Opened(_)) {
                        ensure!(
                            matches!(
                                decoded,
                                DecodedInstruction::OpenAccount(_)
                                    | DecodedInstruction::ResetAccount(_)
                            ),
                            "Opened emitted outside origin instruction"
                        );
                    }
                    if let LevEvent::Opened(opened) = &event {
                        let trader_index = usize::from(
                            *instruction
                                .accounts
                                .first()
                                .context("origin trader account missing")?,
                        );
                        ensure!(
                            keys.get(trader_index) == Some(&opened.trader)
                                && message.is_signer(trader_index),
                            "origin trader/message signature mismatch"
                        );
                        if let DecodedInstruction::OpenAccount(a) = &decoded {
                            ensure!(
                                a.tier_index == opened.tier_index,
                                "Opened tier differs from signed instruction"
                            );
                        }
                    }
                    effects.push(event_effect(config, &event)?);
                }
            }
            if matches!(
                decoded,
                DecodedInstruction::OpenAccount(_) | DecodedInstruction::ResetAccount(_)
            ) {
                ensure!(
                    effects[before..]
                        .iter()
                        .any(|e| matches!(e, Effect::Origin { .. })),
                    "origin event metadata missing; do not advance incomplete history"
                );
            }
        }
    }
    Ok(effects)
}
fn event_effect(config: &DevelopmentConfig, event: &LevEvent) -> Result<Effect> {
    let evidence = format!("decoded-event-awaiting-finalized-projection:{event:?}");
    let input = |account: &Pubkey, input: Input| Effect::AccountInput {
        account: hex::encode(account.to_bytes()),
        input,
    };
    Ok(match event {
        LevEvent::Opened(e) => {
            ensure!(
                setl8_sdk::derive_trading_account(config, &e.trader, e.challenge_id).0 == e.account,
                "Opened account PDA mismatch"
            );
            ensure!(
                setl8_sdk::journal::genesis_hash(
                    &setl8_sdk::journal::NativeSha256,
                    &e.account.to_bytes()
                ) == e.genesis_hash,
                "Opened journal genesis mismatch"
            );
            Effect::Origin {
                account: hex::encode(e.account.to_bytes()),
                trader: hex::encode(e.trader.to_bytes()),
                challenge_id: e.challenge_id.to_string(),
                size_s: e.size_s.to_string(),
                tier: e.tier_index,
                phase: e.phase,
                ruleset: e.ruleset_version,
                opened_time: e.time.to_string(),
            }
        }
        LevEvent::AccountHeld(e) => input(
            &e.account,
            Input::Held {
                held: true,
                evidence,
            },
        ),
        LevEvent::HoldReleased(e) => input(
            &e.account,
            Input::Held {
                held: false,
                evidence,
            },
        ),
        LevEvent::PassRequested(e) => input(
            &e.account,
            Input::PassRequested {
                now: e.time,
                chain: ChainView {
                    seq: e.seq,
                    journal_hash: e.journal_hash,
                    b: e.b,
                    flat: true,
                    phase: e.phase,
                },
                replay: ReplayVerdict::Skipped,
                evidence,
            },
        ),
        LevEvent::PassCancelled(e) => input(&e.account, Input::PassResolved { evidence }),
        LevEvent::PassRejected(e) => input(&e.account, Input::PassResolved { evidence }),
        LevEvent::PassVetoed(e) => input(&e.account, Input::PassResolved { evidence }),
        LevEvent::PhaseAdvanced(e) => input(
            &e.account,
            Input::PhaseStarted {
                phase: e.to_phase,
                evidence,
            },
        ),
        LevEvent::PassFinalized(e) if e.to_phase == 0 => {
            input(&e.account, Input::Ended { evidence })
        }
        LevEvent::AccountAbandoned(e) => input(&e.account, Input::Ended { evidence }),
        LevEvent::AccountFailed(e) => input(&e.account, Input::Ended { evidence }),
        LevEvent::ViolationFail(e) => input(&e.account, Input::Ended { evidence }),
        _ => Effect::Audit {
            description: format!("{event:?}"),
        },
    })
}
