//! Authenticated read-only chain indexing under an explicit pinned RPC trust policy.
//! Transaction signatures authenticate messages. TLS/genesis and corroborating
//! RPCs authenticate the observation source; they are not a consensus light client.
pub mod decode;
pub mod project;
pub mod rpc;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use setl8_common::{decimal, digest};
use setl8_observation::Archive;
use setl8_sdk::DevelopmentConfig;
use setl8_storage::Store;
use sqlx::Row;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub network: String,
    pub cluster: String,
    pub genesis_hash: String,
    pub rpc_endpoints: [String; 2],
    #[serde(with = "decimal")]
    pub checkpoint_slot: i64,
    pub checkpoint_blockhash: String,
    pub purpose: String,
}
impl Policy {
    pub fn sdk(&self) -> Result<DevelopmentConfig> {
        ensure!(
            self.checkpoint_slot >= 0 && !self.network.is_empty() && self.network.len() <= 80,
            "invalid chain policy"
        );
        ensure!(
            self.rpc_endpoints[0] != self.rpc_endpoints[1],
            "two independently selected RPC endpoints required"
        );
        ensure!(reqwest_url(&self.rpc_endpoints[0])?.origin()!=reqwest_url(&self.rpc_endpoints[1])?.origin(),"RPC sources must have distinct origins; operational independence still requires owner review");
        for endpoint in &self.rpc_endpoints {
            let url = reqwest_url(endpoint)?;
            ensure!(
                url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "RPC credentials/URL secrets are unsupported"
            );
            ensure!(
                url.scheme() == "https"
                    || (url.scheme() == "http"
                        && url.host_str() == Some("127.0.0.1")
                        && self.cluster == "localnet"),
                "RPC requires TLS, except explicit local loopback"
            );
        }
        let genesis: [u8; 32] = bs58::decode(&self.genesis_hash)
            .into_vec()?
            .try_into()
            .map_err(|_| anyhow::anyhow!("genesis must be 32 bytes"))?;
        let _: [u8; 32] = bs58::decode(&self.checkpoint_blockhash)
            .into_vec()?
            .try_into()
            .map_err(|_| anyhow::anyhow!("checkpoint hash length"))?;
        Ok(DevelopmentConfig::new(
            "setl8-sdk-dev-v1",
            &self.cluster,
            genesis,
            "9NAdnJ7ySQqPYuPKu6d6wCbcaHHMnzwFT6xEcRfXX2a7".parse()?,
            "2Z6WNsj4hNhKhmK9Cj3sXV5San9VYhh8gwtyvBfpP6ft".parse()?,
        )?)
    }
}
fn reqwest_url(s: &str) -> Result<setl8_observation::Url> {
    Ok(s.parse()?)
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Commitment {
    Confirmed,
    Finalized,
}
impl Commitment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Finalized => "finalized",
        }
    }
}
#[derive(Clone)]
pub struct Indexer {
    pub store: Store,
    pub archive: Archive,
    pub policy: Policy,
}
impl Indexer {
    pub async fn new(store: Store, policy: Policy) -> Result<Self> {
        policy.sdk()?;
        let data = serde_json::to_value(&policy)?;
        sqlx::query(
            "INSERT INTO chain_networks(network,policy) VALUES($1,$2) ON CONFLICT DO NOTHING",
        )
        .bind(&policy.network)
        .bind(&data)
        .execute(store.pool())
        .await?;
        let existing: Value =
            sqlx::query_scalar("SELECT policy FROM chain_networks WHERE network=$1")
                .bind(&policy.network)
                .fetch_one(store.pool())
                .await?;
        ensure!(data == existing, "chain trust policy conflict");
        for level in [Commitment::Confirmed, Commitment::Finalized] {
            sqlx::query("INSERT INTO chain_heads(network,commitment,slot,blockhash) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                .bind(&policy.network).bind(level.as_str()).bind(policy.checkpoint_slot).bind(&policy.checkpoint_blockhash).execute(store.pool()).await?;
        }
        for level in [Commitment::Confirmed, Commitment::Finalized] {
            sqlx::query("INSERT INTO chain_scan_cursors(network,commitment,through_slot) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
                .bind(&policy.network).bind(level.as_str()).bind(policy.checkpoint_slot).execute(store.pool()).await?;
        }
        let archive = Archive::new(store.clone());
        for i in 0..2 {
            archive
                .register(&format!("chain:{}:{i}", policy.network), "chain_rpc", &data)
                .await?;
        }
        Ok(Self {
            store,
            archive,
            policy,
        })
    }
    pub async fn head(&self, level: Commitment) -> Result<(i64, String)> {
        let r = sqlx::query(
            "SELECT slot,blockhash FROM chain_heads WHERE network=$1 AND commitment=$2",
        )
        .bind(&self.policy.network)
        .bind(level.as_str())
        .fetch_one(self.store.pool())
        .await?;
        Ok((r.get("slot"), r.get("blockhash")))
    }
    pub async fn blocked(&self) -> Result<()> {
        let reason: Option<String> =
            sqlx::query_scalar("SELECT blocked_reason FROM chain_networks WHERE network=$1")
                .bind(&self.policy.network)
                .fetch_one(self.store.pool())
                .await?;
        ensure!(reason.is_none(), "chain indexing blocked: {:?}", reason);
        Ok(())
    }
    pub async fn halt(&self, reason: &str, details: Value) -> Result<()> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("UPDATE chain_networks SET blocked_reason=$2 WHERE network=$1")
            .bind(&self.policy.network)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO chain_reconciliation_evidence(network,reason,details) VALUES($1,$2,$3)",
        )
        .bind(&self.policy.network)
        .bind(reason)
        .bind(details)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
/// Private constructor prevents ordinary callers promoting unauthenticated JSON.
pub struct CorroboratedBlock {
    pub(crate) slot: i64,
    pub(crate) level: Commitment,
    pub(crate) body: Value,
    pub(crate) evidence: Value,
}
impl Indexer {
    pub async fn commit_block(&self, block: CorroboratedBlock) -> Result<()> {
        self.blocked().await?;
        let result = self.commit_block_in(&block).await;
        if let Err(error) = &result {
            self.halt(&format!("{error:#}"), block.evidence.clone())
                .await?;
        }
        result
    }
    async fn commit_block_in(&self, block: &CorroboratedBlock) -> Result<()> {
        let effects = decode::decode_block(&self.policy.sdk()?, &block.body)?;
        let hash = block.body["blockhash"]
            .as_str()
            .context("blockhash missing")?;
        let parent = i64::try_from(
            block.body["parentSlot"]
                .as_u64()
                .context("parent slot missing")?,
        )?;
        let previous = block.body["previousBlockhash"]
            .as_str()
            .context("previous blockhash missing")?;
        ensure!(block.slot > parent, "block parent must precede slot");
        let mut tx = self.store.pool().begin().await?;
        let network =
            sqlx::query("SELECT blocked_reason FROM chain_networks WHERE network=$1 FOR UPDATE")
                .bind(&self.policy.network)
                .fetch_one(&mut *tx)
                .await?;
        ensure!(
            network.get::<Option<String>, _>("blocked_reason").is_none(),
            "network already halted"
        );
        let head = sqlx::query(
            "SELECT slot,blockhash FROM chain_heads WHERE network=$1 AND commitment=$2 FOR UPDATE",
        )
        .bind(&self.policy.network)
        .bind(block.level.as_str())
        .fetch_one(&mut *tx)
        .await?;
        let head_slot: i64 = head.get("slot");
        if block.slot <= head_slot {
            let existing=sqlx::query("SELECT s.blockhash,b.payload_sha256 FROM chain_block_status s JOIN chain_blocks b USING(network,slot,blockhash) WHERE network=$1 AND slot=$2 AND state=$3")
                .bind(&self.policy.network).bind(block.slot).bind(if block.level==Commitment::Finalized{"finalized"}else{"observed"}).fetch_optional(&mut *tx).await?;
            let existing = existing.context("historical block missing")?;
            ensure!(
                existing.get::<String, _>("blockhash") == hash
                    && existing.get::<String, _>("payload_sha256")
                        == digest(&serde_json::to_vec(&block.body)?),
                "historical block contradiction requires reconciliation"
            );
            tx.commit().await?;
            return Ok(());
        }
        ensure!(
            parent == head_slot && previous == head.get::<String, _>("blockhash"),
            "block chain gap/parent mismatch"
        );
        let payload_hash = digest(&serde_json::to_vec(&block.body)?);
        sqlx::query("INSERT INTO chain_blocks(network,slot,blockhash,parent_slot,previous_blockhash,payload_sha256,body,evidence) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING")
            .bind(&self.policy.network).bind(block.slot).bind(hash).bind(parent).bind(previous).bind(&payload_hash).bind(&block.body).bind(&block.evidence).execute(&mut *tx).await?;
        let old_hash: String = sqlx::query_scalar(
            "SELECT payload_sha256 FROM chain_blocks WHERE network=$1 AND slot=$2 AND blockhash=$3",
        )
        .bind(&self.policy.network)
        .bind(block.slot)
        .bind(hash)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            old_hash == payload_hash,
            "same blockhash with different payload"
        );
        sqlx::query("UPDATE chain_block_status SET state='orphaned' WHERE network=$1 AND slot=$2 AND state='observed' AND blockhash<>$3")
            .bind(&self.policy.network).bind(block.slot).bind(hash).execute(&mut *tx).await?;
        let state = if block.level == Commitment::Finalized {
            "finalized"
        } else {
            "observed"
        };
        sqlx::query("INSERT INTO chain_block_status(network,slot,blockhash,state) VALUES($1,$2,$3,$4) ON CONFLICT(network,slot,blockhash) DO UPDATE SET state=CASE WHEN chain_block_status.state='finalized' THEN 'finalized' ELSE EXCLUDED.state END")
            .bind(&self.policy.network).bind(block.slot).bind(hash).bind(state).execute(&mut *tx).await?;
        {
            sqlx::query("UPDATE chain_block_status SET state='orphaned' WHERE network=$1 AND slot>$2 AND slot<$3 AND state='observed'").bind(&self.policy.network).bind(parent).bind(block.slot).execute(&mut *tx).await?;
        }
        if block.level == Commitment::Finalized {
            for (index, effect) in effects.iter().enumerate() {
                let index = i32::try_from(index)?;
                project::apply(&mut tx, &self.policy, block.slot, index, effect).await?;
            }
        }
        for (index, effect) in effects.iter().enumerate() {
            sqlx::query("INSERT INTO chain_events(network,slot,blockhash,event_index,event) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
                .bind(&self.policy.network).bind(block.slot).bind(hash).bind(i32::try_from(index)?).bind(serde_json::to_value(effect)?).execute(&mut *tx).await?;
        }
        sqlx::query(
            "UPDATE chain_heads SET slot=$3,blockhash=$4 WHERE network=$1 AND commitment=$2",
        )
        .bind(&self.policy.network)
        .bind(block.level.as_str())
        .bind(block.slot)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
