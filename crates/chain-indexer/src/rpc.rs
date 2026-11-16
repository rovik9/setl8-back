//! Only read RPCs are available. No submit/signing method exists.
use crate::{Commitment, CorroboratedBlock, Indexer};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use setl8_observation::{http_capture, http_client, now_ns, successful_json, Recorded};

pub struct Session {
    indexer: Indexer,
    client: setl8_observation::HttpClient,
    generations: [i64; 2],
    counter: u64,
}
impl Session {
    pub async fn open(indexer: Indexer) -> Result<Self> {
        indexer.blocked().await?;
        let client = http_client()?;
        let generations = [
            indexer
                .archive
                .begin_session(&format!("chain:{}:0", indexer.policy.network), now_ns()?)
                .await?,
            indexer
                .archive
                .begin_session(&format!("chain:{}:1", indexer.policy.network), now_ns()?)
                .await?,
        ];
        let mut session = Self {
            indexer,
            client,
            generations,
            counter: 0,
        };
        for i in 0..2 {
            let record = session.call(i, "getGenesisHash", json!([])).await?;
            let result = rpc_result(&record)?;
            if result != session.indexer.policy.genesis_hash {
                session.indexer.halt("RPC genesis identity mismatch",json!({"provider":i,"capture_seq":record.seq.to_string(),"raw_sha256":record.capture.body_sha256})).await?;
                anyhow::bail!("RPC genesis identity mismatch");
            }
        }
        Ok(session)
    }
    async fn call(&mut self, provider: usize, method: &str, params: Value) -> Result<Recorded> {
        ensure!(
            ["getGenesisHash", "getSlot", "getBlocks", "getBlock"].contains(&method),
            "non-read RPC forbidden"
        );
        self.counter = self
            .counter
            .checked_add(1)
            .context("RPC request counter exhausted")?;
        let id = format!("{}:{}", self.generations[provider], self.counter);
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let (capture, body) = http_capture(
            &self.client,
            &self.indexer.policy.rpc_endpoints[provider],
            Some(request),
        )
        .await?;
        let stream = format!("chain:{}:{provider}", self.indexer.policy.network);
        let seq = self
            .indexer
            .archive
            .record(&stream, &id, &capture, &body)
            .await?;
        self.indexer.archive.get(&stream, seq).await
    }
    async fn pair(&mut self, method: &str, params: Value) -> Result<([Recorded; 2], Value)> {
        let a = self.call(0, method, params.clone()).await?;
        let b = self.call(1, method, params).await?;
        let x = rpc_result(&a)?;
        let y = rpc_result(&b)?;
        if x != y {
            sqlx::query("INSERT INTO chain_reconciliation_evidence(network,reason,details) VALUES($1,'RPC corroboration mismatch',$2)")
                .bind(&self.indexer.policy.network).bind(json!({"method":method,"captures":[a.seq.to_string(),b.seq.to_string()],"hashes":[a.capture.body_sha256,b.capture.body_sha256]})).execute(self.indexer.store.pool()).await?;
            anyhow::bail!("RPC corroboration mismatch; raw captures retained; no cursor advance");
        }
        Ok(([a, b], x))
    }
    pub async fn fetch_block(&mut self, slot: i64, level: Commitment) -> Result<CorroboratedBlock> {
        ensure!(slot >= 0, "negative slot");
        let (records,body)=self.pair("getBlock",json!([slot,{"commitment":level.as_str(),"encoding":"base64","transactionDetails":"full","maxSupportedTransactionVersion":0,"rewards":false}])).await?;
        ensure!(!body.is_null(), "block unavailable; no cursor advance");
        Ok(CorroboratedBlock {
            slot,
            level,
            body,
            evidence: json!({"policy":self.indexer.policy,"rpc_captures":[{"provider":0,"capture_seq":records[0].seq.to_string(),"raw_sha256":records[0].capture.body_sha256},{"provider":1,"capture_seq":records[1].seq.to_string(),"raw_sha256":records[1].capture.body_sha256}],"authentication":"TLS-or-loopback + exact pinned genesis + two configured RPC agreement + transaction signatures; not a light-client finality proof"}),
        })
    }
    pub async fn sync_once(&mut self) -> Result<Value> {
        self.indexer.blocked().await?;
        let mut finalized = 0;
        let mut observed = 0;
        for level in [Commitment::Finalized, Commitment::Confirmed] {
            if level == Commitment::Confirmed {
                // Re-enumerate provisional history from the finalized anchor each
                // pass. Replaced versions remain archived as orphaned evidence.
                sqlx::query("UPDATE chain_heads c SET slot=f.slot,blockhash=f.blockhash FROM chain_heads f WHERE c.network=$1 AND f.network=c.network AND c.commitment='confirmed' AND f.commitment='finalized'")
                    .bind(&self.indexer.policy.network).execute(self.indexer.store.pool()).await?;
                sqlx::query("UPDATE chain_scan_cursors c SET through_slot=f.through_slot FROM chain_scan_cursors f WHERE c.network=$1 AND f.network=c.network AND c.commitment='confirmed' AND f.commitment='finalized'")
                    .bind(&self.indexer.policy.network).execute(self.indexer.store.pool()).await?;
            }
            let head: i64 = sqlx::query_scalar(
                "SELECT through_slot FROM chain_scan_cursors WHERE network=$1 AND commitment=$2",
            )
            .bind(&self.indexer.policy.network)
            .bind(level.as_str())
            .fetch_one(self.indexer.store.pool())
            .await?;
            let a = self
                .call(0, "getSlot", json!([{"commitment":level.as_str()}]))
                .await?;
            let b = self
                .call(1, "getSlot", json!([{"commitment":level.as_str()}]))
                .await?;
            let tip = rpc_result(&a)?
                .as_u64()
                .context("RPC slot")?
                .min(rpc_result(&b)?.as_u64().context("RPC slot")?);
            let end = i64::try_from(tip)?.min(head.checked_add(500).context("slot overflow")?);
            if end <= head {
                continue;
            }
            let (page_records, slots) = self
                .pair(
                    "getBlocks",
                    json!([head+1,end,{"commitment":level.as_str()}]),
                )
                .await?;
            let mut last = head;
            for slot in slots.as_array().context("getBlocks array")? {
                let slot = i64::try_from(slot.as_u64().context("block slot")?)?;
                ensure!(slot > last && slot <= end, "invalid block enumeration");
                last = slot;
                let block = self.fetch_block(slot, level).await?;
                self.indexer.commit_block(block).await?;
                match level {
                    Commitment::Confirmed => observed += 1,
                    Commitment::Finalized => finalized += 1,
                }
            }
            let mut tx = self.indexer.store.pool().begin().await?;
            sqlx::query("INSERT INTO chain_scan_pages(network,commitment,from_slot,through_slot,slots,evidence) VALUES($1,$2,$3,$4,$5,$6)")
                .bind(&self.indexer.policy.network).bind(level.as_str()).bind(head+1).bind(end).bind(&slots)
                .bind(json!({"raw_captures":[{"provider":0,"seq":page_records[0].seq.to_string(),"sha256":page_records[0].capture.body_sha256},{"provider":1,"seq":page_records[1].seq.to_string(),"sha256":page_records[1].capture.body_sha256}]})).execute(&mut *tx).await?;
            if level == Commitment::Finalized {
                sqlx::query("UPDATE chain_block_status SET state='orphaned' WHERE network=$1 AND slot>$2 AND slot<=$3 AND state='observed'").bind(&self.indexer.policy.network).bind(head).bind(end).execute(&mut *tx).await?;
            }
            let changed=sqlx::query("UPDATE chain_scan_cursors SET through_slot=$3 WHERE network=$1 AND commitment=$2 AND through_slot=$4").bind(&self.indexer.policy.network).bind(level.as_str()).bind(end).bind(head).execute(&mut *tx).await?;
            ensure!(
                changed.rows_affected() == 1,
                "scan cursor moved concurrently; retry from persisted state"
            );
            tx.commit().await?;
        }
        Ok(
            json!({"finalized_blocks":finalized,"observed_blocks":observed,"finalized_head":self.indexer.head(Commitment::Finalized).await?.0.to_string(),"observed_head":self.indexer.head(Commitment::Confirmed).await?.0.to_string(),"deployment_verified":false}),
        )
    }
}
fn rpc_result(record: &Recorded) -> Result<Value> {
    let body = successful_json(record)?;
    ensure!(
        body["jsonrpc"] == "2.0" && body["id"] == record.capture.request["id"],
        "RPC response envelope mismatch"
    );
    ensure!(
        body.get("error").is_none() && body.get("result").is_some(),
        "RPC returned error/incomplete response"
    );
    Ok(body["result"].clone())
}
