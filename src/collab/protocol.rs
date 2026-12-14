//! The y-sync protocol as pure functions: frames in, replies and broadcasts out.
//!
//! Nothing here touches a socket, a room or the database. A frame is the payload of one
//! binary WebSocket message and may hold several protocol messages.

use super::schema;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};
use uuid::Uuid;
use yrs::sync::awareness::AwarenessUpdateEntry;
use yrs::sync::{Awareness, AwarenessUpdate, Message, SyncMessage};
use yrs::updates::decoder::{Decode, Decoder, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{ClientID, ReadTxn, StateVector, Transact, Update};

/// The longest a connection's rights go unchecked, whatever it sends or does not send.
pub const RECHECK_EVERY: Duration = Duration::from_secs(5);

/// The largest a document's stored state may become. An update that would take it past
/// this is refused and its connection closed.
pub const MAX_STATE: usize = 4 * 1024 * 1024;

/// The largest presence entry (cursor and name) that is accepted.
pub const MAX_PRESENCE: usize = 4096;

/// The most presence ids one connection may announce. A browser has one per editor.
pub const MAX_PRESENCE_IDS: usize = 2;

/// A connection as its session describes it.
#[derive(Debug, Clone)]
pub struct Conn {
    pub id: u64,
    pub principal: Uuid,
    pub name: String,
    pub can_write: bool,
}

/// What a room keeps next to its document and presence.
#[derive(Debug, Default)]
pub struct Shared {
    /// Which connection (and whose) announced a presence id. Nobody else may change it.
    pub owners: HashMap<ClientID, (u64, Uuid)>,
    /// About how large the stored state is: never less than it really is for long.
    pub size: usize,
}

/// Why a frame was not handled.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not the protocol.
    Invalid(String),
    /// The document would become larger than [`MAX_STATE`].
    TooLarge,
}

impl From<String> for Refused {
    fn from(e: String) -> Self {
        Refused::Invalid(e)
    }
}

fn encoded_size(aw: &Awareness) -> usize {
    aw.doc()
        .transact()
        .encode_state_as_update_v1(&StateVector::default())
        .len()
}

/// Runs a decoder of the CRDT library on bytes from outside. The library checks some of
/// its invariants with assertions; for a server, bytes that trip one are an error like any
/// other malformed input.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("malformed data".to_string()))
}

/// Decodes a document update (v1).
pub fn decode_update(bytes: &[u8]) -> Result<Update, String> {
    guarded(|| Update::decode_v1(bytes).map_err(|e| e.to_string()))
}

/// Decodes every message of a frame. A truncated or malformed frame is an error: the
/// frame must end where its last message ends.
pub fn decode_frame(data: &[u8]) -> Result<Vec<Message>, String> {
    guarded(|| {
        let mut out = Vec::new();
        let mut rest = data;
        while !rest.is_empty() {
            let mut decoder = DecoderV1::from(rest);
            out.push(Message::decode(&mut decoder).map_err(|e| e.to_string())?);
            let left = decoder.read_to_end().map_err(|e| e.to_string())?.len();
            rest = &rest[rest.len() - left..];
        }
        Ok(out)
    })
}

/// The greeting of a new connection: the server's state vector (sync step 1) and, when
/// anyone is present, the current presence.
pub fn greeting(aw: &Awareness) -> Vec<Vec<u8>> {
    let sv = aw.doc().transact().state_vector();
    let mut out = vec![Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1()];
    if let Ok(update) = aw.update()
        && !update.clients.is_empty()
    {
        out.push(Message::Awareness(update).encode_v1());
    }
    out
}

/// What a frame led to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Frames for the sender.
    pub replies: Vec<Vec<u8>>,
    /// Frames for every other connection of the room.
    pub broadcast: Vec<Vec<u8>>,
    /// The document changed and must be saved.
    pub changed: bool,
    /// The update held something the editor's schema does not know; it was taken out.
    pub repaired: bool,
}

/// Applies one frame to the room's document and presence.
///
/// A connection without the right to write is still answered (sync step 1, presence), but
/// its document updates are dropped: nothing is applied and nothing is passed on. After a
/// writer's update the document is checked against the editor's schema (`schema::repair`);
/// what does not belong is taken out again, for everyone. Presence is what the session
/// says, not what the client says (`own_presence`). `clients` collects the presence ids
/// this connection announced, to remove them when it closes.
pub fn handle_frame(
    aw: &mut Awareness,
    shared: &mut Shared,
    conn: &Conn,
    clients: &mut HashSet<ClientID>,
    data: &[u8],
) -> Result<Outcome, Refused> {
    let mut out = Outcome::default();
    for msg in decode_frame(data)? {
        match msg {
            Message::Sync(SyncMessage::SyncStep1(sv)) => {
                let update = aw.doc().transact().encode_state_as_update_v1(&sv);
                out.replies
                    .push(Message::Sync(SyncMessage::SyncStep2(update)).encode_v1());
            }
            Message::Sync(SyncMessage::SyncStep2(update))
            | Message::Sync(SyncMessage::Update(update)) => {
                if !conn.can_write {
                    continue;
                }
                // An update adds at most about its own length to the state. Only when the
                // running sum reaches the limit is the state measured.
                if shared.size + update.len() > MAX_STATE {
                    shared.size = encoded_size(aw);
                    if shared.size + update.len() > MAX_STATE {
                        return Err(Refused::TooLarge);
                    }
                }
                let decoded = decode_update(&update)?;
                let before = aw.doc().transact().state_vector();
                let changed = {
                    let mut txn = aw.doc().transact_mut();
                    txn.apply_update(decoded).map_err(|e| e.to_string())?;
                    txn.has_changes()
                };
                if !changed {
                    continue;
                }
                shared.size += update.len();
                out.changed = true;
                let applied = aw.doc().transact().state_vector();
                if schema::repair(aw.doc()) {
                    out.repaired = true;
                    // The others get the change as it is now; the sender gets what was
                    // taken out of theirs.
                    let txn = aw.doc().transact();
                    let all = txn.encode_state_as_update_v1(&before);
                    let fix = txn.encode_state_as_update_v1(&applied);
                    shared.size += fix.len();
                    out.broadcast
                        .push(Message::Sync(SyncMessage::Update(all)).encode_v1());
                    out.replies
                        .push(Message::Sync(SyncMessage::Update(fix)).encode_v1());
                } else {
                    out.broadcast
                        .push(Message::Sync(SyncMessage::Update(update)).encode_v1());
                }
            }
            Message::Awareness(update) => {
                let update = own_presence(update, shared, conn, clients);
                if update.clients.is_empty() {
                    continue;
                }
                aw.apply_update(update.clone()).map_err(|e| e.to_string())?;
                let data = Message::Awareness(update).encode_v1();
                // The sender gets its update back, as from the reference server. The
                // y-websocket client closes a connection on which nothing arrived for 30 s;
                // its own presence heartbeat (every 15 s) keeps a quiet document connected.
                out.replies.push(data.clone());
                out.broadcast.push(data);
            }
            Message::AwarenessQuery => {
                if let Ok(update) = aw.update() {
                    out.replies.push(Message::Awareness(update).encode_v1());
                }
            }
            Message::Auth(_) | Message::Custom(..) => {}
        }
    }
    Ok(out)
}

/// A caret colour as the editor sends it: a hexadecimal colour and nothing else.
fn is_color(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 3 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The presence a connection may announce: entries for its own presence ids, saying who
/// its session says it is.
///
/// - An id that another connection announced is not this connection's to change or
///   withdraw, unless that connection belongs to the same principal (a browser that
///   reconnected before its old connection was noticed to be gone).
/// - Of what the client sent, only the cursor and the caret colour are kept. The name and
///   the person's id come from the session.
/// - Entries that are too large, not an object, or more ids than a browser has are dropped.
pub fn own_presence(
    update: AwarenessUpdate,
    shared: &mut Shared,
    conn: &Conn,
    clients: &mut HashSet<ClientID>,
) -> AwarenessUpdate {
    let mut kept = HashMap::new();
    for (client, entry) in update.clients {
        let foreign = shared
            .owners
            .get(&client)
            .is_some_and(|(id, principal)| *id != conn.id && *principal != conn.principal);
        if foreign {
            continue;
        }
        if entry.json.as_ref() == "null" {
            // Only what this connection (or its principal) announced can be withdrawn.
            if shared.owners.remove(&client).is_some() {
                clients.remove(&client);
                kept.insert(client, entry);
            }
            continue;
        }
        if entry.json.len() > MAX_PRESENCE
            || (!clients.contains(&client) && clients.len() >= MAX_PRESENCE_IDS)
        {
            continue;
        }
        let Ok(serde_json::Value::Object(sent)) = serde_json::from_str(&entry.json) else {
            continue;
        };
        let mut state = serde_json::Map::new();
        if let Some(cursor) = sent.get("cursor").filter(|c| c.is_object() || c.is_null()) {
            state.insert("cursor".into(), cursor.clone());
        }
        let color = sent
            .get("user")
            .and_then(|u| u.get("color"))
            .and_then(|c| c.as_str())
            .filter(|c| is_color(c));
        if let Some(color) = color {
            state.insert(
                "user".into(),
                serde_json::json!({ "name": conn.name, "color": color }),
            );
        }
        state.insert(
            "person".into(),
            serde_json::json!({ "id": conn.principal, "name": conn.name }),
        );
        shared.owners.insert(client, (conn.id, conn.principal));
        clients.insert(client);
        kept.insert(
            client,
            AwarenessUpdateEntry {
                clock: entry.clock,
                json: serde_json::Value::Object(state).to_string().into(),
            },
        );
    }
    AwarenessUpdate { clients: kept }
}

/// Removes the presence of a connection that closed; returns the frame that tells the
/// others, if there is anything to tell. An id that another connection of the same
/// principal has taken over meanwhile stays.
pub fn leave(
    aw: &mut Awareness,
    shared: &mut Shared,
    conn: u64,
    clients: &HashSet<ClientID>,
) -> Option<Vec<u8>> {
    let mine: Vec<ClientID> = clients
        .iter()
        .copied()
        .filter(|c| shared.owners.get(c).is_some_and(|(id, _)| *id == conn))
        .collect();
    if mine.is_empty() {
        return None;
    }
    for c in &mine {
        shared.owners.remove(c);
        aw.remove_state(*c);
    }
    aw.update_with_clients(mine)
        .ok()
        .map(|update| Message::Awareness(update).encode_v1())
}

/// Whether a connection's rights must be read again before its next update is applied:
/// when a permission change was logged for the object or one of its containers since the
/// last check, and in any case when the last check is five seconds old.
pub fn recheck_due(last_check: Instant, now: Instant, pending_permission_events: usize) -> bool {
    pending_permission_events > 0 || now.saturating_duration_since(last_check) >= RECHECK_EVERY
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
