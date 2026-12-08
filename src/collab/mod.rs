//! Collaborative rich text: documents, rooms, the y-sync protocol and persistence.
//!
//! A room is keyed by (object id, column id), the key of `richtext_state`. It lives in
//! memory while at least one connection is open (the application is a single process).
//! Changes are saved through `richtext_save_refs` two seconds after the last change and when the
//! last connection closes, in a transaction whose principal is the last writer.

pub mod doc;

use crate::db::{AppError, AppResult, begin_as, finish};
use crate::shutdown::Shutdown;
use axum::extract::ws::{CloseFrame, Message as WsMessage, Utf8Bytes, WebSocket};
use futures::{SinkExt, StreamExt};
use sqlx::{PgConnection, PgPool};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Notify, OnceCell, broadcast, mpsc, oneshot};
use uuid::Uuid;
use yrs::sync::{Awareness, AwarenessUpdate, Message, MessageReader, SyncMessage};
use yrs::updates::decoder::{Decode, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{ClientID, ReadTxn, Transact, Update};

pub type Key = (Uuid, i32);

/// How long after the last change a room is saved.
pub const SAVE_DELAY: Duration = Duration::from_secs(2);

/// Close code sent when the room was reloaded from the database: the client must drop its
/// local document and connect again.
pub const CLOSE_RELOAD: u16 = 4001;
/// Close code when a connection fell too far behind the room.
pub const CLOSE_LAGGED: u16 = 4002;

#[derive(Clone)]
enum Out {
    Msg { from: u64, data: Arc<Vec<u8>> },
    Reload,
}

#[derive(Default)]
struct RoomState {
    conns: usize,
    /// Incremented by every applied change; compared with `saved` to know what is dirty.
    version: u64,
    saved: u64,
    last_writer: Option<Uuid>,
}

/// What a room's saver task is asked to do.
enum Cmd {
    /// Save now if anything changed; answers false when the database refused.
    Save(oneshot::Sender<bool>),
    /// The room is closed: stop.
    Close,
}

/// One open rich-text value. None of its locks is ever held across an `.await`: they are
/// plain mutexes around in-memory state, and all saving goes through the room's saver task.
pub struct Room {
    pub key: Key,
    awareness: StdMutex<Awareness>,
    tx: broadcast::Sender<Out>,
    state: StdMutex<RoomState>,
    changed: Notify,
    closed: AtomicBool,
    saver: mpsc::UnboundedSender<Cmd>,
}

impl Room {
    fn is_dirty(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.version != s.saved
    }

    /// The current plain-text projection.
    pub async fn projection(&self) -> String {
        doc::projection(self.awareness.lock().unwrap().doc())
    }

    /// Asks the saver task to save now and waits for the outcome. False when the database
    /// refused the save.
    async fn save_now(&self) -> bool {
        let (reply, outcome) = oneshot::channel();
        if self.saver.send(Cmd::Save(reply)).is_err() {
            // The saver has stopped: the room is closed and has nothing left to save.
            return true;
        }
        outcome.await.unwrap_or(true)
    }

    /// Saves the document if it changed since the last save. Returns false when the
    /// database refused the save. Called by the saver task only, so saves never overlap.
    async fn save(&self, pool: &PgPool) -> bool {
        let (version, writer) = {
            let s = self.state.lock().unwrap();
            if s.version == s.saved {
                return true;
            }
            (s.version, s.last_writer)
        };
        let Some(writer) = writer else { return true };
        let (state, text, (mentions, embeds)) = {
            let aw = self.awareness.lock().unwrap();
            (
                doc::encode(aw.doc()),
                doc::projection(aw.doc()),
                doc::references(aw.doc()),
            )
        };
        let result: Result<(), sqlx::Error> = async {
            let mut tx = begin_as(pool, writer).await?;
            // With its references: edges to what it mentions and embeds, as far as the
            // writer can read them, and notifications for people newly mentioned.
            let saved = sqlx::query("select richtext_save_refs($1, $2, $3, $4, $5, $6)")
                .bind(self.key.0)
                .bind(self.key.1)
                .bind(&state)
                .bind(&text)
                .bind(&mentions)
                .bind(&embeds)
                .execute(&mut *tx)
                .await
                .map(|_| ());
            finish(tx, saved).await
        }
        .await;
        match result {
            Ok(()) => {
                let mut s = self.state.lock().unwrap();
                s.saved = s.saved.max(version);
                tracing::debug!(object = %self.key.0, column = self.key.1, "rich text saved");
                true
            }
            Err(e) => {
                tracing::warn!(object = %self.key.0, column = self.key.1, error = %e,
                    "rich text save refused; reloading the room");
                false
            }
        }
    }
}

/// A place in the registry: empty while the first connection loads the value.
type Entry = Arc<OnceCell<Arc<Room>>>;

/// All open rooms.
pub struct Rooms {
    map: StdMutex<HashMap<Key, Entry>>,
    pool: PgPool,
    next_conn: AtomicU64,
}

impl Rooms {
    pub fn new(pool: PgPool) -> Self {
        Rooms {
            map: StdMutex::new(HashMap::new()),
            pool,
            next_conn: AtomicU64::new(1),
        }
    }

    /// Joins the room, opening it (as `principal`, who may read it) when needed.
    async fn join(self: &Arc<Self>, key: Key, principal: Uuid) -> AppResult<Arc<Room>> {
        loop {
            let entry: Entry = {
                let mut map = self.map.lock().unwrap();
                let entry = map.entry(key).or_default().clone();
                match entry.get() {
                    Some(room) if !room.closed.load(Ordering::SeqCst) => {
                        room.state.lock().unwrap().conns += 1;
                        return Ok(room.clone());
                    }
                    Some(_) => {
                        // Closed and about to be removed: start over with a new entry.
                        map.remove(&key);
                        continue;
                    }
                    None => entry,
                }
            };
            // The value is loaded outside the registry lock. The entry lets exactly one
            // connection load it, so two first connections cannot both build the content.
            let opened = entry
                .get_or_try_init(|| self.open(key, principal))
                .await
                .cloned();
            let mut map = self.map.lock().unwrap();
            let current = map.get(&key).is_some_and(|e| Arc::ptr_eq(e, &entry));
            match opened {
                Ok(room) if current && !room.closed.load(Ordering::SeqCst) => {
                    room.state.lock().unwrap().conns += 1;
                    return Ok(room);
                }
                // Closed while we were joining: open it again.
                Ok(_) => continue,
                Err(e) => {
                    if current {
                        map.remove(&key);
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Loads the value and starts the room with its saver task.
    async fn open(self: &Arc<Self>, key: Key, principal: Uuid) -> AppResult<Arc<Room>> {
        let mut tx = begin_as(&self.pool, principal).await?;
        let loaded = load_value(&mut tx, key).await;
        let (state, text) = finish(tx, loaded).await?;
        let ydoc = match state {
            Some(bytes) => doc::load(&bytes)
                .map_err(|e| AppError::internal(&format!("stored rich text: {e}")))?,
            None => {
                let d = yrs::Doc::new();
                doc::fragment(&d);
                if !text.trim().is_empty() {
                    doc::fill_from_text(&d, &text);
                }
                d
            }
        };
        let (tx, _) = broadcast::channel(1024);
        let (saver, commands) = mpsc::unbounded_channel();
        let room = Arc::new(Room {
            key,
            awareness: StdMutex::new(Awareness::new(ydoc)),
            tx,
            state: StdMutex::new(RoomState::default()),
            changed: Notify::new(),
            closed: AtomicBool::new(false),
            saver,
        });
        self.spawn_saver(room.clone(), commands);
        Ok(room)
    }

    /// The room's saver task: saves 2 s after the last change, and at once when asked.
    fn spawn_saver(self: &Arc<Self>, room: Arc<Room>, mut commands: mpsc::UnboundedReceiver<Cmd>) {
        let rooms = self.clone();
        tokio::spawn(async move {
            loop {
                let mut asked = None;
                tokio::select! {
                    _ = room.changed.notified() => {
                        // Wait until the changes pause, unless a save is asked for.
                        loop {
                            tokio::select! {
                                _ = tokio::time::sleep(SAVE_DELAY) => break,
                                _ = room.changed.notified() => {}
                                cmd = commands.recv() => match cmd {
                                    Some(Cmd::Save(reply)) => {
                                        asked = Some(reply);
                                        break;
                                    }
                                    Some(Cmd::Close) | None => return,
                                },
                            }
                        }
                    }
                    cmd = commands.recv() => match cmd {
                        Some(Cmd::Save(reply)) => asked = Some(reply),
                        Some(Cmd::Close) | None => return,
                    },
                }
                let ok = room.save(&rooms.pool).await;
                match asked {
                    // Whoever asked deals with a refusal.
                    Some(reply) => {
                        let _ = reply.send(ok);
                    }
                    None if !ok => {
                        rooms.reload(&room);
                        return;
                    }
                    None => {}
                }
            }
        });
    }

    fn remove(map: &mut HashMap<Key, Entry>, room: &Arc<Room>) {
        let same = map
            .get(&room.key)
            .is_some_and(|e| e.get().is_some_and(|r| Arc::ptr_eq(r, room)));
        if same {
            map.remove(&room.key);
        }
    }

    /// Drops the room's pending changes: clients are told to reload, and the next
    /// connection opens the room again from the database.
    fn reload(&self, room: &Arc<Room>) {
        room.closed.store(true, Ordering::SeqCst);
        let _ = room.saver.send(Cmd::Close);
        Self::remove(&mut self.map.lock().unwrap(), room);
        let _ = room.tx.send(Out::Reload);
    }

    /// A connection left: when it was the last one, save and close the room.
    async fn leave(&self, room: &Arc<Room>) {
        let last = {
            let mut s = room.state.lock().unwrap();
            s.conns = s.conns.saturating_sub(1);
            s.conns == 0
        };
        if !last || room.closed.load(Ordering::SeqCst) {
            return;
        }
        if !room.save_now().await {
            self.reload(room);
            return;
        }
        let mut map = self.map.lock().unwrap();
        // Someone may have joined while we were saving.
        if room.state.lock().unwrap().conns == 0 {
            room.closed.store(true, Ordering::SeqCst);
            let _ = room.saver.send(Cmd::Close);
            Self::remove(&mut map, room);
        }
    }

    fn rooms(&self) -> Vec<Arc<Room>> {
        let map = self.map.lock().unwrap();
        map.values().filter_map(|e| e.get().cloned()).collect()
    }

    /// Saves every room with unsaved changes (on shutdown).
    pub async fn save_all(&self) {
        for room in self.rooms() {
            if room.is_dirty() && !room.save_now().await {
                tracing::warn!(object = %room.key.0, "unsaved rich text dropped at shutdown");
            }
        }
    }

    /// The number of open rooms (for tests).
    pub async fn open_rooms(&self) -> usize {
        self.rooms().len()
    }

    /// The room for `key` if it is open (for tests).
    pub async fn get(&self, key: Key) -> Option<Arc<Room>> {
        let map = self.map.lock().unwrap();
        map.get(&key).and_then(|e| e.get().cloned())
    }
}

/// The stored state and the projection of a rich-text value. NotFound when the object is
/// not readable, deleted, or the column is not a rich-text column of the object.
pub async fn load_value(conn: &mut PgConnection, key: Key) -> AppResult<(Option<Vec<u8>>, String)> {
    let (pg_table, pg_name) = rich_column(conn, key).await?;
    let state: Option<Vec<u8>> = sqlx::query_scalar(
        "select state from richtext_state where object_id = $1 and column_id = $2",
    )
    .bind(key.0)
    .bind(key.1)
    .fetch_optional(&mut *conn)
    .await?;
    let sql = format!(
        "select coalesce({}, '') from {} where object_id = $1",
        crate::model::tables::ident(&pg_name)?,
        crate::model::tables::ident(&pg_table)?
    );
    let text: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .persistent(false)
        .bind(key.0)
        .fetch_optional(&mut *conn)
        .await?;
    Ok((state, text.unwrap_or_default()))
}

/// (pg_table, pg_name) of a live, readable object's rich-text column.
pub async fn rich_column(conn: &mut PgConnection, key: Key) -> AppResult<(String, String)> {
    sqlx::query_as(
        "select f.pg_table, c.pg_name
         from object o
         join column_def c on c.facet_id = o.facet_id and c.id = $2
                          and c.kind = 'richtext' and c.dropped_at is null
         join facet_def f on f.id = c.facet_id
         where o.id = $1 and o.deleted_at is null",
    )
    .bind(key.0)
    .bind(key.1)
    .fetch_optional(conn)
    .await?
    .ok_or(AppError::NotFound)
}

// ---------------------------------------------------------------------------
// One connection
// ---------------------------------------------------------------------------

fn close(code: u16, reason: &'static str) -> WsMessage {
    WsMessage::Close(Some(CloseFrame {
        code,
        reason: Utf8Bytes::from_static(reason),
    }))
}

/// Serves one WebSocket connection of `principal` to the room `key` until it closes.
pub async fn serve(
    rooms: Arc<Rooms>,
    socket: WebSocket,
    key: Key,
    principal: Uuid,
    can_write: bool,
    shutdown: Shutdown,
) {
    let (mut sink, mut stream) = socket.split();
    let room = match rooms.join(key, principal).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(object = %key.0, error = ?e, "cannot open rich-text room");
            let _ = sink.send(close(1011, "cannot open")).await;
            return;
        }
    };
    let id = rooms.next_conn.fetch_add(1, Ordering::Relaxed);
    let mut rx = room.tx.subscribe();
    let mut clients: HashSet<ClientID> = HashSet::new();

    // Greeting: our state vector (sync step 1) and the current presence.
    let greeting = {
        let aw = room.awareness.lock().unwrap();
        let sv = aw.doc().transact().state_vector();
        let mut out = vec![Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1()];
        if let Ok(update) = aw.update()
            && !update.clients.is_empty()
        {
            out.push(Message::Awareness(update).encode_v1());
        }
        out
    };
    let mut ok = true;
    for m in greeting {
        if sink.send(WsMessage::Binary(m.into())).await.is_err() {
            ok = false;
        }
    }

    while ok {
        tokio::select! {
            incoming = stream.next() => match incoming {
                Some(Ok(WsMessage::Binary(data))) => {
                    match handle(&room, id, &data, principal, can_write, &mut clients).await {
                        Ok(replies) => {
                            for r in replies {
                                if sink.send(WsMessage::Binary(r.into())).await.is_err() {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            tracing::debug!(error = %e, "invalid y-sync message");
                            let _ = sink.send(close(1003, "invalid message")).await;
                            break;
                        }
                    }
                }
                Some(Ok(WsMessage::Ping(p))) => { let _ = sink.send(WsMessage::Pong(p)).await; }
                Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            out = rx.recv() => match out {
                Ok(Out::Msg { from, data }) if from != id => {
                    if sink.send(WsMessage::Binary(data.to_vec().into())).await.is_err() {
                        break;
                    }
                }
                Ok(Out::Msg { .. }) => {}
                Ok(Out::Reload) => {
                    let _ = sink.send(close(CLOSE_RELOAD, "reload")).await;
                    break;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let _ = sink.send(close(CLOSE_LAGGED, "resync")).await;
                    break;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = shutdown.wait() => {
                let _ = sink.send(close(1012, "restarting")).await;
                break;
            }
        }
    }

    // Remove this connection's presence and tell the others.
    if !clients.is_empty() {
        let mut aw = room.awareness.lock().unwrap();
        for c in &clients {
            aw.remove_state(*c);
        }
        if let Ok(update) = aw.update_with_clients(clients.iter().copied()) {
            let data = Message::Awareness(update).encode_v1();
            let _ = room.tx.send(Out::Msg {
                from: id,
                data: Arc::new(data),
            });
        }
    }
    rooms.leave(&room).await;
}

/// Handles one binary frame (possibly several messages); returns the direct replies.
async fn handle(
    room: &Arc<Room>,
    id: u64,
    data: &[u8],
    principal: Uuid,
    can_write: bool,
    clients: &mut HashSet<ClientID>,
) -> Result<Vec<Vec<u8>>, String> {
    let mut decoder = DecoderV1::from(data);
    let mut replies = Vec::new();
    let mut aw = room.awareness.lock().unwrap();
    for msg in MessageReader::new(&mut decoder) {
        match msg.map_err(|e| e.to_string())? {
            Message::Sync(SyncMessage::SyncStep1(sv)) => {
                let update = aw.doc().transact().encode_state_as_update_v1(&sv);
                replies.push(Message::Sync(SyncMessage::SyncStep2(update)).encode_v1());
            }
            Message::Sync(SyncMessage::SyncStep2(update))
            | Message::Sync(SyncMessage::Update(update)) => {
                if !can_write {
                    // Read-only connections receive changes but cannot make any.
                    continue;
                }
                let decoded = Update::decode_v1(&update).map_err(|e| e.to_string())?;
                let changed = {
                    let mut txn = aw.doc().transact_mut();
                    txn.apply_update(decoded).map_err(|e| e.to_string())?;
                    txn.has_changes()
                };
                if changed {
                    {
                        let mut s = room.state.lock().unwrap();
                        s.version += 1;
                        s.last_writer = Some(principal);
                    }
                    room.changed.notify_one();
                    let data = Message::Sync(SyncMessage::Update(update)).encode_v1();
                    let _ = room.tx.send(Out::Msg {
                        from: id,
                        data: Arc::new(data),
                    });
                }
            }
            Message::Awareness(update) => {
                remember_clients(&update, clients);
                aw.apply_update(update.clone()).map_err(|e| e.to_string())?;
                let data = Message::Awareness(update).encode_v1();
                // The sender gets its update back, as from the reference server. The
                // y-websocket client closes a connection on which nothing arrived for 30 s;
                // its own presence heartbeat (every 15 s) keeps a quiet document connected.
                replies.push(data.clone());
                let _ = room.tx.send(Out::Msg {
                    from: id,
                    data: Arc::new(data),
                });
            }
            Message::AwarenessQuery => {
                if let Ok(update) = aw.update() {
                    replies.push(Message::Awareness(update).encode_v1());
                }
            }
            Message::Auth(_) | Message::Custom(..) => {}
        }
    }
    Ok(replies)
}

fn remember_clients(update: &AwarenessUpdate, clients: &mut HashSet<ClientID>) {
    for (client, entry) in update.clients.iter() {
        if entry.json.as_ref() == "null" {
            clients.remove(client);
        } else {
            clients.insert(*client);
        }
    }
}
