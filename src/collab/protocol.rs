//! The y-sync protocol as pure functions: frames in, replies and broadcasts out.
//!
//! Nothing here touches a socket, a room or the database. A frame is the payload of one
//! binary WebSocket message and may hold several protocol messages.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};
use yrs::sync::{Awareness, AwarenessUpdate, Message, SyncMessage};
use yrs::updates::decoder::{Decode, Decoder, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{ClientID, ReadTxn, Transact, Update};

/// The longest a connection's rights go unchecked while it sends updates.
pub const RECHECK_EVERY: Duration = Duration::from_secs(5);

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
}

/// Applies one frame to the room's document and presence.
///
/// A connection without the right to write is still answered (sync step 1, presence), but
/// its document updates are dropped: nothing is applied and nothing is passed on.
/// `clients` collects the presence ids this connection announced, to remove them when it
/// closes.
pub fn handle_frame(
    aw: &mut Awareness,
    data: &[u8],
    can_write: bool,
    clients: &mut HashSet<ClientID>,
) -> Result<Outcome, String> {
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
                if !can_write {
                    continue;
                }
                let decoded = decode_update(&update)?;
                let changed = {
                    let mut txn = aw.doc().transact_mut();
                    txn.apply_update(decoded).map_err(|e| e.to_string())?;
                    txn.has_changes()
                };
                if changed {
                    out.changed = true;
                    out.broadcast
                        .push(Message::Sync(SyncMessage::Update(update)).encode_v1());
                }
            }
            Message::Awareness(update) => {
                remember_clients(&update, clients);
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

/// Keeps track of which presence ids a connection announced; "null" withdraws one.
pub fn remember_clients(update: &AwarenessUpdate, clients: &mut HashSet<ClientID>) {
    for (client, entry) in update.clients.iter() {
        if entry.json.as_ref() == "null" {
            clients.remove(client);
        } else {
            clients.insert(*client);
        }
    }
}

/// Removes the presence of a connection that closed; returns the frame that tells the
/// others, if there is anything to tell.
pub fn leave(aw: &mut Awareness, clients: &HashSet<ClientID>) -> Option<Vec<u8>> {
    if clients.is_empty() {
        return None;
    }
    for c in clients {
        aw.remove_state(*c);
    }
    aw.update_with_clients(clients.iter().copied())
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
