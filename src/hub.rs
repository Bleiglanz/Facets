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

/// The ids whose readability decides what a subscriber gets of a change that matches its
/// scopes: the object and its container. The subscriber's own principal id is never among
/// them (it is the scope of their inbox and theirs by definition).
pub fn to_check(own: Uuid, change: &Change) -> Vec<Uuid> {
    [Some(change.object), change.container]
        .into_iter()
        .flatten()
        .filter(|id| *id != own)
        .collect()
}

/// What a subscriber gets of a change that matches its scopes, given what its principal
/// can read right now (`readable`), not what it could read when the stream was opened.
///
/// - A scope that can no longer be read is taken out of `scopes`; the subscriber gets one
///   last event that names the scope alone, so its page asks again and learns that the
///   object is gone for it.
/// - A change of an object the subscriber cannot read does not name it: watching a
///   container does not tell which children one may not see. The subscriber is told that
///   the container changed, and no more. It has to be told that much: the object may be
///   one it could read a moment ago, and its page must take it out of what it shows.
/// - A container the subscriber cannot read is not named.
pub fn screen(
    scopes: &mut HashSet<Uuid>,
    own: Uuid,
    change: &Change,
    readable: impl Fn(Uuid) -> bool,
) -> Vec<Change> {
    let can = |id: Uuid| id == own || readable(id);
    let mut out = Vec::new();
    let watched: Vec<Uuid> = [Some(change.object), change.container]
        .into_iter()
        .flatten()
        .filter(|id| scopes.contains(id))
        .collect();
    for scope in &watched {
        if !can(*scope) {
            scopes.remove(scope);
            out.push(Change {
                object: *scope,
                container: None,
            });
        }
    }
    if !matches(scopes, change) {
        return out;
    }
    if can(change.object) {
        out.push(Change {
            object: change.object,
            container: change.container.filter(|c| can(*c)),
        });
    } else if let Some(container) = change.container.filter(|c| scopes.contains(c)) {
        out.push(Change {
            object: container,
            container: None,
        });
    }
    out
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

// ---------------------------------------------------------------------------
// The log of sent events: catching up after a stream was down
// ---------------------------------------------------------------------------

/// How many events the hub remembers for streams that reconnect.
pub const LOG_SIZE: usize = 10_000;
/// The most events a reconnecting stream is sent again; beyond that it is told to refetch
/// what it shows, which costs it less.
pub const REPLAY_MAX: usize = 500;

/// What the hub hands to its subscribers, numbered in the order it was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Change {
        n: u64,
        change: Change,
    },
    /// The hub cannot know what it missed (its listening connection was interrupted, or a
    /// subscriber fell behind): the page refetches what it shows.
    Resync {
        n: u64,
    },
}

/// What a reconnecting stream gets for the events since the last one it saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replay {
    /// These, in order; none when it missed nothing.
    Changes(Vec<(u64, Change)>),
    /// The hub cannot tell what it missed: the id is from another start of the server, older
    /// than the log, not one of its ids, or from before an interruption; or too much
    /// happened since.
    Resync,
}

/// The last [`LOG_SIZE`] events, numbered from 1. An event's id is the start-up token of
/// this process and its number, so an id of an earlier start is recognised as foreign.
pub struct Log {
    token: u64,
    next: u64,
    /// The number of each entry and its change; `None` marks an interruption.
    entries: VecDeque<(u64, Option<Change>)>,
    size: usize,
}

impl Log {
    pub fn new(token: u64, size: usize) -> Log {
        Log {
            token,
            next: 1,
            entries: VecDeque::new(),
            size: size.max(1),
        }
    }

    fn add(&mut self, entry: Option<Change>) -> u64 {
        let n = self.next;
        self.next += 1;
        if self.entries.len() == self.size {
            self.entries.pop_front();
        }
        self.entries.push_back((n, entry));
        n
    }

    /// Records a change; answers its number.
    pub fn push(&mut self, change: Change) -> u64 {
        self.add(Some(change))
    }

    /// Records that events were missed here; answers the number of the mark.
    pub fn gap(&mut self) -> u64 {
        self.add(None)
    }

    /// The number of the newest entry; 0 before the first.
    pub fn last(&self) -> u64 {
        self.next - 1
    }

    /// The id of entry `n` as the browser gets it.
    pub fn id(&self, n: u64) -> String {
        format!("{:x}-{n}", self.token)
    }

    /// The number in an id of this log; `None` for anything else.
    fn number(&self, id: &str) -> Option<u64> {
        let (token, n) = id.trim().split_once('-')?;
        if u64::from_str_radix(token, 16).ok()? != self.token {
            return None;
        }
        n.parse().ok().filter(|n| *n <= self.last())
    }

    /// What a subscriber with `scopes` would have received after the event `last_id`.
    pub fn since(&self, last_id: &str, scopes: &HashSet<Uuid>) -> Replay {
        let Some(seen) = self.number(last_id) else {
            return Replay::Resync;
        };
        if seen == self.last() {
            return Replay::Changes(Vec::new());
        }
        // The entry after the last one seen must still be in the log.
        if self.entries.front().is_none_or(|(n, _)| *n > seen + 1) {
            return Replay::Resync;
        }
        let mut out = Vec::new();
        for (n, entry) in self.entries.iter().filter(|(n, _)| *n > seen) {
            match entry {
                None => return Replay::Resync,
                Some(c) if matches(scopes, c) => {
                    if out.len() == REPLAY_MAX {
                        return Replay::Resync;
                    }
                    out.push((*n, *c));
                }
                Some(_) => {}
            }
        }
        Replay::Changes(out)
    }
}

/// The id a stream was opened with: the `last=` of a query string (the browser's own
/// `Last-Event-ID` header comes first; this is for a stream the page opens anew).
pub fn parse_last(raw: Option<&str>) -> Option<&str> {
    raw.unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.strip_prefix("last="))
        .filter(|v| !v.is_empty() && v.len() <= 64)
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

    /// The sessions (by the hash of their token) that hold an open connection.
    pub fn session_keys(&self) -> Vec<Vec<u8>> {
        self.by_session.lock().unwrap().keys().cloned().collect()
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
mod tests;
