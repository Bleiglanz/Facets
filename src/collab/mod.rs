//! Collaborative rich text: documents, rooms, the y-sync protocol and persistence.
//!
//! A room is keyed by (object id, column id), the key of `richtext_state`. It lives in
//! memory while at least one connection is open (the application is a single process).
//! Changes are saved through `richtext_save_refs` two seconds after the last change and when the
//! last connection closes, in a transaction whose principal is the last writer.

pub mod doc;
pub mod protocol;
pub mod schema;

use crate::db::{AppError, AppResult, begin_as, finish};
use crate::shutdown::Shutdown;
use axum::extract::ws::{CloseFrame, Message as WsMessage, Utf8Bytes, WebSocket};
use futures::{SinkExt, StreamExt};
use sqlx::{PgConnection, PgPool};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OnceCell, broadcast, mpsc, oneshot};
use uuid::Uuid;
use yrs::ClientID;
use yrs::sync::Awareness;

pub type Key = (Uuid, i32);

/// How long after the last change a room is saved.
pub const SAVE_DELAY: Duration = Duration::from_secs(2);

/// Close code sent when the room was reloaded from the database: the client must drop its
/// local document and connect again.
pub const CLOSE_RELOAD: u16 = 4001;
/// Close code: the caller's rights on the object changed while the connection was open.
/// The client asks the server what it may do now and connects again.
pub const CLOSE_RIGHTS: u16 = 4003;
/// Close code when a connection fell too far behind the room.
pub const CLOSE_LAGGED: u16 = 4002;
/// Close code: the session behind the connection is over; the client must not reconnect
/// (it asks the server whether it is still signed in).
pub const CLOSE_SESSION_OVER: u16 = 4401;
/// The update would make the document larger than `protocol::MAX_STATE`. The client's
/// change is not kept; it starts over from the server's state.
pub const CLOSE_TOO_LARGE: u16 = 4413;
/// The largest WebSocket message a client may send: a whole document and some room.
pub const MAX_MESSAGE: usize = protocol::MAX_STATE + 64 * 1024;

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
    /// The connections that may write, by connection id: who else can save the room when
    /// the last writer no longer may (their rights were lowered before the save ran).
    writers: Vec<(u64, Uuid)>,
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
    /// Who announced which presence id, and the size of the state. Locked after
    /// `awareness`, never before it.
    shared: StdMutex<protocol::Shared>,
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
        let (version, writer, others) = {
            let s = self.state.lock().unwrap();
            if s.version == s.saved {
                return true;
            }
            let others: Vec<Uuid> = s.writers.iter().map(|w| w.1).collect();
            (s.version, s.last_writer, others)
        };
        let Some(writer) = writer else { return true };
        // The last writer first; when the database refuses them (their rights were
        // lowered after they wrote), the people who are writing here now.
        let mut candidates = vec![writer];
        for o in others {
            if !candidates.contains(&o) {
                candidates.push(o);
            }
        }
        let (state, text, (mentions, embeds)) = {
            let aw = self.awareness.lock().unwrap();
            (
                doc::encode(aw.doc()),
                doc::projection(aw.doc()),
                doc::references(aw.doc()),
            )
        };
        let mut result: Result<(), sqlx::Error> = Ok(());
        for writer in candidates {
            result = async {
                let mut tx = begin_as(pool, writer).await?;
                // With its references: edges to what it mentions and embeds, as far as
                // the writer can read them, and notifications for people newly mentioned.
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
            if result.is_ok() {
                break;
            }
        }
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
        let size = state.as_ref().map_or(0, Vec::len);
        let ydoc = match state {
            Some(bytes) => {
                let d = doc::load(&bytes)
                    .map_err(|e| AppError::internal(&format!("stored rich text: {e}")))?;
                // What was stored before the server checked documents is checked now.
                if schema::repair(&d) {
                    tracing::warn!(object = %key.0, column = key.1,
                        "stored rich text held content outside the editor's schema; removed");
                }
                d
            }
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
            shared: StdMutex::new(protocol::Shared {
                size,
                ..Default::default()
            }),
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

/// What a connection may do with its object right now, and whose changes can alter that:
/// the object and the containers above it, as far as the principal can see them.
struct Access {
    read: bool,
    write: bool,
    watch: HashSet<Uuid>,
}

/// Reads the principal's rights on the object again (never taken from an earlier answer).
async fn access(pool: &PgPool, principal: Uuid, object: Uuid) -> AppResult<Access> {
    let mut tx = begin_as(pool, principal).await?;
    let read: AppResult<(i32, Vec<Uuid>)> = async {
        let rights = crate::model::nodes::my_rights(&mut tx, object).await?;
        let chain: Vec<Uuid> = sqlx::query_scalar(
            "with recursive up as (
               select id, container_id from object where id = $1
               union all
               select o.id, o.container_id from object o join up u on o.id = u.container_id)
             select id from up",
        )
        .bind(object)
        .fetch_all(&mut *tx)
        .await?;
        Ok((rights, chain))
    }
    .await;
    let (rights, chain) = finish(tx, read).await?;
    let mut watch: HashSet<Uuid> = chain.into_iter().collect();
    watch.insert(object);
    Ok(Access {
        read: rights & 1 != 0,
        write: rights & 4 != 0,
        watch,
    })
}

/// Serves one WebSocket connection of `principal` to the room `key` until it closes.
///
/// `can_write` is what the principal could do when the connection was accepted. It is not
/// relied on: the rights are read again when a change is logged for the object or one of
/// its containers (`changes`), before a frame is applied when one was logged meanwhile,
/// and every five seconds in any case (`protocol::RECHECK_EVERY`), also for a connection
/// that only listens: leaving a group changes rights without a change of the object. When
/// they differ, the connection is closed with [`CLOSE_RIGHTS`] and nothing more of it is
/// applied or sent to it.
#[allow(clippy::too_many_arguments)]
pub async fn serve(
    rooms: Arc<Rooms>,
    socket: WebSocket,
    key: Key,
    principal: Uuid,
    name: String,
    can_write: bool,
    shutdown: Shutdown,
    mut slot: crate::hub::Slot,
    mut changes: broadcast::Receiver<crate::hub::Sent>,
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
    let conn = protocol::Conn {
        id,
        principal,
        name,
        can_write,
    };
    let mut recheck = tokio::time::interval_at(
        tokio::time::Instant::now() + protocol::RECHECK_EVERY,
        protocol::RECHECK_EVERY,
    );
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut rx = room.tx.subscribe();
    let mut clients: HashSet<ClientID> = HashSet::new();

    // Greeting: our state vector (sync step 1) and the current presence.
    let greeting = protocol::greeting(&room.awareness.lock().unwrap());
    let mut ok = true;
    for m in greeting {
        if sink.send(WsMessage::Binary(m.into())).await.is_err() {
            ok = false;
        }
    }

    // Whose changes can alter this connection's rights. Before it is known, any change does.
    let mut watch: Option<HashSet<Uuid>> = None;
    let mut checked = Instant::now();
    let mut feed_open = true;
    // Reads the rights again; false when they are no longer what the connection has.
    macro_rules! still_allowed {
        () => {{
            checked = Instant::now();
            match access(&rooms.pool, principal, key.0).await {
                Ok(a) => {
                    let same = a.read && a.write == can_write;
                    watch = Some(a.watch);
                    same
                }
                Err(e) => {
                    tracing::debug!(object = %key.0, error = ?e, "rights could not be read again");
                    false
                }
            }
        }};
    }
    let concerns = |watch: &Option<HashSet<Uuid>>, c: &crate::hub::Change| {
        watch.as_ref().is_none_or(|w| w.contains(&c.object))
    };
    if ok && !still_allowed!() {
        let _ = sink.send(close(CLOSE_RIGHTS, "rights changed")).await;
        ok = false;
    }
    if ok && can_write {
        room.state.lock().unwrap().writers.push((id, principal));
    }

    while ok {
        tokio::select! {
            incoming = stream.next() => match incoming {
                Some(Ok(WsMessage::Binary(data))) => {
                    // Permission changes that were logged but not yet looked at.
                    let mut pending = 0;
                    loop {
                        match changes.try_recv() {
                            Ok(crate::hub::Sent::Change { change, .. }) => {
                                pending += usize::from(concerns(&watch, &change))
                            }
                            // Changes were missed: any of them may concern this connection.
                            Ok(crate::hub::Sent::Resync { .. }) => pending += 1,
                            Err(broadcast::error::TryRecvError::Lagged(_)) => pending += 1,
                            Err(_) => break,
                        }
                    }
                    if protocol::recheck_due(checked, Instant::now(), pending) && !still_allowed!() {
                        // The frame is not applied.
                        let _ = sink.send(close(CLOSE_RIGHTS, "rights changed")).await;
                        break;
                    }
                    match handle(&room, &conn, &data, &mut clients) {
                        Err(protocol::Refused::TooLarge) => {
                            tracing::warn!(object = %key.0, principal = %principal,
                                "an update would make the document too large; refused");
                            let _ = sink.send(close(CLOSE_TOO_LARGE, "too large")).await;
                            break;
                        }
                        Err(protocol::Refused::Invalid(e)) => {
                            tracing::debug!(error = %e, "invalid y-sync message");
                            let _ = sink.send(close(1003, "invalid message")).await;
                            break;
                        }
                        Ok(replies) => {
                            for r in replies {
                                if sink.send(WsMessage::Binary(r.into())).await.is_err() {
                                    ok = false;
                                    break;
                                }
                            }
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
            change = changes.recv(), if feed_open => {
                let look = match change {
                    Ok(crate::hub::Sent::Change { change, .. }) => concerns(&watch, &change),
                    Ok(crate::hub::Sent::Resync { .. }) => true,
                    Err(broadcast::error::RecvError::Lagged(_)) => true,
                    Err(broadcast::error::RecvError::Closed) => {
                        feed_open = false;
                        false
                    }
                };
                if look && !still_allowed!() {
                    let _ = sink.send(close(CLOSE_RIGHTS, "rights changed")).await;
                    break;
                }
            }
            _ = recheck.tick() => {
                if !still_allowed!() {
                    let _ = sink.send(close(CLOSE_RIGHTS, "rights changed")).await;
                    break;
                }
            }
            _ = shutdown.wait() => {
                let _ = sink.send(close(1012, "restarting")).await;
                break;
            }
            _ = &mut slot.ended => {
                // Signed out, replaced at login, password changed, deactivated or expired.
                let _ = sink.send(close(CLOSE_SESSION_OVER, "session over")).await;
                break;
            }
        }
    }

    room.state.lock().unwrap().writers.retain(|w| w.0 != id);
    // Remove this connection's presence and tell the others.
    let farewell = {
        let mut aw = room.awareness.lock().unwrap();
        let mut shared = room.shared.lock().unwrap();
        protocol::leave(&mut aw, &mut shared, id, &clients)
    };
    if let Some(data) = farewell {
        let _ = room.tx.send(Out::Msg {
            from: id,
            data: Arc::new(data),
        });
    }
    rooms.leave(&room).await;
}

/// Handles one binary frame (possibly several messages); returns the direct replies.
fn handle(
    room: &Arc<Room>,
    conn: &protocol::Conn,
    data: &[u8],
    clients: &mut HashSet<ClientID>,
) -> Result<Vec<Vec<u8>>, protocol::Refused> {
    let out = {
        let mut aw = room.awareness.lock().unwrap();
        let mut shared = room.shared.lock().unwrap();
        protocol::handle_frame(&mut aw, &mut shared, conn, clients, data)?
    };
    if out.repaired {
        tracing::warn!(object = %room.key.0, column = room.key.1, principal = %conn.principal,
            "an update held content outside the editor's schema; removed");
    }
    if out.changed {
        {
            let mut s = room.state.lock().unwrap();
            s.version += 1;
            s.last_writer = Some(conn.principal);
        }
        room.changed.notify_one();
    }
    for data in out.broadcast {
        let _ = room.tx.send(Out::Msg {
            from: conn.id,
            data: Arc::new(data),
        });
    }
    Ok(out.replies)
}
