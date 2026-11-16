//! Typed bridge from privately captured fixed-operator evidence to genuine genesis.
//! No HTTP/serde constructor for authenticated capture objects or raw account enrollment.
use super::*;
use anyhow::{ensure, Context, Result};
use rpc::Captured;

pub(super) struct OperatorOrigin {
    pub genesis: Captured,
    pub programs: Captured,
    pub state: Captured,
    pub transaction: Captured,
    pub status: Captured,
    /// Role/address list is the exact server-derived SDK/run plan, never browser input.
    pub state_roles: Vec<String>,
    pub program_roles: Vec<String>,
}
pub(super) fn records(capture: &Captured, roles: &[String]) -> Result<Value> {
    ensure!(
        capture.method == "getMultipleAccounts"
            && capture.params[1]["commitment"] == "finalized"
            && capture.params[1]["encoding"] == "base64",
        "finalized account capture required"
    );
    let response = capture.response()?;
    let values = response["value"].as_array().context("account values")?;
    let keys = capture.params[0].as_array().context("account keys")?;
    ensure!(
        values.len() == keys.len() && values.len() == roles.len() && values.len() <= 20,
        "account response/role bounds"
    );
    let mut out = serde_json::Map::new();
    for ((role, address), account) in roles.iter().zip(keys).zip(values) {
        ensure!(!account.is_null(), "genuine account absent");
        ensure!(out.insert(role.clone(),json!({"address":address,"owner":account["owner"],"executable":account["executable"],"data_base64":account["data"][0]})).is_none(),"duplicate role");
        ensure!(account["data"][1] == "base64", "account encoding");
    }
    Ok(Value::Object(out))
}
fn same_operator(source: &OperatorOrigin, expected: &str) -> Result<()> {
    for c in [
        &source.genesis,
        &source.programs,
        &source.state,
        &source.transaction,
        &source.status,
    ] {
        ensure!(c.operator == expected, "operator capture mix");
    }
    Ok(())
}
/// Program/receipt authentication does not imply freshness. All captures originate in
/// the guarded one-use read driver, then receipt and current genesis are checked separately.
pub(super) async fn verify(
    store: &Store,
    run: &Value,
    signature: &str,
    sources: [OperatorOrigin; 2],
) -> Result<(VerifiedOrigin, Value)> {
    dev3000::guard(store).await?;
    let n = store.host_time_ns().await?;
    let trader = run["trader"].as_str().context("armed trader")?;
    let challenge = run["challenge_id"].as_str().context("armed challenge")?;
    let size = run["size_micro"].as_str().context("armed size")?;
    let expected_account = run["account_address"].as_str().context("armed PDA")?;
    let tier = run["tier_index"].as_str().context("armed tier")?;
    let mint = run["mint"].as_str().context("armed mint")?;
    let mut program_outputs = Vec::new();
    let mut raw_states = Vec::new();
    let mut states = Vec::new();
    let mut receipt_sources = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let operator = if index == 0 {
            "solana_public_devnet"
        } else {
            "onfinality_public_devnet"
        };
        same_operator(source, operator)?;
        for capture in [
            &source.genesis,
            &source.programs,
            &source.state,
            &source.transaction,
            &source.status,
        ] {
            ensure!(
                capture.received_ns <= n && n - capture.received_ns <= 60_000_000_000,
                "stale/future origin capture"
            );
        }
        ensure!(
            source.genesis.method == "getGenesisHash"
                && source.genesis.params == json!([])
                && source.genesis.response()? == "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG",
            "devnet genesis mismatch"
        );
        ensure!(
            source.transaction.method == "getTransaction"
                && source.transaction.params[0] == signature
                && source.transaction.params[1]["commitment"] == "finalized"
                && source.transaction.params[1]["encoding"] == "base64",
            "purchase signature/receipt scope mismatch"
        );
        ensure!(
            source.status.method == "getSignatureStatuses"
                && source.status.params[0] == json!([signature])
                && source.status.params[1]["searchTransactionHistory"] == true,
            "purchase status scope mismatch"
        );
        let program_map = records(&source.programs, &source.program_roles)?;
        let accounts: Vec<Value> = source
            .program_roles
            .iter()
            .map(|r| {
                let mut v = program_map[r].clone();
                v["role"] = json!(r);
                v
            })
            .collect();
        let slot = source.programs.response()?["context"]["slot"]
            .as_u64()
            .context("program slot")?
            .to_string();
        let programs=adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"verify_programs","accounts":accounts,"context_slot":slot})).await?;
        let mut state = records(&source.state, &source.state_roles)?;
        for (_, v) in state.as_object_mut().context("state")? {
            ensure!(
                v["executable"] == false,
                "executable account in state snapshot"
            );
            v.as_object_mut().context("record")?.remove("executable");
        }
        raw_states.push(state.clone());
        state.as_object_mut().context("state")?.remove("clock");
        state.as_object_mut().context("state")?.remove("evaluator");
        receipt_sources.push(json!({"label":operator,"genesis_hash":"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG","transaction":source.transaction.response()?,"signature_status":source.status.response()?,"program_observation":{"programs":programs["programs"],"admission":false},"program_context_slot":slot,"raw_transaction_sha256":digest(&source.transaction.bytes),"raw_status_sha256":digest(&source.status.bytes),"raw_program_capture_sha256":digest(&source.programs.bytes)}));
        program_outputs.extend(evidence::images(&programs, &source.programs)?);
        states.push(state);
    }
    ensure!(
        states[0] == states[1],
        "two-operator account/config bytes disagree"
    );
    let receipt=adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"verify_purchase_origin","receipt":{"schema_version":"1","evidence_purpose":"chain_observation","expected":{"signature":signature,"wallet":trader,"challenge_id":challenge,"tier_index":tier,"mint":mint,"size_s":size},"sources":receipt_sources}})).await?;
    let mut decodes = Vec::new();
    for (state, source) in raw_states.iter().zip(&sources) {
        decodes.push(adapter::invoke(&json!({"format":"setl8-p30-actions-adapter-v1","operation":"read_origin","trader":trader,"challenge_id":challenge,"size_micro":size,"records":state,"observed_slot":source.state.response()?["context"]["slot"].as_u64().context("state slot")?.to_string()})).await?);
    }
    ensure!(
        decodes[0]["chain"] == decodes[1]["chain"]
            && decodes[0]["configuration_sha256"] == decodes[1]["configuration_sha256"],
        "origin decoded state disagreement"
    );
    let decoded = &decodes[0];
    let observed = &receipt["receipt_observation"];
    let transaction_slot = observed["transaction_slot"]
        .as_str()
        .context("purchase slot")?
        .parse::<u64>()?;
    for source in &sources {
        ensure!(
            source.state.response()?["context"]["slot"]
                .as_u64()
                .is_some_and(|s| s >= transaction_slot),
            "current state predates finalized purchase"
        );
    }

    ensure!(
        observed["token_mint"] == mint
            && observed["account"] == expected_account
            && decoded["account_address"] == expected_account
            && observed["wallet"] == trader
            && observed["challenge_id"] == challenge
            && observed["account_size_micro_usd"] == size
            && observed["tier_index"] == tier,
        "armed purchase/current origin mismatch"
    );
    let config: AccountConfig = serde_json::from_value(decoded["account_config"].clone())?;
    policy::check_genesis(&config, &decoded["chain"])?;
    ensure!(
        observed["journal_genesis_hash_hex"] == decoded["chain"]["journal_hash"]
            && observed["opened_time_unix_s"] == decoded["chain"]["opened_time"],
        "purchase genesis/current genesis mismatch"
    );
    let snapshot = evidence::snapshot(
        [&raw_states[0], &raw_states[1]],
        [&sources[0].state, &sources[1].state],
        [&decodes[0], &decodes[1]],
    )?;
    let receipt_refs=sources.iter().map(|s|Ok(json!({"genesis":s.genesis.reference()?,"transaction":s.transaction.reference()?,"status":s.status.reference()?}))).collect::<Result<Vec<Value>>>()?;
    let proof = json!({"format":"setl8-devnet-genuine-origin-evidence-v1","run_id":run["run_id"],"sdk_profile":adapter::PROFILE,"sdk_artifact_sha256":adapter::SOURCE,"approved_npm_artifact_sha256":"ac7067ccd66c3462456c7daaf6e357c81ef086dec9ad761fd6a564d00bec62db","descriptor_sha256":adapter::DESCRIPTOR,"review_sha256":adapter::REVIEW,
        "account":hex::encode(config.params.account),"account_address":expected_account,"trader":trader,"challenge_id":challenge,"tier_index":tier,"size_micro":size,
        "purchase":{"signature_base58":signature,"signature_hex":hex::encode(bs58::decode(signature).into_vec()?),"slot":observed["transaction_slot"],"outer_instruction_index":observed["open_instruction_index"],"packet_hex":observed["wire_transaction_hex"],"packet_sha256":observed["wire_transaction_sha256"],"message_sha256":observed["message_sha256"],"mint":mint,"token_decimals":"6","account_debit_atoms":observed["reported_token_debit_atoms"],"fee_atoms":observed["reported_fee_atoms"],"sources":receipt_refs},
        "program_images":program_outputs,"genesis_snapshot":snapshot,"account_config_json_utf8_hex":hex::encode(serde_json::to_vec(&config)?),"account_config_sha256":digest(&serde_json::to_vec(&config)?),"configuration_json_utf8_hex":decoded["configuration_json_utf8_hex"],"configuration_sha256":decoded["configuration_sha256"],"genesis_head":decoded["chain"]["journal_hash"],"genesis_seq":"0","phase":"1","created_unix_s":decoded["chain"]["opened_time"]});
    let bytes = serde_json::to_vec(&proof)?;
    let proof_sha = digest(&bytes);
    let slot = observed["transaction_slot"]
        .as_str()
        .context("origin slot")?;
    Ok((
        VerifiedOrigin {
            job_id: run["_job_id"].as_str().context("origin job")?.to_string(),
            proof_bytes: bytes,
            config,
            chain: decoded["chain"].clone(),
            address: expected_account.to_string(),
            proof_sha: proof_sha.clone(),
            config_sha: decoded["configuration_sha256"]
                .as_str()
                .context("configuration digest")?
                .to_string(),
            evidence_ref: proof_sha,
            receipt: json!({"slot":slot,"proof":proof}),
            received_ns: sources
                .iter()
                .map(|s| s.state.received_ns)
                .min()
                .context("origin receive time")?,
        },
        proof,
    ))
}
