//! Append-only purchase context/read versions. There is no chain decoder, matcher or runtime constructor here.
use super::{model::*, Page};
use crate::{
    auth::{self, Identity},
    error::{ApiError, ApiResult},
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use setl8_common::digest;
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};
type Tx<'a> = Transaction<'a, Postgres>;

#[derive(Clone)]
pub struct Foundation {
    pub(super) store: Store,
    pub(super) cap: i64,
    pub(super) observed: bool,
    pub(super) evidence_purpose: &'static str,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    scope: String,
    lineage: String,
    revision: i64,
    after: String,
}
impl Foundation {
    async fn write(&self) -> ApiResult<Tx<'_>> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout='1s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT revision FROM purchase_clock WHERE singleton FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
        Ok(tx)
    }
    async fn read(&self) -> ApiResult<Tx<'_>> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }
    async fn room(&self, tx: &mut Tx<'_>, reserve: i64) -> ApiResult<()> {
        // Every evidence-allocating operation holds the clock lock until commit.
        let n:i64=sqlx::query_scalar("SELECT (SELECT count(*) FROM purchase_records)+(SELECT count(*) FROM purchase_requests)+(SELECT count(*) FROM purchase_versions)+(SELECT count(*) FROM purchase_signatures)+(SELECT count(*) FROM purchase_attempt_links)+(SELECT count(*) FROM purchase_observation_keys)").fetch_one(&mut **tx).await?;
        if n + reserve > self.cap {
            return Err(capacity());
        }
        Ok(())
    }
    async fn rate(tx: &mut Tx<'_>, id: &Identity, op: &str) -> ApiResult<()> {
        let n:i32=sqlx::query_scalar("INSERT INTO purchase_rate(wallet,deployment,operation,minute,used) VALUES($1,$2,$3,floor(extract(epoch FROM clock_timestamp())/60)::bigint,1) ON CONFLICT(wallet,deployment,operation) DO UPDATE SET minute=EXCLUDED.minute,used=CASE WHEN purchase_rate.minute=EXCLUDED.minute THEN purchase_rate.used+1 ELSE 1 END RETURNING used")
            .bind(&id.wallet_hex).bind(DEPLOYMENT).bind(op).fetch_one(&mut **tx).await?;
        if n > 10 {
            return Err(ApiError::busy());
        }
        Ok(())
    }
    async fn request(
        tx: &mut Tx<'_>,
        id: &Identity,
        op: &str,
        key: &str,
        hash: &str,
    ) -> ApiResult<Option<String>> {
        let row=sqlx::query("SELECT request_sha256,resource_id FROM purchase_requests WHERE wallet=$1 AND deployment=$2 AND operation=$3 AND request_id=$4")
            .bind(&id.wallet_hex).bind(DEPLOYMENT).bind(op).bind(key).fetch_optional(&mut **tx).await?;
        if let Some(r) = row {
            if r.get::<String, _>("request_sha256") != hash {
                return Err(conflict());
            }
            return Ok(Some(r.get("resource_id")));
        }
        Ok(None)
    }
    async fn bind_request(
        tx: &mut Tx<'_>,
        id: &Identity,
        op: &str,
        key: &str,
        hash: &str,
        resource: &str,
    ) -> ApiResult<()> {
        sqlx::query("INSERT INTO purchase_requests(wallet,deployment,operation,request_id,request_sha256,resource_id) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(&id.wallet_hex).bind(DEPLOYMENT).bind(op).bind(key).bind(hash).bind(resource).execute(&mut **tx).await?;
        Ok(())
    }
    async fn insert_record(
        tx: &mut Tx<'_>,
        id: &Identity,
        kind: &str,
        key: &str,
        v: &Value,
    ) -> ApiResult<()> {
        sqlx::query("INSERT INTO purchase_records(kind,id,wallet,deployment,payload,sha256) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(kind).bind(key).bind(&id.wallet_hex).bind(DEPLOYMENT).bind(v).bind(hash(v)?).execute(&mut **tx).await?;
        Ok(())
    }
    async fn record_in(tx: &mut Tx<'_>, id: &Identity, kind: &str, key: &str) -> ApiResult<Value> {
        let r=sqlx::query("SELECT payload,sha256 FROM purchase_records WHERE id=$1 AND kind=$2 AND wallet=$3 AND deployment=$4")
            .bind(key).bind(kind).bind(&id.wallet_hex).bind(DEPLOYMENT).fetch_optional(&mut **tx).await?.ok_or_else(ApiError::missing)?;
        checked(r)
    }
    pub async fn record(&self, id: &Identity, kind: &str, key: &str) -> ApiResult<Value> {
        let mut tx = self.read().await?;
        Self::record_in(&mut tx, id, kind, key).await
    }
    pub(crate) async fn version(
        tx: &mut Tx<'_>,
        wallet: &str,
        kind: &str,
        entity: &str,
        v: &Value,
    ) -> ApiResult<i64> {
        let rev: i64 = sqlx::query_scalar(
            "UPDATE purchase_clock SET revision=revision+1 WHERE singleton RETURNING revision",
        )
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query("INSERT INTO purchase_versions(revision,kind,entity,wallet,deployment,payload,sha256) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(rev).bind(kind).bind(entity).bind(wallet).bind(DEPLOYMENT).bind(v).bind(hash(v)?).execute(&mut **tx).await?;
        Ok(rev)
    }
    async fn latest(tx: &mut Tx<'_>, id: &Identity, kind: &str, key: &str) -> ApiResult<Value> {
        let r=sqlx::query("SELECT payload,sha256 FROM purchase_versions WHERE wallet=$1 AND deployment=$2 AND kind=$3 AND entity=$4 ORDER BY revision DESC LIMIT 1")
            .bind(&id.wallet_hex).bind(DEPLOYMENT).bind(kind).bind(key).fetch_optional(&mut **tx).await?.ok_or_else(ApiError::missing)?;
        checked(r)
    }
    async fn canonical(tx: &mut Tx<'_>, id: &Identity, key: &str) -> ApiResult<String> {
        Self::record_in(tx, id, "attempt", key).await?;
        Ok(sqlx::query_scalar(
            "SELECT canonical_id FROM purchase_attempt_links WHERE attempt_id=$1",
        )
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or_else(|| key.to_owned()))
    }
    pub async fn purchase(&self, id: &Identity, key: &str) -> ApiResult<Value> {
        let mut tx = self.read().await?;
        let key = Self::canonical(&mut tx, id, key).await?;
        Self::latest(&mut tx, id, "purchase", &key).await
    }
    async fn catalog_in(tx: &mut Tx<'_>, id: &Identity, observed: bool) -> ApiResult<Value> {
        if observed {
            return Ok(json!({"deployment":super::observed::deployment_ref()}));
        }
        // This table exists only in the explicitly guarded synthetic fixture installation.
        let r = sqlx::query("SELECT payload,sha256 FROM purchase_fixture_catalog WHERE wallet=$1")
            .bind(&id.wallet_hex)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "purchase_fixture_unavailable",
                "Synthetic catalogue unavailable",
            ))?;
        checked(r)
    }
    pub async fn catalog(&self, id: &Identity) -> ApiResult<Value> {
        if self.observed {
            return Err(super::observed::preparation_disabled());
        }
        let mut tx = self.read().await?;
        let mut v = Self::catalog_in(&mut tx, id, self.observed).await?;
        v.as_object_mut()
            .ok_or_else(ApiError::invalid)?
            .remove("fixture_context");
        Ok(v)
    }
    pub async fn quote(&self, id: &Identity, q: &QuoteRequest) -> ApiResult<(Value, bool)> {
        if self.observed {
            return Err(super::observed::preparation_disabled());
        }
        let request_hash = hash(&serde_json::to_value(q).map_err(|_| ApiError::invalid())?)?;
        let mut tx = self.write().await?;
        Self::rate(&mut tx, id, "quote").await?;
        if let Some(key) = Self::request(&mut tx, id, "quote", &q.request_id, &request_hash).await?
        {
            let v = Self::record_in(&mut tx, id, "quote", &key).await?;
            tx.commit().await?;
            return Ok((v, true));
        }
        self.room(&mut tx, 2).await?;
        let catalog = Self::catalog_in(&mut tx, id, self.observed).await?;
        let offer = catalog["offers"]
            .as_array()
            .and_then(|a| {
                a.iter().find(|o| {
                    o["tier_index"] == q.tier_index && o["charge"]["mint"]["address"] == q.mint
                })
            })
            .ok_or_else(ApiError::invalid)?;
        let price = decimal(
            offer["charge"]["tier_price_atoms"]
                .as_str()
                .ok_or_else(ApiError::invalid)?,
        )?;
        let bps = u16::try_from(decimal(
            offer["charge"]["purchase_fee_bps"]
                .as_str()
                .ok_or_else(ApiError::invalid)?,
        )?)
        .map_err(|_| ApiError::invalid())?;
        let (fee, total) = charge(price, bps)?;
        let key = auth::random_hex()?;
        let now = now(&mut tx).await?;
        let context = &catalog["fixture_context"];
        let mut v = json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":"synthetic_test","quote_id":key,"request_id":q.request_id,"wallet":id.wallet,"deployment":catalog["deployment"],"snapshot":catalog["snapshot"],"offer":offer,"created_unix_ns":now.to_string(),"refresh_required_at_unix_ns":(now+30_000_000_000).to_string(),"reservation":false,"sol_costs":{"basis":"not_estimated_without_exact_transaction_message","network_fee_lamports":null,"priority_fee_lamports":null,"account_rent_lamports":null}});
        for name in [
            "wallet_profile_address",
            "wallet_profile_state",
            "next_challenge_id",
            "expected_account",
            "expected_account_address",
            "payment_accounts",
        ] {
            v[name] = context[name].clone();
        }
        v["offer"]["charge"]["purchase_fee_atoms"] = json!(fee.to_string());
        v["offer"]["charge"]["total_token_debit_atoms"] = json!(total.to_string());
        Self::insert_record(&mut tx, id, "quote", &key, &v).await?;
        Self::bind_request(&mut tx, id, "quote", &q.request_id, &request_hash, &key).await?;
        tx.commit().await?;
        Ok((v, false))
    }
    pub async fn prepare(&self, id: &Identity, q: &AttemptRequest) -> ApiResult<(Value, bool)> {
        if self.observed {
            return Err(super::observed::preparation_disabled());
        }
        let mut tx = self.write().await?;
        Self::rate(&mut tx, id, "prepare").await?;
        let request_hash = hash(&serde_json::to_value(q).map_err(|_| ApiError::invalid())?)?;
        if let Some(key) =
            Self::request(&mut tx, id, "prepare", &q.request_id, &request_hash).await?
        {
            let key = Self::canonical(&mut tx, id, &key).await?;
            let out = Self::latest(&mut tx, id, "purchase", &key).await?;
            tx.commit().await?;
            return Ok((out, true));
        }
        let quote = Self::record_in(&mut tx, id, "quote", &q.quote_id).await?;
        if quote["expected_account"] != q.expected_account {
            return Err(conflict());
        }
        // Refresh is a client prepare prerequisite, but known landed payments can always be reported against old attempts.
        let t = now(&mut tx).await?;
        if decimal(
            quote["refresh_required_at_unix_ns"]
                .as_str()
                .ok_or_else(ApiError::invalid)?,
        )? < t
        {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "quote_refresh_required",
                "Refresh quote before preparing new signing context",
            ));
        }
        self.room(&mut tx, 3).await?;
        let key = auth::random_hex()?;
        let context = json!({"quote_id":q.quote_id,"expected_account":q.expected_account,"message_sha256":q.message_sha256,"recent_blockhash":q.recent_blockhash,"last_valid_block_height":q.last_valid_block_height});
        let mut out = json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":"synthetic_test","purchase_id":key,"request_id":q.request_id,"wallet":id.wallet,"deployment":quote["deployment"],"quote_id":q.quote_id,"transaction_signature":null,"expected_account":q.expected_account,"expected_message_sha256":q.message_sha256,"recent_blockhash":q.recent_blockhash,"last_valid_block_height":q.last_valid_block_height,"recovery":{"action":"reconcile_before_repayment","unreported_signature_known":false},"submission":{"state":"prepared","basis":"client_report","reported_unix_ns":t.to_string()},"chain":{"state":"unknown","commitment":null,"slot":null,"blockhash":null,"transaction_error_code":null,"message_sha256":null,"evidence_ref":null},"verification":{"state":"pending","reasons":["purchase_matcher_unavailable"],"actual_charge":null,"quote_match":"not_checked"},"indexing":{"state":"not_started","finalized_scanned_through_slot":null,"ownership_origin_ref":null,"blocked_reasons":[]},"updated_unix_ns":t.to_string(),"poll_after_ms":"2000"});
        // Store exact public context separately from every status version.
        let record = json!({"context":context,"status":out});
        Self::insert_record(&mut tx, id, "attempt", &key, &record).await?;
        out["updated_unix_ns"] = json!(t.to_string());
        Self::version(&mut tx, &id.wallet_hex, "purchase", &key, &out).await?;
        Self::bind_request(&mut tx, id, "prepare", &q.request_id, &request_hash, &key).await?;
        tx.commit().await?;
        Ok((out, false))
    }
    pub async fn report(&self, id: &Identity, q: &ReportRequest) -> ApiResult<(Value, bool)> {
        let mut tx = self.write().await?;
        Self::rate(&mut tx, id, "report").await?;
        let request_hash = hash(&serde_json::to_value(q).map_err(|_| ApiError::invalid())?)?;
        if let Some(key) =
            Self::request(&mut tx, id, "report", &q.request_id, &request_hash).await?
        {
            let out = Self::latest(&mut tx, id, "purchase", &key).await?;
            tx.commit().await?;
            return Ok((out, true));
        }
        let record = Self::record_in(&mut tx, id, "attempt", &q.attempt_id).await?;
        let context = &record["context"];
        if context["quote_id"] != q.quote_id
            || context["message_sha256"] != q.message_sha256
            || context["expected_account"] != q.expected_account
        {
            return Err(conflict());
        }
        let context_hash = hash(context)?;
        let sig=sqlx::query("SELECT wallet,context_sha256,purchase_id FROM purchase_signatures WHERE deployment=$1 AND signature=$2").bind(DEPLOYMENT).bind(&q.transaction_signature).fetch_optional(&mut *tx).await?;
        let (key, duplicate) = if let Some(r) = sig {
            if r.get::<String, _>("wallet") != id.wallet_hex {
                return Err(ApiError::missing());
            }
            if r.get::<String, _>("context_sha256") != context_hash {
                return Err(conflict());
            }
            (r.get::<String, _>("purchase_id"), true)
        } else {
            let existing = Self::canonical(&mut tx, id, &q.attempt_id).await?;
            let current = Self::latest(&mut tx, id, "purchase", &existing).await?;
            if !current["transaction_signature"].is_null() {
                return Err(conflict());
            }
            (q.attempt_id.clone(), false)
        };
        self.room(&mut tx, 4).await?;
        let linked = Self::canonical(&mut tx, id, &q.attempt_id).await?;
        if linked != q.attempt_id && linked != key {
            return Err(conflict());
        }
        if key != q.attempt_id && linked == q.attempt_id {
            let current = Self::latest(&mut tx, id, "purchase", &q.attempt_id).await?;
            if !current["transaction_signature"].is_null() {
                return Err(conflict());
            }
            sqlx::query(
                "INSERT INTO purchase_attempt_links(attempt_id,canonical_id) VALUES($1,$2)",
            )
            .bind(&q.attempt_id)
            .bind(&key)
            .execute(&mut *tx)
            .await?;
            // Version the alias so old cutoffs retain the original prepared card,
            // while fresh lists show only the canonical purchase identity.
            Self::version(
                &mut tx,
                &id.wallet_hex,
                "purchase",
                &q.attempt_id,
                &json!({"alias_of":key}),
            )
            .await?;
        }
        let mut out = Self::latest(&mut tx, id, "purchase", &key).await?;
        if !duplicate {
            sqlx::query("INSERT INTO purchase_signatures(deployment,signature,wallet,context_sha256,purchase_id) VALUES($1,$2,$3,$4,$5)").bind(DEPLOYMENT).bind(&q.transaction_signature).bind(&id.wallet_hex).bind(&context_hash).bind(&key).execute(&mut *tx).await?;
            out["transaction_signature"] = json!(q.transaction_signature);
            out["submission"]["state"] = json!("submitted");
            let reported_at = now(&mut tx).await?.to_string();
            out["submission"]["reported_unix_ns"] = json!(reported_at);
            out["updated_unix_ns"] = json!(reported_at);
            Self::version(&mut tx, &id.wallet_hex, "purchase", &key, &out).await?;
        }
        Self::bind_request(&mut tx, id, "report", &q.request_id, &request_hash, &key).await?;
        tx.commit().await?;
        Ok((out, duplicate))
    }
    pub async fn uncertain(
        &self,
        id: &Identity,
        key: &str,
        q: &UncertainRequest,
    ) -> ApiResult<(Value, bool)> {
        let mut tx = self.write().await?;
        Self::rate(&mut tx, id, "uncertain").await?;
        let op = format!("uncertain:{key}");
        let request_hash = hash(&json!({"attempt_id":key,"request_id":q.request_id}))?;
        if let Some(resource) =
            Self::request(&mut tx, id, &op, &q.request_id, &request_hash).await?
        {
            let key = Self::canonical(&mut tx, id, &resource).await?;
            let out = Self::latest(&mut tx, id, "purchase", &key).await?;
            tx.commit().await?;
            return Ok((out, true));
        }
        let resource = Self::canonical(&mut tx, id, key).await?;
        let mut out = Self::latest(&mut tx, id, "purchase", &resource).await?;
        self.room(&mut tx, 2).await?;
        if out["transaction_signature"].is_null() {
            out["submission"]["state"] = json!("unknown");
            let reported_at = now(&mut tx).await?.to_string();
            out["submission"]["reported_unix_ns"] = json!(reported_at);
            out["updated_unix_ns"] = json!(reported_at);
            Self::version(&mut tx, &id.wallet_hex, "purchase", &resource, &out).await?;
        }
        Self::bind_request(&mut tx, id, &op, &q.request_id, &request_hash, key).await?;
        tx.commit().await?;
        Ok((out, false))
    }
    pub async fn page(&self, id: &Identity, q: &Page, kind: &str) -> ApiResult<Value> {
        let limit = decimal(q.limit.as_deref().unwrap_or("25"))?;
        if !(1..=100).contains(&limit) {
            return Err(ApiError::invalid());
        }
        let mut tx = self.read().await?;
        let clock = sqlx::query("SELECT lineage,revision FROM purchase_clock WHERE singleton")
            .fetch_one(&mut *tx)
            .await?;
        let lineage: String = clock.get("lineage");
        let revision: i64 = clock.get("revision");
        let catalog = Self::catalog_in(&mut tx, id, self.observed).await?;
        let scope = hash(&json!([
            id.wallet_hex,
            DEPLOYMENT,
            kind,
            catalog["deployment"]
        ]))?;
        let c = if let Some(raw) = &q.cursor {
            if raw.len() > 2048 {
                return Err(ApiError::invalid());
            }
            let c: Cursor =
                serde_json::from_slice(&hex::decode(raw).map_err(|_| ApiError::invalid())?)
                    .map_err(|_| ApiError::invalid())?;
            if c.scope != scope
                || c.revision < 0
                || (!c.after.is_empty() && hex_id(&c.after).is_err())
            {
                return Err(ApiError::invalid());
            }
            if c.lineage != lineage {
                return Err(ApiError::resync());
            }
            if c.revision > revision {
                return Err(ApiError(
                    StatusCode::CONFLICT,
                    "purchase_cutoff_ahead",
                    "Cursor ahead of retained purchase history",
                ));
            }
            c
        } else {
            Cursor {
                scope,
                lineage,
                revision,
                after: String::new(),
            }
        };
        let observed_ns:Option<String>=sqlx::query_scalar("SELECT COALESCE((SELECT recorded_ns::text FROM purchase_versions WHERE revision=$1),(SELECT created_ns::text FROM purchase_clock WHERE singleton AND $1=0))")
            .bind(c.revision).fetch_one(&mut *tx).await?;
        let observed_ns = observed_ns.ok_or_else(ApiError::resync)?;
        let rows=sqlx::query("SELECT entity,payload,sha256 FROM (SELECT DISTINCT ON(entity) entity,payload,sha256 FROM purchase_versions WHERE wallet=$1 AND deployment=$2 AND kind=$3 AND revision<=$4 AND entity>$5 ORDER BY entity,revision DESC) v WHERE NOT(payload ? 'alias_of') ORDER BY entity LIMIT $6")
            .bind(&id.wallet_hex).bind(DEPLOYMENT).bind(kind).bind(c.revision).bind(&c.after).bind((limit+1) as i64).fetch_all(&mut *tx).await?;
        let mut values = Vec::new();
        for r in rows {
            let entity = r.get::<String, _>("entity");
            let value = checked(r)?;
            values.push((
                entity,
                if kind == "ownership" {
                    super::dto::owned(value)?
                } else {
                    value
                },
            ));
        }
        let more = values.len() > limit as usize;
        values.truncate(limit as usize);
        let next = if more {
            Some(hex::encode(
                serde_json::to_vec(&Cursor {
                    after: values.last().unwrap().0.clone(),
                    ..c.clone()
                })
                .map_err(|_| ApiError::invalid())?,
            ))
        } else {
            None
        };
        let coverage = Self::coverage(&mut tx, id, c.revision).await?;
        Ok(
            json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":self.evidence_purpose,"deployment":catalog["deployment"],"wallet":id.wallet,"rows":values.into_iter().map(|x|x.1).collect::<Vec<_>>(),"next_cursor":next,"has_more":more,"read_cutoff":{"lineage":c.lineage,"revision":c.revision.to_string(),"observed_unix_ns":observed_ns},"coverage":coverage,"refresh_after_ms":"2000"}),
        )
    }
    async fn coverage(tx: &mut Tx<'_>, id: &Identity, rev: i64) -> ApiResult<Value> {
        let r=sqlx::query("SELECT payload,sha256 FROM purchase_versions WHERE wallet=$1 AND deployment=$2 AND kind='coverage' AND revision<=$3 ORDER BY revision DESC LIMIT 1").bind(&id.wallet_hex).bind(DEPLOYMENT).bind(rev).fetch_optional(&mut **tx).await?;
        match r {
            Some(r) => checked(r),
            None => Ok(
                json!({"discovery":"partial","finalized_scanned_through_slot":null,"missing_history":true,"blocked_reasons":["chain_observer_unavailable"]}),
            ),
        }
    }
    pub async fn ownership(&self, id: &Identity, key: &str) -> ApiResult<Value> {
        let mut tx = self.read().await?;
        let row = super::dto::owned(Self::latest(&mut tx, id, "ownership", key).await?)?;
        let catalog = Self::catalog_in(&mut tx, id, self.observed).await?;
        let rev: i64 = sqlx::query_scalar("SELECT revision FROM purchase_clock WHERE singleton")
            .fetch_one(&mut *tx)
            .await?;
        Ok(
            json!({"api_version":"1","purchase_version":"1","format":FORMAT,"evidence_purpose":self.evidence_purpose,"deployment":catalog["deployment"],"wallet":id.wallet,"row":row,"coverage":Self::coverage(&mut tx,id,rev).await?,"read_at_unix_ns":now(&mut tx).await?.to_string()}),
        )
    }
    #[cfg(feature = "purchase-fixture")]
    pub(super) async fn fixture_version(
        &self,
        wallet: &str,
        kind: &str,
        key: &str,
        observation_key: &str,
        payload: &Value,
    ) -> ApiResult<()> {
        if observation_key.is_empty() || observation_key.len() > 191 {
            return Err(ApiError::invalid());
        }
        let mut tx = self.write().await?;
        let payload_hash = hash(payload)?;
        if let Some(r)=sqlx::query("SELECT entity,payload_sha256 FROM purchase_observation_keys WHERE wallet=$1 AND deployment=$2 AND kind=$3 AND observation_key=$4")
            .bind(wallet).bind(DEPLOYMENT).bind(kind).bind(observation_key).fetch_optional(&mut *tx).await? {
            if r.get::<String,_>("entity")!=key || r.get::<String,_>("payload_sha256")!=payload_hash {return Err(conflict());}
            tx.commit().await?;return Ok(());
        }
        self.room(&mut tx, 2).await?;
        let revision = Self::version(&mut tx, wallet, kind, key, payload).await?;
        sqlx::query("INSERT INTO purchase_observation_keys(wallet,deployment,kind,observation_key,entity,payload_sha256,revision) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(wallet).bind(DEPLOYMENT).bind(kind).bind(observation_key).bind(key).bind(payload_hash).bind(revision).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}
fn hash(v: &Value) -> ApiResult<String> {
    Ok(digest(
        &serde_json::to_vec(v).map_err(|_| ApiError::invalid())?,
    ))
}
fn checked(r: sqlx::postgres::PgRow) -> ApiResult<Value> {
    let v: Value = r.get("payload");
    if hash(&v)? != r.get::<String, _>("sha256") {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "purchase_evidence_mismatch",
            "Immutable purchase evidence hash mismatch",
        ));
    }
    Ok(v)
}
async fn now(tx: &mut Tx<'_>) -> ApiResult<u64> {
    let t: String = sqlx::query_scalar(
        "SELECT floor(extract(epoch FROM clock_timestamp())*1000000000)::numeric::text",
    )
    .fetch_one(&mut **tx)
    .await?;
    decimal(&t)
}
