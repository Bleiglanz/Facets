//! Live updates: one dedicated listening connection for `NOTIFY op`, fanned out to SSE
//! subscribers (and to anything else in the process that wants to know).

use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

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
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Hub { tx }
    }
}

impl Hub {
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.tx.subscribe()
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
}
