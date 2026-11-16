//! Compile canonical batch metadata exactly once; the isolated signer owns policy and keys.
use anyhow::{ensure, Result};
use setl8_common::{digest, BatchKind, JournalWork, TxFormat};
use setl8_sdk::{
    transaction::{compile_evaluator_batch, LookupTableInput, UnsignedTransactionResult},
    *,
};

pub fn sdk_batch(work: &JournalWork) -> Result<EvaluatorBatchInput> {
    Ok(EvaluatorBatchInput {
        kind: match work.kind {
            BatchKind::PostJournal => JournalInstructionKind::PostJournal,
            BatchKind::ReportFailStaticFloor => {
                JournalInstructionKind::ReportFail(journal::FailReason::StaticFloor)
            }
            BatchKind::ReportFailPhaseQuick => {
                JournalInstructionKind::ReportFail(journal::FailReason::PhaseQuick)
            }
        },
        batch_bytes: hex::decode(&work.encoded_hex)?,
        markets: work.markets.clone(),
        cu_limit: work.cu_limit,
        tx_format: match work.tx_format {
            TxFormat::Legacy => JournalTransactionFormat::Legacy,
            TxFormat::V0Lookup => JournalTransactionFormat::V0Lookup,
        },
    })
}
pub fn compile(
    work: &JournalWork,
    config: &DevelopmentConfig,
    accounts: &JournalInstructionAccounts,
    blockhash: [u8; 32],
    priority_fee: Option<u64>,
    lookups: Vec<LookupTableInput>,
) -> Result<UnsignedTransactionResult> {
    let batch = sdk_batch(work)?;
    Ok(compile_evaluator_batch(
        config,
        accounts,
        &batch,
        blockhash,
        priority_fee,
        lookups,
    )?)
}
/// V1 service handoff, not signer authorization. The signer must independently
/// inspect this message, its live lease and its own lookup/chain observations.
#[derive(Clone, Debug)]
pub struct SignRequest {
    pub account: [u8; 32],
    pub work_id: i64,
    pub attempt_id: i64,
    pub lease_epoch: i64,
    pub holder: String,
    pub message: Vec<u8>,
    pub message_sha256: String,
    pub last_valid_block_height: u64,
}
impl SignRequest {
    pub fn validate_hash(&self) -> Result<()> {
        ensure!(
            digest(&self.message) == self.message_sha256,
            "signing message changed"
        );
        Ok(())
    }
}
