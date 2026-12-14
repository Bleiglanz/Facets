//! Collaborative editing over `/ws/rt/{object}/{column}` with a yrs client: sync, broadcast,
//! read-only connections, rights, saving (debounced, on close, on shutdown) and reload on
//! a refused save.

mod common;

use common::*;
use futures::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;
use yrs::sync::{Message, MessageReader, SyncMessage};
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::updates::decoder::{Decode, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{Doc, ReadTxn, Transact, Update};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Signs in and returns the session cookie header value.
async fn cookie(app: &TestApp, name: &str, password: &str) -> String {
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = c
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .form(&[("username", name), ("password", password), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    let set = r.headers()["set-cookie"].to_str().unwrap();
    set.split(';').next().unwrap().to_string()
}

struct Client {
    ws: Ws,
    doc: Doc,
    closed: Option<u16>,
    /// The presence entries received, by presence id, as the server sent them last.
    presence: std::collections::HashMap<u64, String>,
}

async fn connect(
    app: &TestApp,
    cookie: Option<&str>,
    origin: Option<&str>,
    object: Uuid,
    column: i32,
) -> Result<Client, u16> {
    let url = app
        .url(&format!("/ws/rt/{object}/{column}"))
        .replace("http://", "ws://");
    let mut req = url.into_client_request().unwrap();
    if let Some(c) = cookie {
        req.headers_mut().insert("cookie", c.parse().unwrap());
    }
    if let Some(o) = origin {
        req.headers_mut().insert("origin", o.parse().unwrap());
    }
    match connect_async(req).await {
        Ok((ws, _)) => {
            let doc = Doc::new();
            facets::collab::doc::fragment(&doc);
            Ok(Client {
                ws,
                doc,
                closed: None,
                presence: Default::default(),
            })
        }
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => Err(res.status().as_u16()),
        Err(e) => panic!("connect: {e}"),
    }
}

impl Client {
    async fn send(&mut self, m: Message) {
        self.ws
            .send(WsMessage::Binary(m.encode_v1().into()))
            .await
            .unwrap();
    }

    /// Processes incoming messages for `wait`, answering sync step 1 like y-websocket does.
    async fn pump(&mut self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() || self.closed.is_some() {
                return;
            }
            match tokio::time::timeout(left, self.ws.next()).await {
                Ok(Some(Ok(WsMessage::Binary(data)))) => {
                    let mut dec = DecoderV1::from(data.as_ref());
                    let mut replies = Vec::new();
                    for msg in MessageReader::new(&mut dec) {
                        match msg.unwrap() {
                            Message::Sync(SyncMessage::SyncStep1(sv)) => {
                                let u = self.doc.transact().encode_state_as_update_v1(&sv);
                                replies.push(Message::Sync(SyncMessage::SyncStep2(u)));
                            }
                            Message::Sync(SyncMessage::SyncStep2(u))
                            | Message::Sync(SyncMessage::Update(u)) => {
                                self.doc
                                    .transact_mut()
                                    .apply_update(Update::decode_v1(&u).unwrap())
                                    .unwrap();
                            }
                            Message::Awareness(u) => {
                                for (id, entry) in u.clients {
                                    self.presence.insert(id.get(), entry.json.to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                    for r in replies {
                        self.send(r).await;
                    }
                }
                Ok(Some(Ok(WsMessage::Close(frame)))) => {
                    self.closed = Some(frame.map(|f| u16::from(f.code)).unwrap_or(1005));
                }
                Ok(Some(Ok(_))) => {}
                Ok(None) | Ok(Some(Err(_))) => {
                    self.closed.get_or_insert(1006);
                }
                Err(_) => return,
            }
        }
    }

    /// Full handshake: our step 1, the server's step 2.
    async fn sync(&mut self) {
        let sv = self.doc.transact().state_vector();
        self.send(Message::Sync(SyncMessage::SyncStep1(sv))).await;
        self.pump(Duration::from_millis(300)).await;
    }

    fn text(&self) -> String {
        facets::collab::doc::projection(&self.doc)
    }

    /// Appends a paragraph and sends the change as an update.
    async fn append(&mut self, line: &str) {
        let before = self.doc.transact().state_vector();
        {
            let frag = facets::collab::doc::fragment(&self.doc);
            let mut txn = self.doc.transact_mut();
            frag.push_back(
                &mut txn,
                XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(line).into()]),
            );
        }
        let update = self.doc.transact().encode_state_as_update_v1(&before);
        self.send(Message::Sync(SyncMessage::Update(update))).await;
    }

    async fn close(mut self) {
        let _ = self.ws.close(None).await;
        // Drain until the server acknowledges.
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(_)) = self.ws.next().await {}
        })
        .await;
    }
}

async fn welcome(app: &TestApp) -> (Uuid, i32) {
    let doc = app
        .as_master::<Uuid>(
            "select object_id from document where title = 'Welcome'",
            &[],
        )
        .await;
    let col = app
        .as_master::<i32>(
            "select c.id from column_def c join facet_def f on f.id = c.facet_id
             where f.name = 'document' and c.pg_name = 'body'",
            &[],
        )
        .await;
    (doc, col)
}

async fn body_of(app: &TestApp, doc: Uuid) -> String {
    app.as_master::<String>(
        "select coalesce(body, '') from document where object_id = $1::uuid",
        &[&doc.to_string()],
    )
    .await
}

async fn has_state(app: &TestApp, obj: Uuid) -> bool {
    app.as_master::<bool>(
        "select exists (select 1 from richtext_state where object_id = $1::uuid)",
        &[&obj.to_string()],
    )
    .await
}

#[tokio::test]
async fn two_editors_share_one_document_and_it_is_saved() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let origin = app.url("");
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let bob_c = cookie(&app, "bob", "bob-password-1").await;
    let (doc, col) = welcome(&app).await;

    // The first connection opens the room; the server builds the seeded content.
    let mut ada = connect(&app, Some(&ada_c), Some(&origin), doc, col)
        .await
        .unwrap();
    ada.sync().await;
    assert!(
        ada.text().starts_with("This is the first document."),
        "{}",
        ada.text()
    );
    let mut bob = connect(&app, Some(&bob_c), Some(&origin), doc, col)
        .await
        .unwrap();
    bob.sync().await;
    assert_eq!(bob.text(), ada.text(), "both see the same, built once");
    assert_eq!(app.state.rooms.open_rooms().await, 1);

    // A change by Ada reaches Bob.
    ada.append("Written by Ada").await;
    bob.pump(Duration::from_millis(500)).await;
    assert!(bob.text().ends_with("Written by Ada"), "{}", bob.text());
    // Nothing is saved before the debounce; then state and projection are saved together.
    assert!(!has_state(&app, doc).await);
    tokio::time::sleep(Duration::from_millis(2600)).await;
    assert!(has_state(&app, doc).await);
    assert!(body_of(&app, doc).await.ends_with("Written by Ada"));

    // Bob's change, then everybody leaves: the last close saves at once.
    bob.append("And by Bob").await;
    ada.pump(Duration::from_millis(300)).await;
    assert!(ada.text().ends_with("And by Bob"));
    ada.close().await;
    bob.close().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        body_of(&app, doc)
            .await
            .ends_with("Written by Ada\nAnd by Bob")
    );
    assert_eq!(app.state.rooms.open_rooms().await, 0, "room closed");
    // The search index and the activity log see the change.
    let edits = app
        .as_master::<i64>(
            "select count(*) from op where object_id = $1::uuid",
            &[&doc.to_string()],
        )
        .await;
    assert!(edits >= 2);

    // Reopening loads the saved state.
    let mut again = connect(&app, Some(&ada_c), Some(&origin), doc, col)
        .await
        .unwrap();
    again.sync().await;
    assert!(again.text().ends_with("Written by Ada\nAnd by Bob"));
    again.close().await;
    app.stop().await;
}

#[tokio::test]
async fn read_only_and_unreadable_connections() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    app.create_user("eve", "eve-password-1").await;
    let origin = app.url("");
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let bob_c = cookie(&app, "bob", "bob-password-1").await;
    let eve_c = cookie(&app, "eve", "eve-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let doc = create_node(&app, &ada_http, home, "document").await;
    let (_, col) = welcome(&app).await;

    // Ada keeps the document to herself and gives Bob read access.
    app.exec_as(
        ada_id,
        &[
            ("select acl_override($1)", &[doc]),
            ("select acl_set_inherits($1, false)", &[doc]),
            ("select acl_grant($1, $2, 1)", &[doc, bob_id]),
        ],
    )
    .await;

    // Refusals: no session, foreign origin, unreadable, not a rich-text column.
    assert_eq!(
        connect(&app, None, Some(&origin), doc, col).await.err(),
        Some(401)
    );
    assert_eq!(
        connect(&app, Some(&ada_c), Some("http://evil.example"), doc, col)
            .await
            .err(),
        Some(403)
    );
    assert_eq!(
        connect(&app, Some(&ada_c), None, doc, col).await.err(),
        Some(403)
    );
    assert_eq!(
        connect(&app, Some(&eve_c), Some(&origin), doc, col)
            .await
            .err(),
        Some(404)
    );
    assert_eq!(
        connect(&app, Some(&ada_c), Some(&origin), doc, col + 999)
            .await
            .err(),
        Some(404)
    );
    assert_eq!(
        connect(&app, Some(&ada_c), Some(&origin), Uuid::new_v4(), col)
            .await
            .err(),
        Some(404)
    );

    let mut ada = connect(&app, Some(&ada_c), Some(&origin), doc, col)
        .await
        .unwrap();
    ada.sync().await;
    let mut bob = connect(&app, Some(&bob_c), Some(&origin), doc, col)
        .await
        .unwrap();
    bob.sync().await;

    // Bob's change is dropped: Ada never sees it and it is never saved.
    bob.append("Bob was here").await;
    ada.pump(Duration::from_millis(400)).await;
    assert!(!ada.text().contains("Bob was here"));
    // Ada's change still reaches Bob.
    ada.append("Ada's plan").await;
    bob.pump(Duration::from_millis(400)).await;
    assert!(bob.text().contains("Ada's plan"));
    ada.close().await;
    bob.close().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let body = body_of(&app, doc).await;
    assert_eq!(body, "Ada's plan");
    app.stop().await;
}

#[tokio::test]
async fn a_refused_save_reloads_the_room() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let origin = app.url("");
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let doc = create_node(&app, &ada_http, home, "document").await;
    let (_, col) = welcome(&app).await;

    let mut ada = connect(&app, Some(&ada_c), Some(&origin), doc, col)
        .await
        .unwrap();
    ada.sync().await;
    ada.append("Draft text").await;
    ada.pump(Duration::from_millis(200)).await;
    // The master withdraws Ada's access before the debounced save runs.
    let master = facets::auth::SYSTEM;
    app.exec_as(
        master,
        &[
            ("select acl_override($1)", &[doc]),
            ("select acl_set_inherits($1, false)", &[doc]),
        ],
    )
    .await;
    ada.pump(Duration::from_secs(4)).await;
    // The connection hears of the change before the save is tried (since part 3: it was
    // CLOSE_RELOAD after the refused save); the unsaved change is dropped all the same.
    assert_eq!(
        ada.closed,
        Some(facets::collab::CLOSE_RIGHTS),
        "client told that its rights changed"
    );
    assert!(!has_state(&app, doc).await, "the change was dropped");
    // The room goes once the connection has left and its last save was refused: the
    // client hears the close a moment before that.
    let asked = std::time::Instant::now();
    while app.state.rooms.open_rooms().await != 0 && asked.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(app.state.rooms.open_rooms().await, 0);
    assert!(
        !has_state(&app, doc).await,
        "and nothing was saved on the way out"
    );
    // Ada can no longer open it at all.
    assert_eq!(
        connect(&app, Some(&ada_c), Some(&origin), doc, col)
            .await
            .err(),
        Some(404)
    );
    app.stop().await;
}

#[tokio::test]
async fn rows_have_collaborative_fields_and_shutdown_saves() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let origin = app.url("");
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let contacts = app
        .as_master::<Uuid>(
            "select object_id from datatable where name = 'Contacts'",
            &[],
        )
        .await;
    let notes = app
        .as_master::<i32>(
            "select c.id from column_def c join datatable d on d.row_facet = c.facet_id
             where d.name = 'Contacts' and c.name = 'Notes'",
            &[],
        )
        .await;
    let (_, page) = api_get(&app, &ada_http, &format!("/api/tables/{contacts}/rows")).await;
    let row: Uuid = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["cells"][notes.to_string()] == "Met at the trade fair.")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let mut ada = connect(&app, Some(&ada_c), Some(&origin), row, notes)
        .await
        .unwrap();
    ada.sync().await;
    assert_eq!(ada.text(), "Met at the trade fair.");
    ada.append("Follow up in May").await;
    ada.pump(Duration::from_millis(200)).await;

    // SIGTERM: connections close and every dirty room is saved before exit.
    app.state.shutdown.trigger();
    ada.pump(Duration::from_millis(500)).await;
    assert_eq!(ada.closed, Some(1012));
    facets::server::finish(&app.state).await;
    let text = app
        .as_master::<String>(
            &format!(
                "select {} from {} where object_id = $1::uuid",
                app.as_master::<String>(
                    "select pg_name from column_def where id = $1::int",
                    &[&notes.to_string()]
                )
                .await,
                app.as_master::<String>(
                    "select f.pg_table from datatable d join facet_def f on f.id = d.row_facet where d.name = 'Contacts'",
                    &[]
                )
                .await
            ),
            &[&row.to_string()],
        )
        .await;
    assert_eq!(text, "Met at the trade fair.\nFollow up in May");
    app.stop().await;
}

/// The y-websocket client drops a connection on which nothing arrived for 30 s. Its own
/// presence heartbeat must therefore come back, or a quiet document reconnects forever.
#[tokio::test]
async fn a_lone_editor_gets_its_presence_update_back() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let origin = app.url("");
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let (doc, col) = welcome(&app).await;
    let mut ada = connect(&app, Some(&ada_c), Some(&origin), doc, col)
        .await
        .unwrap();
    ada.sync().await;

    let mut presence = yrs::sync::Awareness::new(Doc::new());
    presence
        .set_local_state(serde_json::json!({ "person": { "name": "ada" } }))
        .unwrap();
    let me = presence.client_id();
    ada.send(Message::Awareness(presence.update().unwrap()))
        .await;

    let mut echoed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !echoed {
        let Ok(Some(Ok(WsMessage::Binary(data)))) =
            tokio::time::timeout_at(deadline, ada.ws.next()).await
        else {
            break;
        };
        let mut dec = DecoderV1::from(data.as_ref());
        for msg in MessageReader::new(&mut dec) {
            if let Ok(Message::Awareness(update)) = msg {
                echoed |= update.clients.contains_key(&me);
            }
        }
    }
    assert!(echoed, "the presence update did not come back");
    ada.close().await;
    app.stop().await;
}

/// Opens a connection and takes the room's state.
async fn joined(app: &TestApp, cookie: &str, object: Uuid, column: i32) -> Client {
    let origin = app.url("");
    let mut c = connect(app, Some(cookie), Some(&origin), object, column)
        .await
        .unwrap();
    c.sync().await;
    c
}

/// A document of Ada's that only the given principal (besides her) can reach, with `rights`.
async fn shared_doc(
    app: &TestApp,
    ada: &reqwest::Client,
    ada_id: Uuid,
    with: Uuid,
    rights: i32,
) -> Uuid {
    let home = home(app).await;
    let doc = create_node(app, ada, home, "document").await;
    app.restrict(ada_id, doc).await;
    grant(app, ada_id, doc, with, rights).await;
    doc
}

/// The time the database's notification of a logged change takes to reach the server.
async fn notified() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

async fn grant(app: &TestApp, by: Uuid, obj: Uuid, to: Uuid, rights: i32) {
    let sql = format!("select acl_grant($1, $2, {rights})");
    app.exec_as(by, &[(&sql, &[obj, to])]).await;
}

/// Implementation3.md section 2, item 1: the rights a connection was opened with are not
/// relied on. From the moment they are lowered, nothing the connection sends is applied.
#[tokio::test]
async fn rights_withdrawn_while_connected_stop_the_updates() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let bob_c = cookie(&app, "bob", "bob-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let (_, col) = welcome(&app).await;
    let rights_changed = Some(facets::collab::CLOSE_RIGHTS);

    // --- Lowered on the document itself: "Can edit" to "Can comment".
    let doc = shared_doc(&app, &ada_http, ada_id, bob_id, 7).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut bob = joined(&app, &bob_c, doc, col).await;
    bob.append("Written while allowed").await;
    ada.pump(Duration::from_millis(400)).await;
    assert!(ada.text().contains("Written while allowed"));
    // Let the debounced save run, so that what follows is about new updates only.
    bob.pump(Duration::from_millis(2600)).await;
    assert!(body_of(&app, doc).await.contains("Written while allowed"));

    grant(&app, ada_id, doc, bob_id, 3).await;
    notified().await;
    bob.append("Written after the change").await;
    ada.pump(Duration::from_millis(600)).await;
    bob.pump(Duration::from_millis(600)).await;
    assert!(
        !ada.text().contains("after the change"),
        "an update sent after the rights were lowered was applied"
    );
    assert_eq!(
        bob.closed, rights_changed,
        "the client is told that its rights changed"
    );
    ada.pump(Duration::from_millis(2600)).await;
    assert_eq!(ada.closed, None, "nobody else is disturbed");
    let stored = body_of(&app, doc).await;
    assert!(
        stored.contains("Written while allowed") && !stored.contains("after the change"),
        "{stored}"
    );

    // The new connection is a reader's: still nothing is applied.
    let mut bob = joined(&app, &bob_c, doc, col).await;
    assert!(bob.text().contains("Written while allowed"));
    bob.append("Written as a commenter").await;
    ada.pump(Duration::from_millis(500)).await;
    assert!(!ada.text().contains("as a commenter"));

    // Raised again: the connection is told, and the next one writes.
    grant(&app, ada_id, doc, bob_id, 7).await;
    bob.pump(Duration::from_millis(800)).await;
    assert_eq!(
        bob.closed, rights_changed,
        "raising the level is announced too"
    );
    let mut bob = joined(&app, &bob_c, doc, col).await;
    bob.append("Written when allowed again").await;
    ada.pump(Duration::from_millis(500)).await;
    assert!(ada.text().contains("Written when allowed again"));
    bob.close().await;
    ada.close().await;

    // --- Lowered on a container: the document inherits from its space.
    let home = home(&app).await;
    let space = create_node(&app, &ada_http, home, "space").await;
    app.restrict(ada_id, space).await;
    grant(&app, ada_id, space, bob_id, 7).await;
    let inner = create_node(&app, &ada_http, space, "space").await;
    let doc = create_node(&app, &ada_http, inner, "document").await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut bob = joined(&app, &bob_c, doc, col).await;
    bob.append("In the space").await;
    ada.pump(Duration::from_millis(400)).await;
    assert!(ada.text().contains("In the space"));
    // This time the change comes before the debounced save of what Bob wrote.
    grant(&app, ada_id, space, bob_id, 1).await;
    notified().await;
    bob.append("After the space changed").await;
    ada.pump(Duration::from_millis(600)).await;
    bob.pump(Duration::from_millis(600)).await;
    assert!(!ada.text().contains("After the space changed"));
    assert_eq!(bob.closed, rights_changed);
    // What he wrote while he was allowed to is kept: another writer is still here, the
    // room is not thrown away, and the text is stored.
    ada.pump(Duration::from_millis(2600)).await;
    assert_eq!(ada.closed, None, "the room was reloaded");
    let stored = body_of(&app, doc).await;
    assert!(
        stored.contains("In the space") && !stored.contains("After the space"),
        "{stored}"
    );
    ada.close().await;

    // --- Lost without any change logged for the document: leaving a group. The rights
    // are read again every five seconds.
    let group = app
        .as_master::<Uuid>("select principal_create('group', 'editors')", &[])
        .await;
    let master = facets::auth::SYSTEM;
    app.exec_as(
        master,
        &[("select group_set_member($1, $2, true)", &[group, bob_id])],
    )
    .await;
    let doc = shared_doc(&app, &ada_http, ada_id, group, 7).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut bob = joined(&app, &bob_c, doc, col).await;
    bob.append("As a member").await;
    ada.pump(Duration::from_millis(400)).await;
    assert!(ada.text().contains("As a member"));
    app.exec_as(
        master,
        &[("select group_set_member($1, $2, false)", &[group, bob_id])],
    )
    .await;
    let left = std::time::Instant::now();
    let mut n = 0;
    while bob.closed.is_none() && left.elapsed() < Duration::from_secs(8) {
        n += 1;
        bob.append(&format!("Line {n} after leaving")).await;
        bob.pump(Duration::from_millis(500)).await;
    }
    assert!(
        bob.closed.is_some(),
        "the connection kept writing for 8 s after the rights were gone"
    );
    let stopped = left.elapsed();
    assert!(stopped <= Duration::from_millis(6000), "took {stopped:?}");
    // The connection is closed by its own check of the rights, every five seconds, or by
    // the check before a frame when a change was logged, whichever comes first. So what
    // was sent within those five seconds may have been applied, and nothing after.
    ada.pump(Duration::from_millis(500)).await;
    assert!(n >= 1 && ada.closed.is_none());
    ada.close().await;
    app.stop().await;
}

/// A presence update of presence id `id`, as a client would send it.
fn presence(id: u64, clock: u32, state: &str) -> Message {
    use yrs::sync::awareness::AwarenessUpdateEntry;
    Message::Awareness(yrs::sync::AwarenessUpdate {
        clients: std::collections::HashMap::from([(
            yrs::ClientID::new(id),
            AwarenessUpdateEntry {
                clock,
                json: state.into(),
            },
        )]),
    })
}

/// Security review, finding F4: rights that go with a group membership end with it, also
/// for a connection that only listens. Leaving a group changes no object, so no change
/// is logged for the document: the connection asks again by itself.
#[tokio::test]
async fn a_reader_removed_from_a_group_stops_receiving_edits() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let rita_id = app.create_user("rita", "rita-password-1").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let rita_c = cookie(&app, "rita", "rita-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let (_, col) = welcome(&app).await;
    let group: Uuid = app
        .as_master("select principal_create('group', 'readers')", &[])
        .await;
    app.exec_as(
        facets::auth::SYSTEM,
        &[("select group_set_member($1, $2, true)", &[group, rita_id])],
    )
    .await;
    let doc = shared_doc(&app, &ada_http, ada_id, group, 1).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut rita = joined(&app, &rita_c, doc, col).await;
    ada.append("While she is a member").await;
    rita.pump(Duration::from_millis(400)).await;
    assert!(rita.text().contains("While she is a member"));

    app.exec_as(
        facets::auth::SYSTEM,
        &[("select group_set_member($1, $2, false)", &[group, rita_id])],
    )
    .await;
    // Within the time of one check (5 s) the connection is closed, though it sent nothing.
    rita.pump(Duration::from_millis(6500)).await;
    assert_eq!(rita.closed, Some(facets::collab::CLOSE_RIGHTS));
    ada.append("After she left").await;
    ada.pump(Duration::from_millis(300)).await;
    assert_eq!(ada.closed, None);
    assert!(!rita.text().contains("After she left"));
    let origin = app.url("");
    assert_eq!(
        connect(&app, Some(&rita_c), Some(&origin), doc, col)
            .await
            .err(),
        Some(404)
    );
    ada.close().await;
    app.stop().await;
}

/// Security review, finding F5: who is present is what the sessions say. A client cannot
/// appear under another name, as another person, or change somebody else's entry.
#[tokio::test]
async fn presence_names_come_from_the_session() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let rita_id = app.create_user("rita", "rita-password-1").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let rita_c = cookie(&app, "rita", "rita-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let (_, col) = welcome(&app).await;
    // Rita reads only.
    let doc = shared_doc(&app, &ada_http, ada_id, rita_id, 1).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut rita = joined(&app, &rita_c, doc, col).await;
    ada.send(presence(
        7,
        1,
        r##"{"user":{"name":"ada","color":"#2563eb"},"person":{"name":"ada"}}"##,
    ))
    .await;
    let forged = format!(
        r##"{{"user":{{"name":"system (administrator)","color":"#ff0000"}},"person":{{"id":"{ada_id}","name":"ada"}}}}"##
    );
    rita.send(presence(8, 1, &forged)).await;
    // And Ada's own entry, overwritten and withdrawn by Rita.
    rita.send(presence(
        7,
        50,
        r##"{"user":{"name":"gone","color":"#000000"}}"##,
    ))
    .await;
    rita.send(presence(7, 51, "null")).await;
    ada.pump(Duration::from_millis(500)).await;
    rita.pump(Duration::from_millis(500)).await;

    let seen: serde_json::Value = serde_json::from_str(&ada.presence[&8]).unwrap();
    assert_eq!(
        seen,
        serde_json::json!({
            "user": {"name": "rita", "color": "#ff0000"},
            "person": {"id": rita_id, "name": "rita"},
        })
    );
    let hers: serde_json::Value = serde_json::from_str(&rita.presence[&7]).unwrap();
    assert_eq!(
        hers["person"],
        serde_json::json!({"id": ada_id, "name": "ada"})
    );
    assert_eq!(hers["user"]["name"], "ada");
    // A newcomer is greeted with the same.
    let mut late = joined(&app, &ada_c, doc, col).await;
    late.pump(Duration::from_millis(300)).await;
    assert_eq!(late.presence.len(), 2);
    assert!(
        late.presence[&7].contains("\"name\":\"ada\""),
        "{:?}",
        late.presence
    );
    assert!(
        !late.presence[&8].contains("administrator"),
        "{:?}",
        late.presence
    );
    late.close().await;
    rita.close().await;
    ada.close().await;
    app.stop().await;
}

/// Security review, decision D11: the server takes out of a writer's update what the
/// editor could not have made, for everyone and in what is stored.
#[tokio::test]
async fn content_outside_the_editors_schema_is_removed_by_the_server() {
    use yrs::Xml;
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let bob_c = cookie(&app, "bob", "bob-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let (_, col) = welcome(&app).await;
    let doc = shared_doc(&app, &ada_http, ada_id, bob_id, 7).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut bob = joined(&app, &bob_c, doc, col).await;

    // Bob's client is not the editor: it sends what it likes.
    let before = bob.doc.transact().state_vector();
    {
        let frag = facets::collab::doc::fragment(&bob.doc);
        let mut txn = bob.doc.transact_mut();
        frag.push_back(
            &mut txn,
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new("Honest text").into()]),
        );
        let frame = frag.push_back(&mut txn, XmlElementPrelim::empty("iframe"));
        frame.insert_attribute(&mut txn, "src", "https://evil.example/");
        let image = frag.push_back(&mut txn, XmlElementPrelim::empty("image"));
        image.insert_attribute(&mut txn, "src", "https://evil.example/pixel.png");
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "style", "position:fixed;inset:0");
    }
    let update = bob.doc.transact().encode_state_as_update_v1(&before);
    bob.send(Message::Sync(SyncMessage::Update(update))).await;
    ada.pump(Duration::from_millis(500)).await;
    bob.pump(Duration::from_millis(500)).await;

    for (who, d) in [("the other editor", &ada.doc), ("the sender", &bob.doc)] {
        assert!(
            facets::collab::schema::valid(d),
            "{who} holds invalid content"
        );
        let xml = {
            use yrs::GetString;
            facets::collab::doc::fragment(d).get_string(&d.transact())
        };
        assert!(xml.contains("Honest text"), "{who}: {xml}");
        assert!(
            !xml.contains("iframe") && !xml.contains("evil.example") && !xml.contains("style"),
            "{who}: {xml}"
        );
    }
    // What is stored is the repaired document.
    ada.pump(Duration::from_millis(2600)).await;
    assert!(body_of(&app, doc).await.contains("Honest text"));
    let stored: Vec<u8> = app
        .as_master(
            "select state from richtext_state where object_id = $1::uuid",
            &[&doc.to_string()],
        )
        .await;
    let loaded = facets::collab::doc::load(&stored).unwrap();
    assert!(facets::collab::schema::valid(&loaded));
    bob.close().await;
    ada.close().await;
    app.stop().await;
}

/// Security review, finding F11: a document does not grow without limit. The update that
/// would take it past the limit is refused and its connection closed; the rest stays.
#[tokio::test]
async fn a_document_has_a_size_limit() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let bob_c = cookie(&app, "bob", "bob-password-1").await;
    let ada_http = app.login("ada", "ada-password-1").await;
    let (_, col) = welcome(&app).await;
    let doc = shared_doc(&app, &ada_http, ada_id, bob_id, 7).await;
    let mut ada = joined(&app, &ada_c, doc, col).await;
    let mut bob = joined(&app, &bob_c, doc, col).await;
    ada.append("Small").await;
    let megabyte = "x".repeat(1024 * 1024);
    for _ in 0..5 {
        if bob.closed.is_some() {
            break;
        }
        bob.append(&megabyte).await;
        bob.pump(Duration::from_millis(400)).await;
    }
    assert_eq!(bob.closed, Some(facets::collab::CLOSE_TOO_LARGE));
    ada.pump(Duration::from_millis(800)).await;
    assert_eq!(ada.closed, None);
    let size = facets::collab::doc::encode(&ada.doc).len();
    assert!(
        size <= facets::collab::protocol::MAX_STATE && size > 3 * 1024 * 1024,
        "{size}"
    );
    // A message larger than a whole document may be is not even read.
    let mut again = joined(&app, &bob_c, doc, col).await;
    let huge = vec![0u8; facets::collab::MAX_MESSAGE + 1024];
    let _ = again.ws.send(WsMessage::Binary(huge.into())).await;
    again.pump(Duration::from_millis(800)).await;
    assert!(again.closed.is_some(), "an oversized message was accepted");
    ada.close().await;
    app.stop().await;
}
