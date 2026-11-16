//! Stream ownership uses database time and is checked under the stream lock.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use setl8_storage::Store;
use sqlx::{Postgres, Row, Transaction};

#[derive(Clone, Debug)]
pub struct Fence {
    pub run_id: String,
    pub holder: String,
    pub epoch: i64,
    pub max_backlog: i64,
}

/// Caller must hold observation_streams FOR UPDATE, including for legacy writes.
pub async fn check(
    tx: &mut Transaction<'_, Postgres>,
    stream: &str,
    fence: Option<&Fence>,
) -> Result<()> {
    let owner = sqlx::query("SELECT run_id,holder,epoch,lease_until>clock_timestamp() AS active FROM recorder_owners WHERE stream=$1 FOR UPDATE")
        .bind(stream).fetch_optional(&mut **tx).await?;
    let valid = match (fence, owner) {
        (None, None) => true,
        (None, Some(r)) => !r.get::<bool, _>("active"),
        (Some(f), Some(r)) => {
            r.get::<bool, _>("active")
                && r.get::<String, _>("run_id") == f.run_id
                && r.get::<String, _>("holder") == f.holder
                && r.get::<i64, _>("epoch") == f.epoch
        }
        _ => false,
    };
    ensure!(valid, "recorder ownership fence rejected");
    Ok(())
}
pub async fn acquire(
    store: &Store,
    run: &str,
    stream: &str,
    config: &Value,
    holder: &str,
    ttl_ms: i64,
    max_backlog: i64,
) -> Result<Fence> {
    ensure!(
        !run.is_empty() && run.len() <= 80 && (1000..=120000).contains(&ttl_ms),
        "invalid recorder identity/lease"
    );
    let mut tx = store.pool().begin().await?;
    sqlx::query("SELECT stream FROM observation_streams WHERE stream=$1 FOR UPDATE")
        .bind(stream)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO recorder_runs(run_id,stream,config,state) VALUES($1,$2,$3,'running') ON CONFLICT DO NOTHING").bind(run).bind(stream).bind(config).execute(&mut *tx).await?;
    let r = sqlx::query("SELECT stream,config FROM recorder_runs WHERE run_id=$1 FOR UPDATE")
        .bind(run)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        r.get::<String, _>("stream") == stream && r.get::<Value, _>("config") == *config,
        "recording run configuration conflict"
    );
    let old=sqlx::query("SELECT epoch,lease_until>clock_timestamp() AS active FROM recorder_owners WHERE stream=$1 FOR UPDATE").bind(stream).fetch_optional(&mut *tx).await?;
    ensure!(
        !old.as_ref().is_some_and(|r| r.get::<bool, _>("active")),
        "recording stream already owned; wait for release or expiry"
    );
    let epoch = old
        .map(|r| r.get::<i64, _>("epoch"))
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("epoch overflow"))?;
    sqlx::query("UPDATE recorder_episodes SET state='expired',ended_at=clock_timestamp() WHERE stream=$1 AND state='running'").bind(stream).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO recorder_owners(stream,run_id,holder,epoch,lease_until) VALUES($1,$2,$3,$4,clock_timestamp()+$5*interval '1 millisecond') ON CONFLICT(stream) DO UPDATE SET run_id=$2,holder=$3,epoch=$4,lease_until=clock_timestamp()+$5*interval '1 millisecond'").bind(stream).bind(run).bind(holder).bind(epoch).bind(ttl_ms).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO recorder_episodes(stream,epoch,run_id,holder,state) VALUES($1,$2,$3,$4,'running')").bind(stream).bind(epoch).bind(run).bind(holder).execute(&mut *tx).await?;
    sqlx::query("UPDATE recorder_runs SET state='running',stop_requested=false,last_error=NULL WHERE run_id=$1").bind(run).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO recorder_events(run_id,epoch,kind,details) VALUES($1,$2,'ownership_acquired',$3)").bind(run).bind(epoch).bind(json!({"holder":holder,"takeover":epoch>1,"coverage":"unknown_until_captures"})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Fence {
        run_id: run.into(),
        holder: holder.into(),
        epoch,
        max_backlog,
    })
}
pub async fn renew(store: &Store, stream: &str, f: &Fence, ttl_ms: i64) -> Result<bool> {
    let n=sqlx::query("UPDATE recorder_owners SET lease_until=clock_timestamp()+$5*interval '1 millisecond' WHERE stream=$1 AND run_id=$2 AND holder=$3 AND epoch=$4 AND lease_until>clock_timestamp()")
        .bind(stream).bind(&f.run_id).bind(&f.holder).bind(f.epoch).bind(ttl_ms).execute(store.pool()).await?;
    ensure!(n.rows_affected() == 1, "recorder ownership lost");
    sqlx::query("INSERT INTO recorder_progress_samples(run_id,epoch,capture_cursor,normalization_cursor,recorded_ns) SELECT $1,$2,next_seq-1,normalized_through,trunc(extract(epoch FROM clock_timestamp())*1000000000) FROM observation_streams WHERE stream=$3")
        .bind(&f.run_id).bind(f.epoch).bind(stream).execute(store.pool()).await?;
    Ok(
        sqlx::query_scalar("SELECT stop_requested FROM recorder_runs WHERE run_id=$1")
            .bind(&f.run_id)
            .fetch_one(store.pool())
            .await?,
    )
}
pub async fn finish(
    store: &Store,
    stream: &str,
    f: &Fence,
    state: &str,
    reason: &str,
) -> Result<()> {
    ensure!(
        matches!(state, "stopped" | "blocked"),
        "invalid finish state"
    );
    let mut tx = store.pool().begin().await?;
    sqlx::query("SELECT stream FROM observation_streams WHERE stream=$1 FOR UPDATE")
        .bind(stream)
        .fetch_one(&mut *tx)
        .await?;
    check(&mut tx, stream, Some(f)).await?;
    sqlx::query("UPDATE recorder_runs SET state=$2,last_error=$3 WHERE run_id=$1")
        .bind(&f.run_id)
        .bind(state)
        .bind(if state == "blocked" {
            Some(reason)
        } else {
            None
        })
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE recorder_episodes SET state=$3,ended_at=clock_timestamp() WHERE stream=$1 AND epoch=$2").bind(stream).bind(f.epoch).bind(state).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE recorder_owners SET lease_until=clock_timestamp() WHERE stream=$1 AND epoch=$2",
    )
    .bind(stream)
    .bind(f.epoch)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO recorder_events(run_id,epoch,kind,details) VALUES($1,$2,$3,$4)")
        .bind(&f.run_id)
        .bind(f.epoch)
        .bind(state)
        .bind(json!({"reason":reason}))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
pub async fn event(store: &Store, f: &Fence, kind: &str, details: Value) -> Result<()> {
    local_event(&f.run_id, f.epoch, kind, details.clone())?;
    sqlx::query("INSERT INTO recorder_events(run_id,epoch,kind,details) VALUES($1,$2,$3,$4)")
        .bind(&f.run_id)
        .bind(f.epoch)
        .bind(kind)
        .bind(details)
        .execute(store.pool())
        .await?;
    Ok(())
}

/// Fsynced local fault journal remains available while PostgreSQL is down.
/// It is operational evidence, not an acknowledgement of a provider capture.
pub fn local_event(run: &str, epoch: i64, kind: &str, details: Value) -> Result<()> {
    use std::io::Write;
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.local/recorder-events");
    std::fs::create_dir_all(&root)?;
    let path = root.join(format!("{}.jsonl", setl8_common::digest(run.as_bytes())));
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let mut line = serde_json::to_vec(
        &json!({"run_id":run,"epoch":epoch.to_string(),"kind":kind,"recorded_ns":crate::now_ns()?.to_string(),"details":details}),
    )?;
    line.push(b'\n');
    f.write_all(&line)?;
    f.sync_data()?;
    Ok(())
}
