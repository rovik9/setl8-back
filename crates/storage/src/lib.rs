//! PostgreSQL owns per-account input order, durable acknowledgments and fenced commits.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use setl8_common::*;
use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Row, Transaction};

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}
impl Store {
    pub async fn connect(url: &str) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(std::time::Duration::from_secs(3))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
    pub async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("../../migrations").run(&self.pool).await?;
        Ok(())
    }
    pub async fn health(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }
    pub async fn register(&self, config: &AccountConfig) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        Self::register_in(&mut tx, config).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn register_in(
        tx: &mut Transaction<'_, Postgres>,
        config: &AccountConfig,
    ) -> Result<()> {
        let account = hex::encode(config.params.account);
        let bytes = serde_json::to_vec(config)?;
        let hash = digest(&bytes);
        sqlx::query("INSERT INTO accounts(account,initial_config,config_sha256) VALUES($1,$2,$3) ON CONFLICT(account) DO NOTHING")
            .bind(&account).bind(serde_json::to_value(config)?).bind(&hash).execute(&mut **tx).await?;
        let old: String = sqlx::query_scalar("SELECT config_sha256 FROM accounts WHERE account=$1")
            .bind(account)
            .fetch_one(&mut **tx)
            .await?;
        ensure!(
            old == hash,
            "account already registered with another configuration"
        );
        Ok(())
    }
    pub async fn config(&self, account: &str) -> Result<AccountConfig> {
        let row = sqlx::query("SELECT initial_config,config_sha256 FROM accounts WHERE account=$1")
            .bind(account)
            .fetch_one(&self.pool)
            .await?;
        let c: AccountConfig = serde_json::from_value(row.get("initial_config"))?;
        ensure!(
            digest(&serde_json::to_vec(&c)?) == row.get::<String, _>("config_sha256"),
            "account origin hash mismatch"
        );
        Ok(c)
    }
    /// Caller verifies signed intent against this immutable account origin first.
    /// SQL COMMIT returns before the receipt can be sent. Conflicting reuse never allocates a sequence.
    pub async fn append(&self, account: &str, request_key: &str, input: &Input) -> Result<Receipt> {
        let mut tx = self.pool.begin().await?;
        let receipt = Self::append_in(&mut tx, account, request_key, input).await?;
        tx.commit().await?;
        Ok(receipt)
    }
    /// Allocate the authoritative account input inside a caller's atomic delivery transaction.
    pub async fn append_in(
        tx: &mut Transaction<'_, Postgres>,
        account: &str,
        request_key: &str,
        input: &Input,
    ) -> Result<Receipt> {
        ensure!(
            matches!(input, Input::Intent { .. })
                || (!request_key.is_empty() && request_key.len() <= 191),
            "invalid request key"
        );
        let key = match input {
            Input::Intent { intent } => format!("intent:{}", intent.nonce),
            _ => format!("internal:{request_key}"),
        };
        let bytes = serde_json::to_vec(input)?;
        let hash = digest(&bytes);
        let seq: i64 =
            sqlx::query_scalar("SELECT next_input FROM accounts WHERE account=$1 FOR UPDATE")
                .bind(account)
                .fetch_one(&mut **tx)
                .await?;
        if let Some(row) = sqlx::query(
            "SELECT input_seq,input_sha256 FROM ordered_inputs WHERE account=$1 AND request_key=$2",
        )
        .bind(account)
        .bind(&key)
        .fetch_optional(&mut **tx)
        .await?
        {
            ensure!(
                row.get::<String, _>("input_sha256") == hash,
                "idempotency conflict"
            );
            let receipt = Receipt {
                input_seq: row.get("input_seq"),
                duplicate: true,
                state: "received".into(),
            };
            return Ok(receipt);
        }
        sqlx::query("INSERT INTO ordered_inputs(account,input_seq,request_key,input,input_sha256) VALUES($1,$2,$3,$4,$5)")
            .bind(account).bind(seq).bind(key).bind(serde_json::to_value(input)?).bind(hash).execute(&mut **tx).await?;
        if let Input::Intent { intent } = input {
            sqlx::query("INSERT INTO intent_status(account,input_seq,nonce,state) VALUES($1,$2,$3,'received')")
                .bind(account).bind(seq).bind(i64::from(intent.nonce)).execute(&mut **tx).await?;
        }
        sqlx::query(
            "INSERT INTO outbox(account,input_seq,topic,payload) VALUES($1,$2,'input_received',$3)",
        )
        .bind(account)
        .bind(seq)
        .bind(json!({"input_seq":seq.to_string()}))
        .execute(&mut **tx)
        .await?;
        sqlx::query("UPDATE accounts SET next_input=next_input+1 WHERE account=$1")
            .bind(account)
            .execute(&mut **tx)
            .await?;
        Ok(Receipt {
            input_seq: seq,
            duplicate: false,
            state: "received".into(),
        })
    }
    pub async fn inputs(&self, account: &str) -> Result<Vec<StoredInput>> {
        let rows = sqlx::query("SELECT i.input_seq,i.input,i.input_sha256,r.result,r.result_sha256,a.processed_input,a.next_input FROM ordered_inputs i LEFT JOIN processing_results r USING(account,input_seq) JOIN accounts a ON a.account=i.account WHERE i.account=$1 ORDER BY input_seq")
            .bind(account).fetch_all(&self.pool).await?;
        let mut inputs = Vec::new();
        let mut observed_next = 1;
        for row in rows {
            let seq: i64 = row.get("input_seq");
            ensure!(seq == i64::try_from(inputs.len())? + 1, "ordered input gap");
            observed_next = row.get::<i64, _>("next_input");
            let event: Input = serde_json::from_value(row.get("input"))?;
            ensure!(
                digest(&serde_json::to_vec(&event)?) == row.get::<String, _>("input_sha256"),
                "input hash mismatch"
            );
            let result: Option<ProcessingResult> = row
                .get::<Option<Value>, _>("result")
                .map(serde_json::from_value)
                .transpose()?;
            ensure!(
                result.is_some() == (seq <= row.get::<i64, _>("processed_input")),
                "processing result/cursor mismatch"
            );
            if let Some(r) = &result {
                ensure!(
                    Some(digest(&serde_json::to_vec(r)?))
                        == row.get::<Option<String>, _>("result_sha256"),
                    "result hash mismatch"
                );
            }
            inputs.push(StoredInput {
                seq: row.get("input_seq"),
                event,
                result,
            });
        }
        ensure!(
            i64::try_from(inputs.len())? + 1 == observed_next,
            "input tail missing"
        );
        Ok(inputs)
    }
    /// Every acquisition, including same-name restarts, gets a fresh epoch. A live
    /// holder must explicitly renew; process names cannot silently reuse an epoch.
    /// Host clock for admission guards; never read by canonical evaluation logic.
    pub async fn host_time_ns(&self) -> Result<u64> {
        let n: String = sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric::text",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(n.parse()?)
    }
    pub async fn acquire(&self, account: &str, holder: &str, ttl_ms: i64) -> Result<Lease> {
        ensure!((1..=3_600_000).contains(&ttl_ms), "invalid lease TTL");
        let epoch: Option<i64> = sqlx::query_scalar("UPDATE accounts SET lease_holder=$2,lease_epoch=lease_epoch+1,lease_until=clock_timestamp()+($3::bigint * interval '1 millisecond') WHERE account=$1 AND (lease_until IS NULL OR lease_until<=clock_timestamp()) RETURNING lease_epoch")
            .bind(account).bind(holder).bind(ttl_ms).fetch_optional(&self.pool).await?;
        Ok(Lease {
            account: account.into(),
            holder: holder.into(),
            epoch: epoch.context("account lease held or account missing")?,
        })
    }
    pub async fn renew(&self, lease: &Lease, ttl_ms: i64) -> Result<()> {
        ensure!((1..=3_600_000).contains(&ttl_ms), "invalid lease TTL");
        let r = sqlx::query("UPDATE accounts SET lease_until=clock_timestamp()+($4::bigint * interval '1 millisecond') WHERE account=$1 AND lease_holder=$2 AND lease_epoch=$3 AND lease_until>clock_timestamp()")
            .bind(&lease.account).bind(&lease.holder).bind(lease.epoch).bind(ttl_ms).execute(&self.pool).await?;
        ensure!(r.rows_affected() == 1, "stale or expired lease");
        Ok(())
    }
    pub async fn release(&self, lease: &Lease) -> Result<()> {
        sqlx::query("UPDATE accounts SET lease_until=NULL,lease_holder=NULL WHERE account=$1 AND lease_holder=$2 AND lease_epoch=$3")
            .bind(&lease.account).bind(&lease.holder).bind(lease.epoch).execute(&self.pool).await?;
        Ok(())
    }
    async fn fence(tx: &mut Transaction<'_, Postgres>, lease: &Lease) -> Result<i64> {
        let row = sqlx::query("SELECT processed_input,lease_holder,lease_epoch,lease_until>clock_timestamp() AS live FROM accounts WHERE account=$1 FOR UPDATE")
            .bind(&lease.account).fetch_one(&mut **tx).await?;
        ensure!(
            row.get::<Option<String>, _>("lease_holder").as_deref() == Some(&lease.holder)
                && row.get::<i64, _>("lease_epoch") == lease.epoch
                && row.get::<Option<bool>, _>("live") == Some(true),
            "stale or expired lease"
        );
        Ok(row.get("processed_input"))
    }
    async fn final_fence(tx: &mut Transaction<'_, Postgres>, lease: &Lease) -> Result<()> {
        let valid: bool = sqlx::query_scalar("SELECT lease_holder=$2 AND lease_epoch=$3 AND lease_until>clock_timestamp() FROM accounts WHERE account=$1")
            .bind(&lease.account).bind(&lease.holder).bind(lease.epoch).fetch_one(&mut **tx).await?;
        ensure!(valid, "lease expired during commit");
        Ok(())
    }
    pub async fn commit(
        &self,
        lease: &Lease,
        seq: i64,
        result: &ProcessingResult,
        executed: &[(u32, String)],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let cursor = Self::fence(&mut tx, lease).await?;
        ensure!(
            seq == cursor.checked_add(1).context("cursor overflow")?,
            "processing cursor conflict"
        );
        let input: Input = serde_json::from_value(
            sqlx::query_scalar(
                "SELECT input FROM ordered_inputs WHERE account=$1 AND input_seq=$2",
            )
            .bind(&lease.account)
            .bind(seq)
            .fetch_one(&mut *tx)
            .await?,
        )?;
        sqlx::query("INSERT INTO processing_results(account,input_seq,result,result_sha256,committed_epoch) VALUES($1,$2,$3,$4,$5)")
            .bind(&lease.account).bind(seq).bind(serde_json::to_value(result)?).bind(digest(&serde_json::to_vec(result)?)).bind(lease.epoch).execute(&mut *tx).await?;
        if let Input::Intent { intent } = input {
            let (state, reason) = match &result.outcome {
                Outcome::EvaluatorAccepted => ("evaluator_accepted", None),
                Outcome::Refused { reason } => ("refused", Some(reason)),
                _ => bail!("intent has invalid processing outcome"),
            };
            sqlx::query(
                "UPDATE intent_status SET state=$3,reason=$4 WHERE account=$1 AND nonce=$2",
            )
            .bind(&lease.account)
            .bind(i64::from(intent.nonce))
            .bind(state)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
        for r in &result.refusals {
            sqlx::query("UPDATE intent_status SET state='refused',reason=$3 WHERE account=$1 AND nonce=$2 AND state='evaluator_accepted'")
                .bind(&lease.account).bind(i64::from(r.nonce)).bind(&r.reason).execute(&mut *tx).await?;
        }
        for j in &result.journals {
            sqlx::query("INSERT INTO journal_work(account,input_seq,journal_seq,journal_hash,payload) VALUES($1,$2,$3,$4,$5)")
                .bind(&lease.account).bind(seq).bind(j.seq.to_string()).bind(&j.journal_hash).bind(serde_json::to_value(j)?).execute(&mut *tx).await?;
        }
        // Execution evidence comes from emitted canonical Fill/Close events only.
        for (nonce, _) in executed {
            sqlx::query("UPDATE intent_status SET state='executed',reason=NULL WHERE account=$1 AND nonce=$2 AND state='evaluator_accepted'")
                .bind(&lease.account).bind(i64::from(*nonce)).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT INTO outbox(account,input_seq,topic,payload) VALUES($1,$2,'input_processed',$3)")
            .bind(&lease.account).bind(seq).bind(json!({"input_seq":seq.to_string(),"outcome":result.outcome,"journal_count":result.journals.len()})).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE accounts SET processed_input=$2,view=$3,worker_error=NULL WHERE account=$1",
        )
        .bind(&lease.account)
        .bind(seq)
        .bind(&result.view)
        .execute(&mut *tx)
        .await?;
        Self::final_fence(&mut tx, lease).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn record_error(&self, lease: &Lease, error: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        Self::fence(&mut tx, lease).await?;
        sqlx::query("UPDATE accounts SET worker_error=$2 WHERE account=$1")
            .bind(&lease.account)
            .bind(error)
            .execute(&mut *tx)
            .await?;
        Self::final_fence(&mut tx, lease).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn status(&self, account: &str) -> Result<Value> {
        let row = sqlx::query("SELECT next_input,processed_input,lease_epoch,lease_until>clock_timestamp() AS worker_live,worker_error,view FROM accounts WHERE account=$1")
            .bind(account).fetch_one(&self.pool).await?;
        Ok(
            json!({"account":account, "received_through":(row.get::<i64,_>("next_input")-1).to_string(),
            "processed_through":row.get::<i64,_>("processed_input").to_string(), "lease_epoch":row.get::<i64,_>("lease_epoch").to_string(),
            "worker_live":row.get::<Option<bool>,_>("worker_live").unwrap_or(false), "worker_error":row.get::<Option<String>,_>("worker_error"), "view":row.get::<Option<Value>,_>("view")}),
        )
    }
    pub async fn journals(&self, account: &str) -> Result<Vec<Value>> {
        Ok(
            sqlx::query_scalar(
                "SELECT payload FROM journal_work WHERE account=$1 ORDER BY work_id",
            )
            .bind(account)
            .fetch_all(&self.pool)
            .await?,
        )
    }
    pub async fn intent(&self, account: &str, nonce: u32) -> Result<Value> {
        let row = sqlx::query(
            "SELECT input_seq,state,reason FROM intent_status WHERE account=$1 AND nonce=$2",
        )
        .bind(account)
        .bind(i64::from(nonce))
        .fetch_one(&self.pool)
        .await?;
        Ok(
            json!({"nonce":nonce,"input_seq":row.get::<i64,_>("input_seq").to_string(),"state":row.get::<String,_>("state"),"reason":row.get::<Option<String>,_>("reason")}),
        )
    }
    /// Persist the exact compiled message before any signer call. This does not
    /// itself authorize the signer: it must independently validate the live fence.
    pub async fn prepare_message(
        &self,
        lease: &Lease,
        work_id: i64,
        message: &[u8],
        context: &Value,
    ) -> Result<i64> {
        let mut tx = self.pool.begin().await?;
        let id = Self::prepare_message_in(&mut tx, lease, work_id, message, context).await?;
        tx.commit().await?;
        Ok(id)
    }
    /// Atomic publisher boundary: caller persists the exact trusted-work record in this transaction.
    pub async fn prepare_message_in(
        tx: &mut Transaction<'_, Postgres>,
        lease: &Lease,
        work_id: i64,
        message: &[u8],
        context: &Value,
    ) -> Result<i64> {
        ensure!(!message.is_empty(), "empty message");
        Self::fence(tx, lease).await?;
        let row = sqlx::query(
            "SELECT account,publication_state FROM journal_work WHERE work_id=$1 FOR UPDATE",
        )
        .bind(work_id)
        .fetch_one(&mut **tx)
        .await?;
        ensure!(
            row.get::<String, _>("account") == lease.account
                && matches!(
                    row.get::<String, _>("publication_state").as_str(),
                    "pending" | "prepared"
                ),
            "work not available to this publisher"
        );
        let hash = digest(message);
        let existing = sqlx::query("SELECT attempt_id,lease_epoch,context FROM publication_attempts WHERE work_id=$1 AND message_sha256=$2").bind(work_id).bind(&hash).fetch_optional(&mut **tx).await?;
        let id = if let Some(row) = existing {
            ensure!(
                row.get::<i64, _>("lease_epoch") == lease.epoch
                    && row.get::<Value, _>("context") == *context,
                "message already prepared under another fence/context"
            );
            row.get("attempt_id")
        } else {
            sqlx::query_scalar("INSERT INTO publication_attempts(work_id,lease_epoch,message,message_sha256,context) VALUES($1,$2,$3,$4,$5) RETURNING attempt_id")
                .bind(work_id).bind(lease.epoch).bind(message).bind(hash).bind(context).fetch_one(&mut **tx).await?
        };
        sqlx::query("UPDATE journal_work SET publication_state='prepared' WHERE work_id=$1")
            .bind(work_id)
            .execute(&mut **tx)
            .await?;
        Self::final_fence(tx, lease).await?;
        Ok(id)
    }
}
