//! Live updates: one dedicated listening connection for `NOTIFY op`, fanned out to SSE
//! subscribers (and to anything else in the process that wants to know).

use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

pub use crate::hub::{
    Change, Ended, Kind, MAX_STREAMS_PER_SESSION, Registry, Replay, Sent, Slot, parse,
};
use crate::hub::{LOG_SIZE, Log};
use std::collections::HashSet;
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Sent>,
    /// What was sent, for streams that reconnect. Publishing and subscribing take this
    /// lock, so a subscriber gets every event exactly once: either from the log or live.
    log: Arc<Mutex<Log>>,
    connections: Arc<Registry>,
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(4096);
        // The start-up token: ids of an earlier start of the server are not ours.
        let token = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Hub {
            tx,
            log: Arc::new(Mutex::new(Log::new(token, LOG_SIZE))),
            connections: Arc::default(),
        }
    }
}

/// A new subscription with what it missed.
pub struct Subscription {
    pub rx: broadcast::Receiver<Sent>,
    /// What to send first; `None` for a stream that did not say what it saw last.
    pub replay: Option<Replay>,
    /// The id of the newest event at the moment of subscribing.
    pub now: String,
}

impl Hub {
    pub fn subscribe(&self) -> broadcast::Receiver<Sent> {
        self.tx.subscribe()
    }

    /// Subscribes and, in the same moment, reads from the log what a subscriber with
    /// `scopes` would have received since the event `last`.
    pub fn subscribe_since(&self, last: Option<&str>, scopes: &HashSet<Uuid>) -> Subscription {
        let log = self.log.lock().unwrap();
        Subscription {
            rx: self.tx.subscribe(),
            replay: last.map(|id| log.since(id, scopes)),
            now: log.id(log.last()),
        }
    }

    /// Numbers a change, remembers it and hands it to the subscribers.
    pub fn publish(&self, change: Change) {
        let mut log = self.log.lock().unwrap();
        let n = log.push(change);
        let _ = self.tx.send(Sent::Change { n, change });
    }

    /// The listening connection was interrupted: nobody knows what was missed, so every
    /// subscriber is told to refetch, and so is every stream that reconnects from before.
    pub fn interrupted(&self) {
        let mut log = self.log.lock().unwrap();
        let n = log.gap();
        let _ = self.tx.send(Sent::Resync { n });
    }

    /// The id of event `n` as the browser gets it.
    pub fn event_id(&self, n: u64) -> String {
        self.log.lock().unwrap().id(n)
    }

    /// Registers an event stream of `session` (the hash of its token). When the session
    /// then holds more than [`MAX_STREAMS_PER_SESSION`], its oldest streams are told to end.
    pub fn register_stream(&self, session: Vec<u8>) -> Slot {
        self.connections.register(session, Kind::Stream)
    }

    /// Registers a collaboration WebSocket of `session`.
    pub fn register_socket(&self, session: Vec<u8>) -> Slot {
        self.connections.register(session, Kind::Socket)
    }

    /// Ends the event streams and WebSockets of a session that is over.
    pub fn close_session(&self, session: &[u8]) -> usize {
        self.connections.close_session(session)
    }

    /// The sessions (by the hash of their token) that hold an open stream or socket.
    pub fn sessions_with_connections(&self) -> Vec<Vec<u8>> {
        self.connections.session_keys()
    }

    /// Open event streams of `session` (for tests and diagnostics).
    pub fn open_streams(&self, session: &[u8]) -> usize {
        self.connections.open(session, Kind::Stream)
    }

    /// Starts the listener task. It reconnects on its own when the connection drops, and
    /// tells the subscribers when it did: what was notified meanwhile is lost.
    pub fn start(&self, pool: PgPool, shutdown: crate::shutdown::Shutdown) {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut listened_before = false;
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
                if listened_before {
                    hub.interrupted();
                }
                listened_before = true;
                loop {
                    tokio::select! {
                        _ = shutdown.wait() => return,
                        // `try_recv` and not `recv`: it says when the connection was lost
                        // (`None`, after it has been made anew), which `recv` hides.
                        n = listener.try_recv() => match n {
                            Ok(Some(n)) => {
                                if let Some(c) = parse(n.payload()) {
                                    hub.publish(c);
                                }
                            }
                            Ok(None) => {
                                tracing::warn!("live: the listening connection was lost and made anew; pages refetch");
                                hub.interrupted();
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
