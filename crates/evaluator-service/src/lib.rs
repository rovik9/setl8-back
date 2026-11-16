//! Thread-confined canonical runtime adapter. No replacement rules or clock policy.
use anyhow::{anyhow, bail, ensure, Result};
use ed25519_dalek::{Signature, VerifyingKey};
use evaluator::{BatchPolicy, Evaluator, IntentVerifier};
use serde_json::{json, Value};
use setl8_common::*;

pub struct WalletVerifier;
impl IntentVerifier for WalletVerifier {
    fn verify(&self, trader: &[u8; 32], message: &[u8], sig: &[u8; 64]) -> bool {
        VerifyingKey::from_bytes(trader).is_ok_and(|pk| {
            pk.verify_strict(message, &Signature::from_bytes(sig))
                .is_ok()
        })
    }
}

/// Gateway and runtime both verify the actual account trader over SDK signing bytes.
pub fn verify_intent(config: &AccountConfig, intent: &SignedIntent) -> Result<()> {
    let order = setl8_sdk::decode_order(&intent.order)?;
    ensure!(
        setl8_sdk::encode_order(&order)? == intent.order,
        "noncanonical order"
    );
    let message = setl8_sdk::signing_message(&config.params.account, intent.nonce, &intent.order)?;
    ensure!(
        WalletVerifier.verify(&config.params.trader, &message, &intent.signature),
        "invalid trader signature"
    );
    Ok(())
}

pub struct Runtime {
    ev: Evaluator,
}
impl Runtime {
    pub fn new(config: &AccountConfig) -> Result<Self> {
        ensure!(
            config.version == ENVELOPE_VERSION,
            "unsupported envelope version"
        );
        ensure!(
            config.runtime_fingerprint == RUNTIME_FINGERPRINT
                && config.sdk_fingerprint == SDK_FINGERPRINT,
            "source fingerprint mismatch"
        );
        VerifyingKey::from_bytes(&config.params.trader)
            .map_err(|_| anyhow!("invalid trader public key"))?;
        let p = &config.params;
        let r = &config.rules;
        let rules = evaluator::RulesCfg {
            ruleset_version: r.ruleset_version,
            leverage_x: r.leverage_x,
            holding_fee_e6: r.holding_fee_e6,
            commission_e6: r.commission_e6,
            markets: r
                .markets
                .iter()
                .map(|m| evaluator::MarketCfg {
                    id: m.id,
                    class: m.class,
                    source: m.source,
                    feed_id: m.feed_id,
                    max_age_secs: m.max_age_secs,
                    status: m.status,
                    qty_step: m.qty_step,
                    qty_min: m.qty_min,
                    max_notional_micro: m.max_notional_micro,
                    sessions: m.sessions.clone(),
                    half_spread_e6: m.half_spread_e6,
                })
                .collect(),
        };
        let acct = evaluator::AccountParams {
            account: p.account,
            trader: p.trader,
            challenge_id: p.challenge_id,
            size_micro: p.size_micro,
            phase: p.phase,
            tier_index: p.tier_index,
            opened_time: p.opened_time,
        };
        let ev = Evaluator::new(rules, acct, Box::new(WalletVerifier))
            .map_err(|e| anyhow!("canonical configuration: {e:?}"))?;
        Ok(Self { ev })
    }

    /// Errors require discarding this runtime and reconstructing the committed prefix.
    /// Refused inputs are normal durable results; internal faults are never acknowledged as progress.
    pub fn apply(&mut self, input: &Input) -> Result<ProcessingResult> {
        let archive_start = self.ev.archive_bytes().len();
        let intents_start = self.ev.intents_bytes().len();
        let refusals_start = self.ev.refusals().len();
        let mut journals = Vec::new();
        let outcome = match input {
            Input::ObservationBarrier { kind, evidence } => {
                bail!("unsupported canonical observation application: {kind}; {evidence}")
            }
            Input::Intent { intent } => {
                let s = evaluator::SignedIntent {
                    nonce: intent.nonce,
                    order: intent.order,
                    sig: intent.signature,
                };
                match self.ev.on_order(&s) {
                    Ok(()) => Outcome::EvaluatorAccepted,
                    Err(e) => Outcome::Refused {
                        reason: format!("{e:?}"),
                    },
                }
            }
            Input::Sample {
                market,
                ts_ns,
                value,
                recv_ns,
                digest,
            } => {
                match self
                    .ev
                    .on_sample(*market, *ts_ns, *value, *recv_ns, *digest)
                {
                    Ok(()) => Outcome::Applied,
                    Err(e) => Outcome::Refused {
                        reason: format!("{e:?}"),
                    },
                }
            }
            Input::Tick { now } => {
                self.ev.tick(*now);
                Outcome::Applied
            }
            Input::Drain { policy } => {
                ensure!(
                    policy.compute_budget_ix
                        && (2..=8).contains(&policy.max_events)
                        && policy.max_proofs <= 3
                        && policy.max_tx_bytes <= 1232
                        && policy.max_tx_bytes > 0
                        && (1..=1_400_000).contains(&policy.max_cu),
                    "invalid drain policy"
                );
                let p = BatchPolicy {
                    max_events: policy.max_events,
                    max_proofs: policy.max_proofs,
                    max_tx_bytes: policy.max_tx_bytes,
                    max_cu: policy.max_cu,
                    compute_budget_ix: policy.compute_budget_ix,
                    heartbeat: policy.heartbeat,
                    allow_lookup_table: policy.allow_lookup_table,
                };
                for b in self.ev.drain_batches(&p) {
                    journals.push(JournalWork {
                        kind: match b.kind {
                            evaluator::BatchKind::PostJournal => BatchKind::PostJournal,
                            evaluator::BatchKind::ReportFail(engine::FailReason::StaticFloor) => {
                                BatchKind::ReportFailStaticFloor
                            }
                            evaluator::BatchKind::ReportFail(engine::FailReason::PhaseQuick) => {
                                BatchKind::ReportFailPhaseQuick
                            }
                        },
                        encoded_hex: hex::encode(
                            b.batch
                                .to_bytes()
                                .map_err(|e| anyhow!("canonical batch encoding: {e:?}"))?,
                        ),
                        markets: b.markets,
                        cu_limit: b.cu_limit,
                        tx_format: match b.tx_format {
                            evaluator::TxFormat::Legacy => TxFormat::Legacy,
                            evaluator::TxFormat::V0Lookup => TxFormat::V0Lookup,
                        },
                        seq: b.account_after.seq,
                        journal_hash: hex::encode(b.account_after.journal_hash),
                        account_after: snapshot(&b.account_after),
                        samples_committed: b.samples_committed,
                        intents_committed_bytes: b.intents_committed_bytes,
                    });
                }
                Outcome::Applied
            }
            Input::Held { held, evidence } => {
                evidence_required(evidence)?;
                self.ev.set_held(*held);
                Outcome::Applied
            }
            Input::PassRequested {
                now,
                chain,
                replay,
                evidence,
            } => {
                evidence_required(evidence)?;
                let chain = evaluator::ChainView {
                    seq: chain.seq,
                    journal_hash: chain.journal_hash,
                    b: chain.b,
                    flat: chain.flat,
                    phase: chain.phase,
                };
                let replay = match replay {
                    ReplayVerdict::Skipped => evaluator::ReplayCheck::Skipped,
                    ReplayVerdict::Valid => evaluator::ReplayCheck::Valid,
                    ReplayVerdict::Mismatch => evaluator::ReplayCheck::Mismatch,
                };
                Outcome::PassDecision {
                    decision: format!("{:?}", self.ev.request_pass(*now, &chain, replay)),
                }
            }
            Input::PassResolved { evidence } => {
                evidence_required(evidence)?;
                self.ev.pass_resolved();
                Outcome::Applied
            }
            Input::PhaseStarted { phase, evidence } => {
                evidence_required(evidence)?;
                ensure!((1..=5).contains(phase), "phase outside canonical range");
                self.ev.phase_started(*phase);
                Outcome::Applied
            }
            Input::Ended { evidence } => {
                evidence_required(evidence)?;
                self.ev.end_externally();
                Outcome::Applied
            }
            Input::Gap {
                from_ns,
                to_ns,
                evidence,
                ..
            } => {
                evidence_required(evidence)?;
                ensure!(from_ns <= to_ns, "reversed gap");
                Outcome::Applied
            }
            Input::MarketConfigurationChanged { .. } => {
                bail!("upstream capability missing: no public historical market/feed update API")
            }
        };
        ensure!(
            self.ev.fault().is_none(),
            "canonical runtime fault: {:?}",
            self.ev.fault()
        );
        ensure!(
            self.ev.stats().unpostable == 0,
            "canonical runtime produced unpostable work"
        );
        // The upstream API stops reporting individual refusals at 256. Stop before
        // committing an unauditable outcome; replay and owner repair are required.
        ensure!(
            self.ev.stats().exec_refused as usize == self.ev.refusals().len(),
            "upstream refusal detail capacity exhausted"
        );
        let refusals = self.ev.refusals()[refusals_start..]
            .iter()
            .map(|r| Refusal {
                nonce: r.nonce,
                time: r.time,
                reason: format!("{:?}", r.reason),
            })
            .collect();
        Ok(ProcessingResult {
            outcome,
            view: self.view(),
            journals,
            refusals,
            archive_append_hex: hex::encode(&self.ev.archive_bytes()[archive_start..]),
            intents_append_hex: hex::encode(&self.ev.intents_bytes()[intents_start..]),
        })
    }
    pub fn view(&self) -> Value {
        let e = &self.ev;
        let s = e.state();
        json!({"balance_micro": s.b.to_string(), "size_micro": s.size_micro.to_string(),
            "q_tally": s.q_tally.to_string(), "lock_until": s.lock_until.to_string(), "flat": s.flat,
            "latch": s.latch, "tight_on": s.tight_on, "r": s.r.to_string(), "l_start": s.l_start.to_string(),
            "g_peak": s.g_peak.to_string(), "l_level": s.l_level.to_string(),
            "phase": e.phase(), "status": format!("{:?}", e.status()), "frozen": e.is_frozen(), "ended": e.is_ended(),
            "clock": e.clock().to_string(), "processed_through": e.processed_through().to_string(),
            "journal_seq": e.seq().to_string(), "journal_hash": hex::encode(e.head()),
            "trades_closed": e.trades_closed(), "queued_events": e.queued_events(),
            "positions": e.positions().iter().map(|(market, p)| json!({"market": market, "qty":p.p.qty.to_string(), "avg_entry_e12":p.p.avg_entry_e12.to_string(), "timer_start":p.p.timer_start.to_string(), "opened_at":p.p.opened_at.to_string(), "fee_day":p.p.fee_day.to_string(), "sl":p.sl.to_string(), "tp":p.tp.to_string()})).collect::<Vec<_>>(),
            "pending": e.pending().iter().map(|p| json!({"nonce": p.nonce, "order_hex": hex::encode(p.intent.to_bytes())})).collect::<Vec<_>>(),
            "samples": e.sample_count(), "archive_bytes": e.archive_bytes().len(), "intents_bytes": e.intents_bytes().len(),
            "archive_sha256": digest(e.archive_bytes()), "intents_sha256": digest(e.intents_bytes()),
            "exec_refused": e.stats().exec_refused})
    }
    pub fn archive(&self) -> &[u8] {
        self.ev.archive_bytes()
    }
    pub fn intents(&self) -> &[u8] {
        self.ev.intents_bytes()
    }
}
fn evidence_required(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty(),
        "missing trusted lifecycle/recording evidence"
    );
    Ok(())
}
fn snapshot(s: &evaluator::AccountSnapshot) -> Value {
    json!({"b":s.b.to_string(), "q_tally":s.q_tally.to_string(), "lock_until":s.lock_until.to_string(),
        "last_batch_time":s.last_batch_time.to_string(), "seq":s.seq.to_string(), "journal_hash":hex::encode(s.journal_hash),
        "trades_closed":s.trades_closed, "latch":s.latch, "flat":s.flat, "tight_on":s.tight_on,
        "r":s.r.to_string(), "g_peak":s.g_peak.to_string(), "l_level":s.l_level.to_string(), "failed":s.failed})
}
