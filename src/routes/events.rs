//! `GET /events?scope=…`: Server-Sent Events with ids only.

use crate::auth::CurrentUser;
use crate::db::{AppResult, Db};
use crate::server::AppState;
use axum::extract::{RawQuery, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::Stream;
use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

pub const MAX_SCOPES: usize = 100;
pub const STREAM_LIFETIME: Duration = Duration::from_secs(600);

fn parse_scopes(raw: Option<&str>) -> Vec<Uuid> {
    let mut out = Vec::new();
    for pair in raw.unwrap_or_default().split('&') {
        if let Some(v) = pair.strip_prefix("scope=")
            && let Ok(id) = v.parse::<Uuid>()
            && !out.contains(&id)
        {
            out.push(id);
        }
        if out.len() >= MAX_SCOPES {
            break;
        }
    }
    out
}

pub async fn events(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    RawQuery(raw): RawQuery,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Rights are checked once, at subscribe time; the stream ends after ten minutes so the
    // browser reconnects and they are checked again.
    let mut scopes = HashSet::new();
    {
        let mut conn = db.conn().await?;
        for id in parse_scopes(raw.as_deref()) {
            // The caller's own principal id is the scope of their inbox. Any other
            // principal id is dropped, although principals are readable: its events would
            // reveal when that person is notified.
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
            if rights & 1 != 0 && !is_principal {
                scopes.insert(id);
            }
        }
    }
    let mut rx = st.live.subscribe();
    // A session holds a few streams at most; a newer one ends the oldest (see `live`).
    let mut slot = st
        .live
        .register_stream(crate::auth::session::token_hash(&user.token));
    let shutdown = st.shutdown.clone();
    let stream = async_stream(move |yield_| async move {
        let deadline = tokio::time::sleep(STREAM_LIFETIME);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                _ = shutdown.wait() => break,
                // The client is gone: the response body was dropped.
                _ = yield_.closed() => break,
                _ = &mut slot.displaced => {
                    // Tell the page, so it does not reconnect at once and displace another.
                    let _ = yield_.try_send(Event::default().event("replaced").data("newer"));
                    break;
                }
                msg = rx.recv() => match msg {
                    Ok(c) => {
                        let hit = scopes.contains(&c.object)
                            || c.container.is_some_and(|k| scopes.contains(&k));
                        if hit {
                            let data = serde_json::json!({
                                "object": c.object,
                                "container": c.container,
                            });
                            // Never wait for a slow subscriber: one whose queue is full
                            // is dropped; its page reconnects and refetches.
                            if yield_.try_send(Event::default().data(data.to_string())).is_err() {
                                break;
                            }
                        }
                    }
                    Err(RecvError::Lagged(_)) => continue,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_parsed_and_capped() {
        let a = Uuid::new_v4();
        let q = format!("scope={a}&scope=bad&scope={a}&x=1");
        assert_eq!(parse_scopes(Some(&q)), vec![a]);
        let many: Vec<String> = (0..120)
            .map(|_| format!("scope={}", Uuid::new_v4()))
            .collect();
        assert_eq!(parse_scopes(Some(&many.join("&"))).len(), MAX_SCOPES);
    }
}
