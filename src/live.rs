//! Live updates: one dedicated listening connection for `NOTIFY op`, fanned out to SSE
//! subscribers (and to anything else in the process that wants to know).

use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use uuid::Uuid;

/// Event streams one session may hold at a time. A browser allows six HTTP/1.1 connections
/// per host, and every page it keeps alive (other tabs, pages in its back/forward cache)
/// holds a stream; without a cap they use up all six and every further request waits inside
/// the browser. With the cap at least three connections stay free for requests.
pub const MAX_STREAMS_PER_SESSION: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub object: Uuid,
    pub container: Option<Uuid>,
}

/// Parses a notification payload: "<object_id> <container_id>" (container may be empty).
pub fn parse(payload: &str) -> Option<Change> {
    let mut parts = payload.splitn(2, ' ');
    let object = parts.next()?.trim().parse().ok()?;
    let container = parts.next().and_then(|c| c.trim().parse().ok());
    Some(Change { object, container })
}

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Change>,
    streams: Arc<Streams>,
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Hub {
            tx,
            streams: Arc::default(),
        }
    }
}

/// A stream's id and the signal that ends it.
type OpenStream = (u64, oneshot::Sender<()>);

/// The open event streams of every session, oldest first.
#[derive(Default)]
struct Streams {
    by_session: Mutex<HashMap<Vec<u8>, VecDeque<OpenStream>>>,
    next: AtomicU64,
}

/// One registered event stream. Dropping it frees its place.
pub struct StreamSlot {
    streams: Arc<Streams>,
    session: Vec<u8>,
    id: u64,
    /// Resolves when a newer stream of the same session took this one's place.
    pub displaced: oneshot::Receiver<()>,
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut map = self.streams.by_session.lock().unwrap();
        if let Some(list) = map.get_mut(&self.session) {
            list.retain(|(id, _)| *id != self.id);
            if list.is_empty() {
                map.remove(&self.session);
            }
        }
    }
}

impl Hub {
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.tx.subscribe()
    }

    /// Registers an event stream of `session` (the hash of its token). When the session
    /// then holds more than [`MAX_STREAMS_PER_SESSION`], its oldest streams are told to end.
    pub fn register_stream(&self, session: Vec<u8>) -> StreamSlot {
        let id = self.streams.next.fetch_add(1, Ordering::Relaxed);
        let (tx, displaced) = oneshot::channel();
        let mut map = self.streams.by_session.lock().unwrap();
        let list = map.entry(session.clone()).or_default();
        list.push_back((id, tx));
        while list.len() > MAX_STREAMS_PER_SESSION {
            if let Some((old, signal)) = list.pop_front() {
                tracing::debug!(stream = old, "event stream displaced by a newer one");
                let _ = signal.send(());
            }
        }
        drop(map);
        StreamSlot {
            streams: self.streams.clone(),
            session,
            id,
            displaced,
        }
    }

    /// Open event streams of `session` (for tests and diagnostics).
    pub fn open_streams(&self, session: &[u8]) -> usize {
        let map = self.streams.by_session.lock().unwrap();
        map.get(session).map_or(0, |l| l.len())
    }

    /// Starts the listener task. It reconnects on its own when the connection drops.
    pub fn start(&self, pool: PgPool, shutdown: crate::shutdown::Shutdown) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            loop {
                if shutdown.is_triggered() {
                    return;
                }
                let mut listener = match PgListener::connect_with(&pool).await {
                    Ok(l) => l,
                    Err(e) => {
                        tracing::warn!(error = %e, "live: cannot connect the listener, retrying");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                };
                if let Err(e) = listener.listen("op").await {
                    tracing::warn!(error = %e, "live: LISTEN failed, retrying");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                tracing::info!("live: listening for changes");
                loop {
                    tokio::select! {
                        _ = shutdown.wait() => return,
                        n = listener.recv() => match n {
                            Ok(n) => {
                                if let Some(c) = parse(n.payload()) {
                                    let _ = tx.send(c);
                                }
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "live: listener error, reconnecting");
                                tokio::time::sleep(Duration::from_millis(500)).await;
                                break;
                            }
                        }
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_parse() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        assert_eq!(
            parse(&format!("{a} {b}")),
            Some(Change {
                object: a,
                container: Some(b)
            })
        );
        assert_eq!(
            parse(&format!("{a} ")),
            Some(Change {
                object: a,
                container: None
            })
        );
        assert_eq!(parse("junk"), None);
    }

    #[test]
    fn a_session_keeps_its_newest_streams() {
        let hub = Hub::default();
        let session = vec![1u8];
        let mut slots: Vec<StreamSlot> = (0..MAX_STREAMS_PER_SESSION + 2)
            .map(|_| hub.register_stream(session.clone()))
            .collect();
        assert_eq!(hub.open_streams(&session), MAX_STREAMS_PER_SESSION);
        // The two oldest were displaced, the others were not.
        assert!(slots[0].displaced.try_recv().is_ok());
        assert!(slots[1].displaced.try_recv().is_ok());
        assert!(slots[2].displaced.try_recv().is_err());
        // Another session is not affected, and ending a stream frees its place.
        let other = hub.register_stream(vec![2u8]);
        assert_eq!(hub.open_streams(&[2u8]), 1);
        drop(other);
        assert_eq!(hub.open_streams(&[2u8]), 0);
        slots.clear();
        assert_eq!(hub.open_streams(&session), 0);
    }
}
