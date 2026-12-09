//! The event hub's rules, in memory: what a change is, which subscriber gets it, and which
//! connections belong to which session. No database and no socket here; `live` feeds the
//! hub from `NOTIFY` and `routes::events` writes to the browser.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

/// Event streams one session may hold at a time. A browser allows six HTTP/1.1 connections
/// per host, and every page it keeps alive (other tabs, pages in its back/forward cache)
/// holds a stream; without a cap they use up all six and every further request waits inside
/// the browser. With the cap at least three connections stay free for requests.
pub const MAX_STREAMS_PER_SESSION: usize = 3;
/// The most scopes one event stream may ask for.
pub const MAX_SCOPES: usize = 100;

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

/// The scopes of a query string `scope=<id>&scope=<id>…`: each id once, in order, the
/// first [`MAX_SCOPES`]; anything that is not an id is skipped.
pub fn parse_scopes(raw: Option<&str>) -> Vec<Uuid> {
    let mut out = Vec::new();
    for pair in raw.unwrap_or_default().split('&') {
        if out.len() >= MAX_SCOPES {
            break;
        }
        if let Some(v) = pair.strip_prefix("scope=")
            && let Ok(id) = v.parse::<Uuid>()
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

/// Whether a subscriber may watch `scope`. The subscriber's own principal id is the scope
/// of their inbox. Any other principal id is refused, although principals are readable:
/// its events would reveal when that person is notified. Everything else needs the right
/// to read it.
pub fn scope_allowed(scope: Uuid, subscriber: Uuid, rights: i32, is_principal: bool) -> bool {
    scope == subscriber || (!is_principal && rights & 1 != 0)
}

/// A change is for a subscriber who watches the object itself or its container.
pub fn matches(scopes: &HashSet<Uuid>, change: &Change) -> bool {
    scopes.contains(&change.object) || change.container.is_some_and(|c| scopes.contains(&c))
}

/// What became of a change at one subscriber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Not in the subscriber's scopes.
    Skipped,
    Queued,
    /// The subscriber's queue is full or gone: the subscriber is to be dropped (its page
    /// reconnects and refetches). The sender never waits.
    Dropped,
}

/// Offers a change to one subscriber's queue without waiting.
pub fn deliver<T>(
    scopes: &HashSet<Uuid>,
    change: &Change,
    queue: &mpsc::Sender<T>,
    event: impl FnOnce(&Change) -> T,
) -> Delivery {
    if !matches(scopes, change) {
        return Delivery::Skipped;
    }
    match queue.try_send(event(change)) {
        Ok(()) => Delivery::Queued,
        Err(_) => Delivery::Dropped,
    }
}

/// The JSON of a change as the browser receives it: ids only.
pub fn event_data(change: &Change) -> String {
    serde_json::json!({ "object": change.object, "container": change.container }).to_string()
}

/// Why a connection is told to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// A newer event stream of the same session took its place.
    Displaced,
    /// The session is over: signed out, replaced at login, password changed, account
    /// deactivated, or expired.
    SessionOver,
}

/// The kinds of connection a session holds open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An event stream; a session keeps its newest [`MAX_STREAMS_PER_SESSION`].
    Stream,
    /// A collaboration WebSocket; as many as there are open editors.
    Socket,
}

struct Open {
    id: u64,
    kind: Kind,
    end: oneshot::Sender<Ended>,
}

/// The open connections of every session (by the hash of its token), oldest first.
#[derive(Default)]
pub struct Registry {
    by_session: Mutex<HashMap<Vec<u8>, VecDeque<Open>>>,
    next: AtomicU64,
}

/// One registered connection. Dropping it frees its place.
pub struct Slot {
    registry: Arc<Registry>,
    session: Vec<u8>,
    id: u64,
    /// Resolves when the connection must end, with the reason.
    pub ended: oneshot::Receiver<Ended>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut map = self.registry.by_session.lock().unwrap();
        if let Some(list) = map.get_mut(&self.session) {
            list.retain(|o| o.id != self.id);
            if list.is_empty() {
                map.remove(&self.session);
            }
        }
    }
}

impl Registry {
    /// Registers a connection of `session`. A new event stream ends the session's oldest
    /// ones beyond the cap; sockets are not capped and do not count against streams.
    pub fn register(self: &Arc<Self>, session: Vec<u8>, kind: Kind) -> Slot {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (end, ended) = oneshot::channel();
        let mut map = self.by_session.lock().unwrap();
        let list = map.entry(session.clone()).or_default();
        list.push_back(Open { id, kind, end });
        if kind == Kind::Stream {
            let mut streams = list.iter().filter(|o| o.kind == Kind::Stream).count();
            while streams > MAX_STREAMS_PER_SESSION {
                let Some(at) = list.iter().position(|o| o.kind == Kind::Stream) else {
                    break;
                };
                if let Some(old) = list.remove(at) {
                    let _ = old.end.send(Ended::Displaced);
                }
                streams -= 1;
            }
        }
        drop(map);
        Slot {
            registry: self.clone(),
            session,
            id,
            ended,
        }
    }

    /// Ends every connection of `session`; returns how many were open. Other sessions,
    /// also of the same person, are not touched.
    pub fn close_session(&self, session: &[u8]) -> usize {
        let list = self.by_session.lock().unwrap().remove(session);
        let list = list.unwrap_or_default();
        let n = list.len();
        for open in list {
            let _ = open.end.send(Ended::SessionOver);
        }
        n
    }

    /// Open connections of `session` of one kind.
    pub fn open(&self, session: &[u8], kind: Kind) -> usize {
        let map = self.by_session.lock().unwrap();
        map.get(session)
            .map_or(0, |l| l.iter().filter(|o| o.kind == kind).count())
    }

    /// Sessions with at least one open connection.
    pub fn sessions(&self) -> usize {
        self.by_session.lock().unwrap().len()
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
mod tests;
