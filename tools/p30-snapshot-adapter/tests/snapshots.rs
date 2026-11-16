use base64::{engine::general_purpose::STANDARD, Engine};
use p30_sdk::{
    p30_devnet::{self, Context, TestMint},
    Pubkey,
};
use serde_json::{json, Value};
use setl8_p30_snapshot_adapter::*;
use spl_token::{
    solana_program::{program_option::COption, program_pack::Pack},
    state::{Account as TokenAccount, AccountState, Mint},
};

const FIXTURE:&str=include_str!("../../../.deps/p30/b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f/fixtures/p30-synthetic.json");
fn raw_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&s[n..n + 2], 16).unwrap())
        .collect()
}
fn from_record(role: &str, r: &Value) -> AccountSnapshot {
    AccountSnapshot {
        role: role.into(),
        address: r["address"].as_str().unwrap().into(),
        owner: Some(r["owner"].as_str().unwrap().into()),
        data_base64: Some(STANDARD.encode(raw_hex(r["data"].as_str().unwrap()))),
        executable: false,
    }
}
fn token(role: &str, address: Pubkey, mint: Pubkey, owner: Pubkey) -> AccountSnapshot {
    let a = TokenAccount {
        mint,
        owner,
        amount: u64::MAX,
        delegate: COption::None,
        state: AccountState::Initialized,
        is_native: COption::None,
        delegated_amount: 0,
        close_authority: COption::None,
    };
    let mut b = vec![0; TokenAccount::LEN];
    TokenAccount::pack(a, &mut b).unwrap();
    AccountSnapshot {
        role: role.into(),
        address: address.to_string(),
        owner: Some(spl_token::id().to_string()),
        data_base64: Some(STANDARD.encode(b)),
        executable: false,
    }
}
fn request() -> SnapshotRequest {
    let v: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut coherent = v["cases"][0].clone();
    let registry: Value = serde_json::from_str(include_str!("data/catalog-registry.json")).unwrap();
    coherent["records"]["ProductRegistry"] = registry["record"].clone();
    let c = &coherent;
    let descriptor = p30_devnet::reviewed_descriptor();
    let ctx = Context::new(&descriptor).unwrap();
    let wallet: Pubkey = c["trader"].as_str().unwrap().parse().unwrap();
    let mint = TestMint::Usdc;
    let m = ctx.mint(mint);
    let mut accounts = vec![];
    for (role, name) in [
        ("sector_config", "SectorConfig"),
        ("ruleset", "RuleSet"),
        ("registry", "ProductRegistry"),
        ("vault_state", "VaultState"),
        ("wallet_profile", "WalletProfile"),
    ] {
        accounts.push(from_record(role, &c["records"][name]));
    }
    let mint_state = Mint {
        mint_authority: COption::None,
        supply: u64::MAX,
        decimals: 6,
        is_initialized: true,
        freeze_authority: COption::None,
    };
    let mut b = vec![0; Mint::LEN];
    Mint::pack(mint_state, &mut b).unwrap();
    accounts.push(AccountSnapshot {
        role: "mint".into(),
        address: m.to_string(),
        owner: Some(spl_token::id().to_string()),
        data_base64: Some(STANDARD.encode(b)),
        executable: false,
    });
    accounts.push(token(
        "trader_token",
        ctx.token_account(&wallet, mint),
        m,
        wallet,
    ));
    accounts.push(token(
        "pool_token",
        ctx.pool(mint).0,
        m,
        ctx.vault_state().0,
    ));
    let va: Pubkey = descriptor["vaultSl8Wallet"].parse().unwrap();
    let fee: Pubkey = descriptor["feeWallet"].parse().unwrap();
    accounts.push(token(
        "vault_platform_token",
        ctx.token_account(&va, mint),
        m,
        va,
    ));
    accounts.push(token("fee_token", ctx.token_account(&fee, mint), m, fee));
    accounts.push(AccountSnapshot {
        role: "next_account".into(),
        address: ctx.trading_account(&wallet, 0).0.to_string(),
        owner: None,
        data_base64: None,
        executable: false,
    });
    let first = ProviderSnapshot {
        label: "fixture_alpha".into(),
        genesis_hash: descriptor["genesisHash"].clone(),
        commitment: "finalized".into(),
        context_slot: "100".into(),
        received_unix_ns: "100000000000".into(),
        raw_response_sha256: "a".repeat(64),
        accounts,
    };
    let mut second = first.clone();
    second.label = "fixture_beta".into();
    second.context_slot = "101".into();
    second.raw_response_sha256 = "b".repeat(64);
    SnapshotRequest {
        schema_version: "1".into(),
        evidence_purpose: "synthetic_test".into(),
        descriptor,
        wallet: wallet.to_string(),
        mint: "usdc".into(),
        tier_index: "0".into(),
        minimum_context_slot: "99".into(),
        providers: [first, second],
    }
}
fn change(r: &mut SnapshotRequest, role: &str, mut f: impl FnMut(&mut AccountSnapshot)) {
    for provider in &mut r.providers {
        f(provider
            .accounts
            .iter_mut()
            .find(|a| a.role == role)
            .unwrap());
    }
}
#[test]
fn checked_quote_and_catalog_never_claim_live_admission() {
    let r = request();
    let out = decode_and_quote(&r).unwrap();
    assert_eq!(out["quote_candidate"]["purchase_fee_atoms"], "120000");
    assert_eq!(
        out["quote_candidate"]["total_token_debit_atoms"],
        "30120000"
    );
    assert_eq!(out["authoritative_quote"], false);
    assert_eq!(out["serving_capability"], "disabled");
    assert_eq!(out["verified_ownership"], false);
    assert!(out["actual_charge"].is_null());
    assert_eq!(out["offers"].as_array().unwrap().len(), 10);
    assert_eq!(out["provenance"][0]["context_slot"], "100");
    assert_eq!(out["provenance"][1]["context_slot"], "101");
    assert_eq!(
        amounts(9_007_199_254_740_993, 40).unwrap(),
        (36_028_797_018_964, 9_043_228_051_759_957)
    );
    assert!(amounts(u64::MAX, 40).is_err());
}
#[test]
fn staged_producer_is_disabled_even_for_checked_candidates() {
    use setl8_p30_snapshot_adapter::staged_serving::{DisabledProducer, StagedProfile};
    let profile: StagedProfile = serde_json::from_str(include_str!(
        "../../../config/p30-isolated-serving.staged.json"
    ))
    .unwrap();
    let producer = DisabledProducer::new(profile).unwrap();
    let mut r = request();
    assert!(producer.candidate(&r).is_err());
    r.evidence_purpose = "unadmitted_rpc".into();
    assert!(producer.candidate(&r).is_err());
    r.providers[0].label = "solana_public_devnet".into();
    r.providers[1].label = "onfinality_public_devnet".into();
    let out = producer.candidate(&r).unwrap();
    assert_eq!(out["authoritative_quote"], false);
    assert_eq!(out["serving_capability"], "disabled");
    // Supplied labels are not trust/admission. This synthetic test can never enable a quote.
    assert!(producer.admit_quote().is_err());
    assert!(producer.apply_receipt().is_err());
}
#[test]
fn descriptor_context_and_duplicate_corruption_refuse() {
    let mut r = request();
    r.descriptor.insert("cluster".into(), "mainnet-beta".into());
    assert!(decode_and_quote(&r).is_err());
    let mut r = request();
    r.providers[1].context_slot = "1".into();
    assert!(decode_and_quote(&r).is_err());
    let mut r = request();
    r.providers[1].accounts[0].owner = Some("11111111111111111111111111111111".into());
    assert!(decode_and_quote(&r).is_err());
    let mut r = request();
    r.providers[0].accounts[0].role = "ruleset".into();
    assert!(decode_and_quote(&r).is_err());
    let mut r = request();
    r.providers[1].label = r.providers[0].label.clone();
    assert!(decode_and_quote(&r).is_err());
    let mut r = request();
    r.providers[0].label = "https://provider.example/key".into();
    assert!(decode_and_quote(&r).is_err());
}
#[test]
fn wallet_absence_is_explicit_and_not_a_failure_fallback() {
    let mut r = request();
    change(&mut r, "wallet_profile", |a| {
        a.owner = None;
        a.data_base64 = None;
    });
    let v = decode_and_quote(&r).unwrap();
    assert_eq!(v["wallet_profile_state"], "absent_at_supplied_snapshot");
    assert_eq!(v["next_challenge_id"], "0");
    let mut bad = r.clone();
    change(&mut bad, "wallet_profile", |a| {
        a.owner = Some("11111111111111111111111111111111".into())
    });
    assert!(decode_and_quote(&bad).is_err());
    let mut bad = r;
    change(&mut bad, "next_account", |a| {
        a.owner = Some("11111111111111111111111111111111".into());
        a.data_base64 = Some(String::new());
    });
    assert!(decode_and_quote(&bad).is_err());
}
#[test]
fn actual_classic_mint_and_token_constraints_are_checked() {
    let mut r = request();
    change(&mut r, "mint", |a| {
        let mut b = STANDARD.decode(a.data_base64.as_ref().unwrap()).unwrap();
        let mut mint = Mint::unpack(&b).unwrap();
        mint.decimals = 9;
        Mint::pack(mint, &mut b).unwrap();
        a.data_base64 = Some(STANDARD.encode(b));
    });
    assert!(decode_and_quote(&r).is_err());
    for role in [
        "trader_token",
        "pool_token",
        "vault_platform_token",
        "fee_token",
    ] {
        let mut r = request();
        change(&mut r, role, |a| {
            let mut b = STANDARD.decode(a.data_base64.as_ref().unwrap()).unwrap();
            let mut t = TokenAccount::unpack(&b).unwrap();
            t.state = AccountState::Frozen;
            TokenAccount::pack(t, &mut b).unwrap();
            a.data_base64 = Some(STANDARD.encode(b));
        });
        assert!(decode_and_quote(&r).is_err());
        let mut r = request();
        change(&mut r, role, |a| {
            a.address = "11111111111111111111111111111111".into()
        });
        assert!(decode_and_quote(&r).is_err());
    }
    let mut r = request();
    change(&mut r, "ruleset", |a| a.executable = true);
    assert!(decode_and_quote(&r).is_err());
}
#[test]
fn owned_pair_is_checked_and_not_chain_ownership_attestation() {
    let x: Value = serde_json::from_str(FIXTURE).unwrap();
    let c = &x["cases"][0];
    let d = p30_devnet::reviewed_descriptor();
    let a = from_record("owned", &c["records"]["TradingAccount"]);
    let t = from_record("vault_owned", &c["records"]["TraderState"]);
    let out = decode_owned_pair(&d, c["trader"].as_str().unwrap(), &a, &t).unwrap();
    assert_eq!(out["verified_ownership"], false);
    assert!(out["tier_index"].is_null());
    assert_eq!(out["terminal_admission"], false);
    assert!(decode_owned_pair(&d, "11111111111111111111111111111111", &a, &t).is_err());
}
#[test]
fn json_boundary_is_bounded_and_rejects_extra_fields() {
    let duplicate = serde_json::to_string(&request()).unwrap().replace(
        "\"cluster\":\"devnet\"",
        "\"cluster\":\"devnet\",\"cluster\":\"devnet\"",
    );
    assert!(serde_json::from_str::<SnapshotRequest>(&duplicate).is_err());

    let mut v = serde_json::to_value(request()).unwrap();
    v["rpc_url"] = json!("https://not-allowed.example");
    assert!(serde_json::from_value::<SnapshotRequest>(v).is_err());
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_setl8-p30-snapshot-adapter"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&vec![b'x'; MAX_INPUT + 1])
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let mut child = Command::new(env!("CARGO_BIN_EXE_setl8-p30-snapshot-adapter"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&request()).unwrap())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["authoritative_quote"],
        false
    );
}

#[test]
fn second_test_mint_is_scoped_and_not_cross_substituted() {
    let mut r = request();
    let ctx = Context::new(&r.descriptor).unwrap();
    let wallet: Pubkey = r.wallet.parse().unwrap();
    let m = ctx.mint(TestMint::Usdt);
    r.mint = "usdt".into();
    let platform: Pubkey = r.descriptor["vaultSl8Wallet"].parse().unwrap();
    let fee: Pubkey = r.descriptor["feeWallet"].parse().unwrap();
    for p in &mut r.providers {
        p.accounts
            .iter_mut()
            .find(|a| a.role == "mint")
            .unwrap()
            .address = m.to_string();
        for a in [
            token(
                "trader_token",
                ctx.token_account(&wallet, TestMint::Usdt),
                m,
                wallet,
            ),
            token(
                "pool_token",
                ctx.pool(TestMint::Usdt).0,
                m,
                ctx.vault_state().0,
            ),
            token(
                "vault_platform_token",
                ctx.token_account(&platform, TestMint::Usdt),
                m,
                platform,
            ),
            token("fee_token", ctx.token_account(&fee, TestMint::Usdt), m, fee),
        ] {
            let role = a.role.clone();
            *p.accounts.iter_mut().find(|v| v.role == role).unwrap() = a;
        }
    }
    let v = decode_and_quote(&r).unwrap();
    assert_eq!(v["mint_address"], r.descriptor["usdtMint"]);
    change(&mut r, "trader_token", |a| {
        let mut b = STANDARD.decode(a.data_base64.as_ref().unwrap()).unwrap();
        let mut t = TokenAccount::unpack(&b).unwrap();
        t.mint = ctx.mint(TestMint::Usdc);
        TokenAccount::pack(t, &mut b).unwrap();
        a.data_base64 = Some(STANDARD.encode(b));
    });
    assert!(decode_and_quote(&r).is_err());
}
