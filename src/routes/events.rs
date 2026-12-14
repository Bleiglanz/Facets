//! `GET /events?scope=…`: Server-Sent Events with ids only.

use crate::auth::CurrentUser;
use crate::db::{AppResult, Db};
use crate::hub;
use crate::server::AppState;
use axum::extract::{RawQuery, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::Stream;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;
use uuid::Uuid;

pub use crate::hub::MAX_SCOPES;
pub const STREAM_LIFETIME: Duration = Duration::from_secs(600);

/// How long a stream may go without an event of its own before it is told the current id,
/// so that a page that opens its next stream asks for little.
pub const TICK: Duration = Duration::from_secs(5);

/// How long a stream relies on what it last read about an object's readability. Rights
/// that are taken away stop the events for that object after this time at the latest.
pub const SIGHT_TTL: Duration = Duration::from_secs(3);

/// What a stream's principal can read, as far as the stream asked, each answer with its
/// time. Rights are decided by the database, for every event: the stream only remembers
/// the answer for a moment so that a burst of changes is one question.
struct Sight {
    pool: sqlx::PgPool,
    principal: Uuid,
    seen: HashMap<Uuid, (bool, Instant)>,
}

impl Sight {
    /// Asks the database about the ids it has no fresh answer for.
    async fn look(&mut self, ids: &[Uuid]) -> AppResult<()> {
        let now = Instant::now();
        let mut ask: Vec<Uuid> = ids
            .iter()
            .copied()
            .filter(|id| {
                self.seen
                    .get(id)
                    .is_none_or(|(_, at)| now.duration_since(*at) >= SIGHT_TTL)
            })
            .collect();
        ask.sort_unstable();
        ask.dedup();
        if ask.is_empty() {
            return Ok(());
        }
        let mut tx = crate::db::begin_as(&self.pool, self.principal).await?;
        let rows: Result<Vec<(Uuid, bool)>, sqlx::Error> =
            sqlx::query_as("select id, my_rights(id) & 1 <> 0 from unnest($1::uuid[]) as t(id)")
                .bind(&ask)
                .fetch_all(&mut *tx)
                .await;
        let rows = crate::db::finish(tx, rows).await?;
        if self.seen.len() > 4096 {
            self.seen.clear();
        }
        for (id, readable) in rows {
            self.seen.insert(id, (readable, now));
        }
        Ok(())
    }

    fn readable(&self, id: Uuid) -> bool {
        self.seen.get(&id).is_some_and(|(r, _)| *r)
    }
}

pub async fn events(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Rights are checked here, for the scopes, and again for every event that is sent
    // (`hub::screen`): the scope and the object it names must be readable then.
    let mut scopes = HashSet::new();
    {
        let mut conn = db.conn().await?;
        for id in hub::parse_scopes(raw.as_deref()) {
            // The caller's own id needs no look-up; see `hub::scope_allowed` for the rule.
            if id == user.id {
                scopes.insert(id);
                continue;
            }
            let (rights, is_principal): (i32, bool) = sqlx::query_as(
                "select my_rights($1), exists (select 1 from principal where object_id = $1)",
            )
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
            if hub::scope_allowed(id, user.id, rights, is_principal) {
                scopes.insert(id);
            }
        }
    }
    // The last event the page saw: the browser's own header when it reconnects by itself,
    // the query when the page opens a stream anew. What these scopes would have received
    // since then is sent first.
    let last = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= 64)
        .or_else(|| hub::parse_last(raw.as_deref()));
    let live = st.live.clone();
    let sub = live.subscribe_since(last, &scopes);
    let (mut rx, replay, now) = (sub.rx, sub.replay, sub.now);
    // A session holds a few streams at most; a newer one ends the oldest (see `live`).
    let mut slot = st
        .live
        .register_stream(crate::auth::session::token_hash(&user.token));
    let shutdown = st.shutdown.clone();
    let own = user.id;
    let mut sight = Sight {
        pool: st.pool.clone(),
        principal: own,
        seen: HashMap::new(),
    };
    let stream = async_stream(move |yield_| async move {
        let change = |n: u64, c: &hub::Change| {
            Event::default()
                .id(live.event_id(n))
                .data(hub::event_data(c))
        };
        let resync = |id: String| Event::default().event("resync").id(id).data("resync");
        // First what was missed, then where the stream stands now.
        match replay {
            Some(hub::Replay::Changes(missed)) => {
                let ids: Vec<Uuid> = missed
                    .iter()
                    .flat_map(|(_, c)| hub::to_check(own, c))
                    .collect();
                if sight.look(&ids).await.is_err() {
                    // What may be shown cannot be told: the page refetches.
                    if yield_.send(resync(now.clone())).await.is_err() {
                        return;
                    }
                } else {
                    for (n, c) in missed {
                        for c in hub::screen(&mut scopes, own, &c, |id| sight.readable(id)) {
                            if yield_.send(change(n, &c)).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
            Some(hub::Replay::Resync) if yield_.send(resync(now.clone())).await.is_err() => {
                return;
            }
            Some(hub::Replay::Resync) | None => {}
        }
        if yield_
            .send(Event::default().event("hello").id(now.clone()).data(now))
            .await
            .is_err()
        {
            return;
        }
        let mut told = Instant::now();
        let deadline = tokio::time::sleep(STREAM_LIFETIME);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                _ = shutdown.wait() => break,
                // The client is gone: the response body was dropped.
                _ = yield_.closed() => break,
                why = &mut slot.ended => {
                    // Displaced by a newer stream: tell the page, so it does not reconnect
                    // at once and displace another. A session that is over just ends; the
                    // page's next request is answered 401.
                    if why == Ok(hub::Ended::Displaced) {
                        let _ = yield_.try_send(Event::default().event("replaced").data("newer"));
                    }
                    break;
                }
                msg = rx.recv() => match msg {
                    Ok(hub::Sent::Change { n, change: c }) => {
                        // What the principal may read is asked now, not remembered from
                        // when the stream was opened.
                        let mut send = Vec::new();
                        if hub::matches(&scopes, &c) {
                            if sight.look(&hub::to_check(own, &c)).await.is_ok() {
                                send = hub::screen(&mut scopes, own, &c, |id| sight.readable(id));
                            } else if yield_.try_send(resync(live.event_id(n))).is_err() {
                                break;
                            } else {
                                told = Instant::now();
                                continue;
                            }
                        }
                        if send.is_empty() {
                            // Not for this stream; now and then it still learns how far
                            // the hub is.
                            if told.elapsed() >= TICK {
                                told = Instant::now();
                                let id = live.event_id(n);
                                let tick = Event::default().event("hello").id(id.clone()).data(id);
                                if yield_.try_send(tick).is_err() {
                                    break;
                                }
                            }
                            continue;
                        }
                        // Never wait for a slow subscriber: one whose queue is full
                        // is dropped; its page reconnects and catches up.
                        if send.iter().any(|c| yield_.try_send(change(n, c)).is_err()) {
                            break;
                        }
                        told = Instant::now();
                    }
                    Ok(hub::Sent::Resync { n }) => {
                        if yield_.try_send(resync(live.event_id(n))).is_err() {
                            break;
                        }
                    }
                    // This subscriber fell behind the hub and lost events.
                    // Without an id: the stream's place stays where it was.
                    Err(RecvError::Lagged(_)) => {
                        let lost = Event::default().event("resync").data("resync");
                        if yield_.try_send(lost).is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    });
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(25))
            .text("keep-alive"),
    ))
}

/// A tiny generator: runs `f` with a sender and streams what it sends.
fn async_stream<F, Fut>(f: F) -> impl Stream<Item = Result<Event, Infallible>>
where
    F: FnOnce(tokio::sync::mpsc::Sender<Event>) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(f(tx));
    futures::stream::unfold(
        rx,
        |mut rx| async move { rx.recv().await.map(|e| (Ok(e), rx)) },
    )
}
