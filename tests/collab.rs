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
    assert_eq!(
        ada.closed,
        Some(facets::collab::CLOSE_RELOAD),
        "client told to reload"
    );
    assert!(!has_state(&app, doc).await, "the change was dropped");
    assert_eq!(app.state.rooms.open_rooms().await, 0);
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
