//! Live updates: one dedicated listening connection for `NOTIFY op`, fanned out to SSE
//! subscribers (and to anything else in the process that wants to know).

use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

pub use crate::hub::{Change, Ended, Kind, MAX_STREAMS_PER_SESSION, Registry, Slot, parse};

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Change>,
    connections: Arc<Registry>,
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Hub {
            tx,
            connections: Arc::default(),
        }
    }
}

impl Hub {
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.tx.subscribe()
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

    /// Open event streams of `session` (for tests and diagnostics).
    pub fn open_streams(&self, session: &[u8]) -> usize {
        self.connections.open(session, Kind::Stream)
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
