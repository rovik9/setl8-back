//! Opt-in CLI fixtures. Never selected by the ordinary gateway commands.
use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::{json, Value};
use setl8_common::*;
use setl8_evaluator_service::Runtime;
use setl8_gateway::auth;
use setl8_ingestion::{catalog, delivery, normalize_pending, recording_policy, LAUNCH_BYTES};
use setl8_observation::{Archive, Capture};
use setl8_sdk::{IntentKind, OrderIntent};
use setl8_storage::Store;
use sqlx::Row;
use std::{path::PathBuf, process::Command, time::Duration};

pub const DATABASE: &str = "postgresql://127.0.0.1:55450/setl8_back_prototype";
const AUDIENCE: &str = "http://127.0.0.1:8790";
const T: i64 = 1_791_813_600;
const INPUT_LIMIT: i64 = 256;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}
async fn connect() -> Result<Store> {
    ensure!(
        std::env::var("SETL8_DATABASE_URL").as_deref() == Ok(DATABASE),
        "prototype requires its exact dedicated URL"
    );
    let store = Store::connect(DATABASE).await?;
    let row = sqlx::query("SELECT current_setting('setl8.prototype',true) AS identity,current_setting('data_directory') AS directory,current_database() AS database,host(inet_server_addr()) AS address,inet_server_port() AS port")
        .fetch_one(store.pool()).await?;
    ensure!(
        row.get::<Option<String>, _>("identity").as_deref() == Some("setl8-prototype-v1")
            && PathBuf::from(row.get::<String, _>("directory")).canonicalize()?
                == root().join(".local/prototype/postgres").canonicalize()?
            && row.get::<String, _>("database") == "setl8_back_prototype"
            && row.get::<String, _>("address") == "127.0.0.1"
            && row.get::<i32, _>("port") == 55450,
        "prototype database identity mismatch"
    );
    Ok(store)
}
fn number<T: std::str::FromStr>(v: &Value) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    v.as_str()
        .context("launch decimal missing")?
        .parse()
        .map_err(|e| anyhow::anyhow!("launch integer: {e}"))
}
fn config(trader: [u8; 32]) -> Result<AccountConfig> {
    let launch: Value = serde_json::from_slice(LAUNCH_BYTES)?;
    let m = &launch["markets"][0];
    let p = &m["params"];
    let r = &launch["ruleset"];
    // The historical development PDA derivation is source-only, with synthetic genesis.
    let development = setl8_sdk::DevelopmentConfig::new(
        "setl8-sdk-dev-v1",
        "localnet",
        [1; 32],
        "9NAdnJ7ySQqPYuPKu6d6wCbcaHHMnzwFT6xEcRfXX2a7".parse()?,
        "2Z6WNsj4hNhKhmK9Cj3sXV5San9VYhh8gwtyvBfpP6ft".parse()?,
    )
    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let account = setl8_sdk::derive_trading_account(
        &development,
        &setl8_sdk::Pubkey::new_from_array(trader),
        0,
    )
    .0
    .to_bytes();
    let c = AccountConfig {
        version: 1,
        runtime_fingerprint: RUNTIME_FINGERPRINT.into(),
        sdk_fingerprint: SDK_FINGERPRINT.into(),
        params: AccountParams {
            account,
            trader,
            challenge_id: 0,
            size_micro: number(&r["tier_size"][8])?,
            phase: 2,
            tier_index: 8,
            opened_time: T,
        },
        rules: Rules {
            ruleset_version: number(&r["version"])?,
            leverage_x: (0..8)
                .map(|i| number(&r["leverage_x"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            holding_fee_e6: (0..8)
                .map(|i| number(&r["holding_fee_e6"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            commission_e6: (0..8)
                .map(|i| number(&r["commission_e6"][i]))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .unwrap(),
            markets: vec![Market {
                id: number(&m["market_id"])?,
                class: number(&m["class"])?,
                source: number(&m["meta"]["source"])?,
                feed_id: hex::decode(p["feed_id"].as_str().context("feed")?)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("feed length"))?,
                max_age_secs: number(&p["max_age_secs"])?,
                status: number(&p["status"])?,
                qty_step: number(&p["qty_step"])?,
                qty_min: number(&p["qty_min"])?,
                max_notional_micro: number(&p["max_notional_usd"])?,
                sessions: p["sessions"]
                    .as_array()
                    .context("sessions")?
                    .iter()
                    .take(number(&p["session_count"])?)
                    .map(|x| Ok((number(&x[0])?, number(&x[1])?)))
                    .collect::<Result<_>>()?,
                half_spread_e6: number(&r["spread_e6"][0])?,
            }],
        },
    };
    Runtime::new(&c)?;
    Ok(c)
}
async fn initialize(store: &Store, trader: &str) -> Result<Value> {
    let c = config(
        auth::wallet_bytes(trader)
            .map_err(|_| anyhow::anyhow!("explicit valid public trader key required"))?,
    )?;
    let account = hex::encode(c.params.account);
    let mut tx = store.pool().begin().await?;
    sqlx::query("LOCK TABLE prototype_fixtures IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM prototype_fixtures")
        .fetch_one(&mut *tx)
        .await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM prototype_fixtures WHERE account=$1)")
            .bind(&account)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(count < 32 || exists, "prototype account limit 32");
    Store::register_in(&mut tx, &c).await?;
    sqlx::query("INSERT INTO prototype_fixtures(account,purpose) VALUES($1,'synthetic_test') ON CONFLICT DO NOTHING").bind(&account).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(
        json!({"profile":"setl8-prototype-v1","purpose":"synthetic_test","account":account,"trader":trader,"trader_hex":hex::encode(c.params.trader),"fixture_time_s":T.to_string(),"market":"0","symbol":"BTC","config":c,"real_funds":false,"deployed_account":false}),
    )
}
async fn account_guard(store: &Store, account: &str) -> Result<()> {
    auth::hex_id(account).map_err(|_| anyhow::anyhow!("account must be lowercase hex"))?;
    let count:Option<i64>=sqlx::query_scalar("SELECT a.next_input-1 FROM accounts a JOIN prototype_fixtures p USING(account) WHERE account=$1 AND p.purpose='synthetic_test'").bind(account).fetch_optional(store.pool()).await?;
    ensure!(
        count.is_some_and(|n| n <= INPUT_LIMIT),
        "unknown synthetic account or prototype input limit 256"
    );
    Ok(())
}
fn time(s: &str) -> Result<i64> {
    let n = s.parse()?;
    ensure!(
        (T..=T + 86_400).contains(&n),
        "fixture time must be within its explicit one-day window"
    );
    Ok(n)
}
async fn append(store: &Store, account: &str, key: &str, input: Input) -> Result<()> {
    account_guard(store, account).await?;
    let n: i64 = sqlx::query_scalar("SELECT next_input-1 FROM accounts WHERE account=$1")
        .bind(account)
        .fetch_one(store.pool())
        .await?;
    ensure!(n < INPUT_LIMIT, "prototype input limit 256");
    store.append(account, key, &input).await?;
    Ok(())
}
async fn advance(store: &Store, account: &str, second: i64, price: u64) -> Result<Value> {
    account_guard(store, account).await?;
    let count: i64 = sqlx::query_scalar("SELECT next_input-1 FROM accounts WHERE account=$1")
        .bind(account)
        .fetch_one(store.pool())
        .await?;
    ensure!(
        count <= INPUT_LIMIT - 16,
        "prototype advance requires bounded input room"
    );
    let raw_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM raw_observations WHERE stream=$1")
            .bind(format!("prototype-synthetic-{account}"))
            .fetch_one(store.pool())
            .await?;
    ensure!(raw_count < 128, "prototype capture limit 128");
    ensure!(
        (1..=1_000_000).contains(&price),
        "synthetic USD price range 1..1000000"
    );
    let stream = format!("prototype-synthetic-{account}");
    let archive = Archive::new(store.clone());
    archive
        .register(&stream, "market_data", &recording_policy("synthetic_test"))
        .await?;
    delivery::register_test_delivery(store, account, &stream).await?;
    let markets = catalog()?;
    let meta = json!({"tokens":markets.iter().filter(|m|m.source==2).map(|m|json!({"address":format!("0x{:040x}",m.market+1),"symbol":m.symbol,"decimals":8})).collect::<Vec<_>>()});
    let prices=json!(markets.iter().filter(|m|m.source==2).map(|m|json!({"tokenAddress":format!("0x{:040x}",m.market+1),"tokenSymbol":m.symbol,"minPrice":(u128::from(price)*10_u128.pow(22)).to_string(),"maxPrice":(u128::from(price)*10_u128.pow(22)).to_string(),"updatedAt":second*1000})).collect::<Vec<_>>());
    // Provider-shaped bytes are manufactured fixtures. This performs no HTTP/RPC calls.
    let recv = (second as u64) * 1_000_000_000 + 1_000_000;
    for (key, path, body) in [
        ("metadata".to_owned(), "tokens", meta),
        (format!("price:{second}"), "prices/tickers", prices),
    ] {
        let bytes = serde_json::to_vec(&body)?;
        let capture = Capture {
            kind: "http".into(),
            endpoint: format!("https://arbitrum-api.gmxinfra.io/{path}"),
            request: json!({"synthetic_test":true,"fixture":"setl8-prototype-v1"}),
            started_ns: if path == "tokens" {
                T as u64 * 1_000_000_000
            } else {
                recv - 1
            },
            received_ns: if path == "tokens" {
                T as u64 * 1_000_000_000
            } else {
                recv
            },
            status: Some(200),
            headers: json!({"x-setl8-evidence":"synthetic_test"}),
            body_sha256: digest(&bytes),
            transport_error: None,
        };
        archive.record(&stream, &key, &capture, &bytes).await?;
    }
    normalize_pending(&archive, &stream).await?;
    // A bounded prefix only. The metadata plus two demo prices fit comfortably.
    for _ in 0..16 {
        if !delivery::deliver_next(store, account).await? {
            return Ok(
                json!({"stream":stream,"purpose":"synthetic_test","fixture_time_s":second.to_string(),"price_e18":(u128::from(price)*10_u128.pow(18)).to_string()}),
            );
        }
    }
    bail!("prototype delivery work limit 16; inspect persisted progress")
}
fn arg(args: &[String], i: usize) -> Result<&str> {
    args.get(i)
        .map(String::as_str)
        .context("missing prototype argument")
}
pub async fn command(args: &[String]) -> Result<()> {
    let store = connect().await?;
    let out=match arg(args,0)? {
        "migrate"=>{ensure!(args.len()==1,"migrate takes no arguments");store.migrate().await?;
            sqlx::query("CREATE TABLE IF NOT EXISTS prototype_fixtures(account text PRIMARY KEY REFERENCES accounts(account),purpose text NOT NULL CHECK(purpose='synthetic_test'))").execute(store.pool()).await?;json!({"profile":"setl8-prototype-v1","migrated":true})},
        "init"=>{ensure!(args.len()==2,"init PUBLIC_TRADER_KEY");initialize(&store,arg(args,1)?).await?},
        "advance"=>{ensure!(args.len()==4,"advance ACCOUNT FIXTURE_SECOND SYNTHETIC_USD_INTEGER");advance(&store,arg(args,1)?,time(arg(args,2)?)?,arg(args,3)?.parse()?).await?},
        "tick"=>{ensure!(args.len()==3,"tick ACCOUNT FIXTURE_SECOND");let n=time(arg(args,2)?)?;append(&store,arg(args,1)?,&format!("prototype:tick:{n}"),Input::Tick{now:n}).await?;json!({"appended":"tick","synthetic_test":true})},
        "drain"=>{ensure!(args.len()==3,"drain ACCOUNT EXPLICIT_REQUEST_KEY");let key=arg(args,2)?;ensure!(key.len()<=80,"drain key limit");append(&store,arg(args,1)?,&format!("prototype:drain:{key}"),Input::Drain{policy:DrainPolicy::default()}).await?;json!({"appended":"drain","synthetic_test":true})},
        "work"|"recover"=>{ensure!(args.len()==2,"work/recover ACCOUNT");let a=arg(args,1)?.to_owned();account_guard(&store,&a).await?;
            if args[0]=="work" {setl8_execution::run_once(store,a,format!("prototype-worker-{}",std::process::id()),30_000).await?} else {setl8_execution::verify_recovery(store,a).await?}},
        "serve"=>{ensure!(args.len()==2,"serve CONFIG.json");let config:auth::Config=serde_json::from_slice(&std::fs::read(arg(args,1)?)?)?;
            ensure!(config.audience==AUDIENCE && config.admin_wallets.is_empty(),"prototype requires fixed audience and no admin wallets");setl8_gateway::serve(store,config).await?;return Ok(())},
        "demo"=>{ensure!(args.len()==1,"demo takes no arguments");tokio::time::timeout(Duration::from_secs(90),demo(store)).await.context("bounded prototype demo timeout")??},
        _=>bail!("prototype commands: migrate | init PUBLIC_TRADER_KEY | advance ACCOUNT SECOND USD | tick ACCOUNT SECOND | drain ACCOUNT KEY | work ACCOUNT | recover ACCOUNT | serve CONFIG | demo"),
    };
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

fn worker(account: &str, command: &str) -> Result<Value> {
    let out = Command::new(std::env::current_exe()?)
        .args(["prototype", command, account])
        .output()?;
    ensure!(
        out.status.success(),
        "prototype {command}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn sign(
    c: &AccountConfig,
    key: &SigningKey,
    nonce: u32,
    kind: IntentKind,
    t: i64,
) -> Result<SignedIntent> {
    let order = setl8_sdk::encode_order(&OrderIntent {
        kind,
        market: 0,
        side: 0,
        qty: 1_000_000,
        price_e12: 0,
        sl_e12: 0,
        tp_e12: 0,
        target_nonce: 0,
        client_time: t,
    })
    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let bytes = setl8_sdk::signing_message(&c.params.account, nonce, &order)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(SignedIntent {
        nonce,
        order,
        signature: key.sign(&bytes).to_bytes(),
    })
}
struct Browser {
    client: reqwest::Client,
    origin: String,
    cookie: String,
    csrf: String,
}
impl Browser {
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        expected: u16,
    ) -> Result<Value> {
        let mut r = self
            .client
            .request(method, format!("{AUDIENCE}{path}"))
            .header("origin", &self.origin)
            .header("cookie", &self.cookie)
            .header("x-setl8-csrf", &self.csrf);
        if let Some(v) = body {
            r = r.json(&v);
        }
        let response = r.send().await?;
        ensure!(
            response.status().as_u16() == expected,
            "HTTP {path}: {}",
            response.status()
        );
        Ok(response.json().await?)
    }
}
async fn demo(store: Store) -> Result<Value> {
    let cfg: auth::Config = serde_json::from_slice(&std::fs::read(
        root().join(".local/prototype/gateway.json"),
    )?)?;
    cfg.validate()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?;
    let key = SigningKey::generate(&mut OsRng);
    let wallet = bs58::encode(key.verifying_key().to_bytes()).into_string();
    let fixture = initialize(&store, &wallet).await?;
    let a = fixture["account"].as_str().unwrap();
    let c = store.config(a).await?;
    let challenge = client
        .post(format!("{AUDIENCE}/v1/auth/challenge"))
        .header("origin", &cfg.browser_origin)
        .json(&json!({"wallet":wallet}))
        .send()
        .await?;
    ensure!(challenge.status() == 200, "challenge failed");
    let browser_cookie = challenge.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    ensure!(
        browser_cookie.starts_with("setl8_prototype_login="),
        "prototype cookie namespace"
    );
    let challenge: Value = challenge.json().await?;
    ensure!(challenge["audience"] == AUDIENCE, "login audience mismatch");
    let response=client.post(format!("{AUDIENCE}/v1/auth/login")).header("origin",&cfg.browser_origin).header("cookie",browser_cookie).json(&json!({"wallet":wallet,"challenge_id":challenge["challenge_id"],"message":challenge["message"],"signature_hex":hex::encode(key.sign(challenge["message"].as_str().unwrap().as_bytes()).to_bytes())})).send().await?;
    ensure!(response.status() == 200, "login failed");
    let cookie = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .find(|s| s.starts_with("setl8_prototype_session="))
        .context("prototype session cookie")?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let login: Value = response.json().await?;
    let browser = Browser {
        client,
        origin: cfg.browser_origin,
        cookie,
        csrf: login["csrf_token"].as_str().unwrap().to_owned(),
    };
    // Once login succeeds always attempt to revoke this disposable session, including on failure.
    let result = demo_orders(&store, &browser, &c, &key, &fixture).await;
    let logout = browser
        .call(
            reqwest::Method::POST,
            "/v1/auth/logout",
            Some(json!({})),
            200,
        )
        .await;
    result.and_then(|mut result| {
        logout?;
        result["disposable_session_revoked"] = json!(true);
        Ok(result)
    })
}
async fn demo_orders(
    store: &Store,
    browser: &Browser,
    c: &AccountConfig,
    key: &SigningKey,
    fixture: &Value,
) -> Result<Value> {
    let a = hex::encode(c.params.account);
    let path = format!("/v1/accounts/{a}/intents");
    let first = advance(store, &a, T, 60_000).await?;
    let open = serde_json::to_value(sign(c, key, 1, IntentKind::Market, T)?)?;
    let receipt = browser
        .call(reqwest::Method::POST, &path, Some(open.clone()), 200)
        .await?;
    ensure!(
        receipt["duplicate"] == false && store.intent(&a, 1).await?["state"] == "received",
        "durable receipt before evaluation"
    );
    let retry = browser
        .call(reqwest::Method::POST, &path, Some(open.clone()), 200)
        .await?;
    ensure!(
        retry["duplicate"] == true && retry["input_seq"] == receipt["input_seq"],
        "exact retry must reuse input"
    );
    let conflict = browser
        .call(
            reqwest::Method::POST,
            &path,
            Some(serde_json::to_value(sign(
                c,
                key,
                1,
                IntentKind::Close,
                T,
            )?)?),
            409,
        )
        .await?;
    ensure!(
        conflict["error"]["code"] == "nonce_conflict",
        "nonce conflict required"
    );
    append(store, &a, "prototype:tick:open", Input::Tick { now: T + 1 }).await?;
    append(
        store,
        &a,
        "prototype:drain:open",
        Input::Drain {
            policy: DrainPolicy::default(),
        },
    )
    .await?;
    let opened = worker(&a, "work")?;
    ensure!(
        opened["positions"].as_array().is_some_and(|p| p.len() == 1),
        "canonical open did not fill"
    );
    ensure!(
        store.intent(&a, 1).await?["state"] == "executed",
        "fill evidence required"
    );
    ensure!(worker(&a, "recover")? == opened, "open recovery differs");
    let second = advance(store, &a, T + 10, 60_100).await?;
    let close = browser
        .call(
            reqwest::Method::POST,
            &path,
            Some(serde_json::to_value(sign(
                c,
                key,
                2,
                IntentKind::Close,
                T + 10,
            )?)?),
            200,
        )
        .await?;
    append(
        store,
        &a,
        "prototype:tick:close",
        Input::Tick { now: T + 11 },
    )
    .await?;
    append(
        store,
        &a,
        "prototype:drain:close",
        Input::Drain {
            policy: DrainPolicy::default(),
        },
    )
    .await?;
    let closed = worker(&a, "work")?;
    ensure!(
        closed["positions"] == json!([]) && store.intent(&a, 2).await?["state"] == "executed",
        "canonical close required"
    );
    let journals = store.journals(&a).await?;
    ensure!(journals.len() == 2, "expected fill and close journals");
    let recovered = worker(&a, "recover")?;
    ensure!(closed == recovered, "fresh-process replay mismatch");
    ensure!(
        worker(&a, "work")? == closed && store.journals(&a).await? == journals,
        "worker restart duplicated effects"
    );
    let out = Command::new("python3")
        .arg(root().join("tools/prototype.py"))
        .arg("restart-gateway")
        .output()?;
    ensure!(
        out.status.success(),
        "gateway restart failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    browser
        .call(reqwest::Method::GET, "/v1/auth/session", None, 200)
        .await?;
    let restart_retry = browser
        .call(reqwest::Method::POST, &path, Some(open), 200)
        .await?;
    ensure!(
        restart_retry["duplicate"] == true && restart_retry["input_seq"] == receipt["input_seq"],
        "retry after process restart differs"
    );
    let overview = browser
        .call(
            reqwest::Method::GET,
            &format!("/v1/accounts/{a}"),
            None,
            200,
        )
        .await?;
    let mut display_closed = closed.clone();
    setl8_gateway::reads::exact(&mut display_closed);
    ensure!(
        overview["evaluator_state"] == display_closed
            && overview["features"]["live_market_admission"] == false
            && overview["features"]["lifecycle_application"] == "operator_only",
        "read/barrier contract changed"
    );
    let status = browser
        .call(
            reqwest::Method::GET,
            &format!("/v1/accounts/{a}/intents/2"),
            None,
            200,
        )
        .await?;
    Ok(
        json!({"profile":"setl8-prototype-v1","purpose":"synthetic_test","fixture":fixture,"samples":[first,second],"receipt":receipt,"retry":retry,"conflict":conflict,"close_receipt":close,"restart_retry":restart_retry,"opened":opened,"closed":closed,"journals":journals,"intent_status":status,"http_overview_matches":true,"fresh_process_replay_equal":true,"gateway_restarted":true,"publication_submitted":false,"live_execution":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_config_uses_launch_btc_and_exact_sdk() {
        let key = SigningKey::generate(&mut OsRng);
        let c = config(key.verifying_key().to_bytes()).unwrap();
        assert_eq!(c.rules.markets[0].class, 6);
        assert_eq!(c.rules.markets[0].qty_step, 200);
        assert_eq!(c.rules.markets[0].half_spread_e6, 100);
        assert_eq!(c.rules.commission_e6, [200; 8]);
        let intent = sign(&c, &key, 1, IntentKind::Market, T).unwrap();
        setl8_evaluator_service::verify_intent(&c, &intent).unwrap();
        assert!(time(&(T - 1).to_string()).is_err());
        assert!(time(&(T + 86_401).to_string()).is_err());
    }
}
