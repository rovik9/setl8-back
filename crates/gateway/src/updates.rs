//! Bounded SSE snapshots and PostgreSQL-backed account invalidations.
use crate::{
    auth,
    error::{ApiError, ApiResult},
    reads, App,
};
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

pub const BUFFER: usize = 8;
pub const CATCHUP: i64 = 1000;
pub const PAGE: i64 = 50;
#[derive(Clone)]
pub struct Connections {
    pub global: Arc<Semaphore>,
    sessions: Arc<Mutex<BTreeMap<String, usize>>>,
}
impl Default for Connections {
    fn default() -> Self {
        Self {
            global: Arc::new(Semaphore::new(16)),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
}
struct Guard {
    _permit: OwnedSemaphorePermit,
    sessions: Arc<Mutex<BTreeMap<String, usize>>>,
    key: String,
}
impl Drop for Guard {
    fn drop(&mut self) {
        let mut m = self.sessions.lock().unwrap();
        if let Some(n) = m.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.key);
            }
        }
    }
}
impl Connections {
    fn acquire(&self, key: &str) -> ApiResult<Guard> {
        let permit = self
            .global
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::busy())?;
        let mut m = self.sessions.lock().unwrap();
        let n = m.entry(key.into()).or_default();
        if *n >= 2 {
            return Err(ApiError::busy());
        }
        *n += 1;
        Ok(Guard {
            _permit: permit,
            sessions: self.sessions.clone(),
            key: key.into(),
        })
    }
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateQuery {
    pub cursor: Option<String>,
}
fn event(kind: &str, value: &Value, cursor: Option<&str>) -> ApiResult<Event> {
    let mut v = value.clone();
    reads::exact(&mut v);
    let data = serde_json::to_string(&v).map_err(|_| ApiError::invalid())?;
    if data.len() > 262144 {
        return Err(ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "response_limit",
            "Snapshot exceeds local response bound",
        ));
    }
    let e = Event::default().event(kind).data(data);
    Ok(if let Some(c) = cursor { e.id(c) } else { e })
}
fn parse_cursor(cursor: &str, account: &str) -> ApiResult<(String, i64)> {
    if cursor.len() > 160 {
        return Err(ApiError::invalid());
    }
    let a: Vec<_> = cursor.split(':').collect();
    if a.len() != 3 || a[1] != account {
        return Err(ApiError::invalid());
    }
    let n = a[2].parse::<i64>().map_err(|_| ApiError::invalid())?;
    if n < 0 {
        return Err(ApiError::invalid());
    }
    Ok((a[0].into(), n))
}
async fn catchup(
    app: &App,
    id: &auth::Identity,
    account: &str,
    feed: &str,
    after: i64,
) -> ApiResult<Vec<(i64, String)>> {
    auth::session_live(app, id).await?;
    let mut tx = reads::transaction(app).await?;
    reads::authorize(&mut tx, id, account).await?;
    let c = sqlx::query(
        "SELECT feed_id,revision,floor_revision FROM read_revision_clock WHERE singleton",
    )
    .fetch_one(&mut *tx)
    .await?;
    if c.get::<String, _>("feed_id") != feed || after < c.get::<i64, _>("floor_revision") {
        return Err(ApiError::resync());
    }
    if after > c.get::<i64, _>("revision") {
        return Err(ApiError(
            axum::http::StatusCode::CONFLICT,
            "cursor_ahead",
            "Cursor is ahead of this database; resynchronize",
        ));
    }
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM (SELECT 1 FROM account_read_updates WHERE account=$1 AND revision>$2 ORDER BY revision LIMIT 1001) bounded")
        .bind(account).bind(after).fetch_one(&mut *tx).await?;
    if count > CATCHUP {
        return Err(ApiError::resync());
    }
    let rows=sqlx::query("SELECT revision,kind FROM account_read_updates WHERE account=$1 AND revision>$2 ORDER BY revision LIMIT $3")
        .bind(account).bind(after).bind(PAGE).fetch_all(&mut *tx).await?;
    Ok(rows
        .iter()
        .map(|r| (r.get("revision"), r.get("kind")))
        .collect())
}
pub async fn subscribe(
    State(app): State<App>,
    headers: HeaderMap,
    Path(account): Path<String>,
    Query(q): Query<UpdateQuery>,
) -> ApiResult<Response> {
    let id = auth::identity(&app, &headers).await?;
    let guard = app.connections.acquire(&id.token_hash)?;
    let mut tx = reads::transaction(&app).await?;
    reads::authorize(&mut tx, &id, &account).await?;
    let header_cursor = headers
        .get("last-event-id")
        .map(|h| {
            h.to_str()
                .map(str::to_owned)
                .map_err(|_| ApiError::invalid())
        })
        .transpose()?;
    // Native EventSource retains the original URL cursor on reconnect; the
    // Last-Event-ID header therefore takes precedence over the query cursor.
    let requested = header_cursor.or(q.cursor);
    let snapshot = if requested.is_none() {
        Some(reads::overview_in(&mut tx, &account).await?)
    } else {
        None
    };
    let initial_cursor = if let Some(ref s) = snapshot {
        s["update_cursor"].as_str().unwrap().to_owned()
    } else {
        requested.unwrap()
    };
    let (feed, mut cursor) = parse_cursor(&initial_cursor, &account)?;
    tx.commit().await?;
    let initial_rows = catchup(&app, &id, &account, &feed, cursor).await?;
    let initial = if let Some(s) = snapshot {
        Some(event("snapshot", &s, Some(&initial_cursor))?)
    } else {
        Some(event(
            "connected",
            &json!({"api_version":"1","cursor":initial_cursor,"mode":"durable_invalidation_catchup"}),
            None,
        )?)
    };
    let (sender, receiver) = mpsc::channel::<Event>(BUFFER);
    let terminal: Arc<Mutex<Option<Event>>> = Arc::new(Mutex::new(None));
    let terminal_out = terminal.clone();
    tokio::spawn(async move {
        let _guard = guard;
        if sender.send(initial.unwrap()).await.is_err() {
            return;
        }
        let mut rows = initial_rows;
        let started = tokio::time::Instant::now();
        loop {
            if app.stopping.load(std::sync::atomic::Ordering::SeqCst)
                || started.elapsed() >= Duration::from_secs(300)
            {
                *terminal.lock().unwrap()=event("reconnect",&json!({"api_version":"1","code":"server_stopping_or_connection_rotation","action":"reconnect using last received event ID"}),None).ok();
                break;
            }
            if let Err(e) = auth::session_live(&app, &id).await {
                *terminal.lock().unwrap()=event("session_closed",&json!({"api_version":"1","code":e.1,"reconnect":"login_again_if_expired_or_revoked"}),None).ok();
                break;
            }
            for (revision, kind) in rows.drain(..) {
                let c = format!("{feed}:{account}:{revision}");
                let e=event("invalidate",&json!({"api_version":"1","account":account,"revision":revision.to_string(),"changed_table":kind,"action":"refetch affected account reads; state is not an execution or finality assertion"}),Some(&c)).unwrap();
                if !enqueue(&sender, e, &terminal) {
                    return;
                }
                cursor = revision;
                // Give the HTTP body a chance to drain between bounded pages.
                tokio::task::yield_now().await;
            }
            tokio::select! {_ = sender.closed()=>return,_ = tokio::time::sleep(Duration::from_millis(500))=>{}}
            match catchup(&app, &id, &account, &feed, cursor).await {
                Ok(r) => rows = r,
                Err(e) => {
                    *terminal.lock().unwrap()=event(if e.0==axum::http::StatusCode::UNAUTHORIZED{"session_closed"}else{"resync_required"},&json!({"api_version":"1","code":e.1,"action":"close stream and resolve session/dependency then obtain a new snapshot"}),None).ok();
                    break;
                }
            }
        }
    });
    let s = stream::unfold(
        (receiver, terminal_out, false),
        |(mut rx, terminal, done)| async move {
            if done {
                return None;
            }
            let end = terminal.lock().unwrap().take();
            if let Some(e) = end {
                return Some((Ok::<_, Infallible>(e), (rx, terminal, true)));
            }
            if let Some(e) = rx.recv().await {
                return Some((Ok::<_, Infallible>(e), (rx, terminal, false)));
            }
            let e = terminal.lock().unwrap().take();
            e.map(|e| (Ok(e), (rx, terminal, true)))
        },
    );
    Ok(Sse::new(s)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(10))
                .text("read-stream; no trading authority"),
        )
        .into_response())
}
fn enqueue(
    sender: &mpsc::Sender<Event>,
    value: Event,
    terminal: &Arc<Mutex<Option<Event>>>,
) -> bool {
    if sender.try_send(value).is_err() {
        *terminal.lock().unwrap()=event("resync_required",&json!({"api_version":"1","code":"slow_consumer","action":"close stream, fetch snapshot and reconnect"}),None).ok();
        return false;
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn slow_consumer_mailbox_is_bounded_and_explicit() {
        let (sender, mut receiver) = mpsc::channel(BUFFER);
        let terminal = Arc::new(Mutex::new(None));
        for _ in 0..BUFFER {
            assert!(enqueue(
                &sender,
                Event::default().data("fixture"),
                &terminal
            ));
        }
        assert!(!enqueue(
            &sender,
            Event::default().data("overflow"),
            &terminal
        ));
        assert!(terminal.lock().unwrap().is_some());
        drop(sender);
        let mut n = 0;
        while receiver.recv().await.is_some() {
            n += 1;
        }
        assert_eq!(n, BUFFER);
    }
    #[test]
    fn cursor_scope_and_connection_bounds() {
        assert!(parse_cursor("feed:wrong:1", "account").is_err());
        assert!(parse_cursor("feed:account:-1", "account").is_err());
        let c = Connections::default();
        let a = c.acquire("one").unwrap();
        let b = c.acquire("one").unwrap();
        assert!(c.acquire("one").is_err());
        drop(a);
        assert!(c.acquire("one").is_ok());
        drop(b);
        let all = Connections::default();
        let mut held = Vec::new();
        for n in 0..16 {
            held.push(all.acquire(&format!("{n}")).unwrap());
        }
        assert!(all.acquire("overflow").is_err());
        drop(held);
        assert!(all.acquire("released").is_ok());
    }
}
