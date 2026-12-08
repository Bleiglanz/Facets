//! References in rich text: saving a document records its mentions and embeds as edges,
//! drops stale ones and skips what the writer cannot read; the pages show them.

mod common;

use common::*;
use futures::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;
use yrs::sync::{Message, MessageReader, SyncMessage};
use yrs::types::xml::{Xml, XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::updates::decoder::{Decode, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{Doc, ReadTxn, Transact, Update};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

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
    r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// An editor: a yrs document synchronised over the collaboration socket.
struct Editor {
    ws: Ws,
    doc: Doc,
}

impl Editor {
    async fn open(app: &TestApp, cookie: &str, object: Uuid, column: i32) -> Editor {
        let url = app
            .url(&format!("/ws/rt/{object}/{column}"))
            .replace("http://", "ws://");
        let mut req = url.into_client_request().unwrap();
        req.headers_mut().insert("cookie", cookie.parse().unwrap());
        req.headers_mut()
            .insert("origin", app.url("").parse().unwrap());
        let (ws, _) = connect_async(req).await.unwrap();
        let doc = Doc::new();
        facets::collab::doc::fragment(&doc);
        let mut e = Editor { ws, doc };
        let sv = e.doc.transact().state_vector();
        e.send(Message::Sync(SyncMessage::SyncStep1(sv))).await;
        e.pump(Duration::from_millis(300)).await;
        e
    }

    async fn send(&mut self, m: Message) {
        self.ws
            .send(WsMessage::Binary(m.encode_v1().into()))
            .await
            .unwrap();
    }

    async fn pump(&mut self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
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
                Ok(Some(Ok(_))) => {}
                _ => return,
            }
        }
    }

    /// Replaces the whole text: one paragraph mentioning `mentions`, then one embedded
    /// view per id of `embeds`. Sent as one update.
    async fn write(&mut self, text: &str, mentions: &[Uuid], embeds: &[Uuid]) {
        let before = self.doc.transact().state_vector();
        {
            let frag = facets::collab::doc::fragment(&self.doc);
            let mut txn = self.doc.transact_mut();
            let len = frag.len(&txn);
            frag.remove_range(&mut txn, 0, len);
            let p = frag.push_back(
                &mut txn,
                XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(text).into()]),
            );
            for id in mentions {
                let m = p.push_back(&mut txn, XmlElementPrelim::empty("mention"));
                m.insert_attribute(&mut txn, "id", id.to_string());
            }
            for id in embeds {
                let e = frag.push_back(&mut txn, XmlElementPrelim::empty("embeddedView"));
                e.insert_attribute(&mut txn, "id", id.to_string());
            }
        }
        let update = self.doc.transact().encode_state_as_update_v1(&before);
        self.send(Message::Sync(SyncMessage::Update(update))).await;
    }

    /// Leaves; the last one to leave has the text saved at once.
    async fn close(mut self) {
        let _ = self.ws.close(None).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(_)) = self.ws.next().await {}
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The edges that start at `src`, as (kind, target), sorted.
async fn edges(app: &TestApp, src: Uuid) -> Vec<(String, Uuid)> {
    let mut owner = app.owner().await;
    sqlx::query_as("select kind, dst from edge where src = $1 order by kind, dst")
        .bind(src)
        .fetch_all(&mut owner)
        .await
        .unwrap()
}

/// Who was notified about `object`, and how.
async fn told(app: &TestApp, object: Uuid) -> Vec<(Uuid, String)> {
    let mut owner = app.owner().await;
    sqlx::query_as("select principal_id, kind from notification where object_id = $1 order by created_at, principal_id")
        .bind(object)
        .fetch_all(&mut owner)
        .await
        .unwrap()
}

fn sorted(mut v: Vec<(String, Uuid)>) -> Vec<(String, Uuid)> {
    v.sort();
    v
}

#[tokio::test]
async fn saving_a_document_records_exactly_its_mentions_and_embeds() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let ada_c = cookie(&app, "ada", "ada-password-1").await;
    let home = home(&app).await;
    let col = app
        .as_master::<i32>(
            "select c.id from column_def c join facet_def f on f.id = c.facet_id
             where f.name = 'document' and c.pg_name = 'body'",
            &[],
        )
        .await;

    let report = create_node(&app, &ada, home, "document").await;
    rename(&app, &ada, report, "Quarterly report").await;
    let notes = create_node(&app, &ada, home, "document").await;
    rename(&app, &ada, notes, "Meeting notes").await;
    let table = create_node(&app, &ada, home, "datatable").await;
    rename(&app, &ada, table, "Orders").await;
    let (s, v) = api_send(
        &app,
        &ada,
        Method::POST,
        "/ui/views",
        json!({"source": table, "name": "Count", "renderer": "chart"}),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let view: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    // Something Ada cannot read: Bob's private document.
    let secret = create_node(&app, &bob, home, "document").await;
    rename(&app, &bob, secret, "Bob's secret").await;
    app.restrict(bob_id, secret).await;
    assert_eq!(get_text(&app, &ada, &format!("/d/{secret}")).await.0, 404);

    // Ada writes: she mentions Bob, the notes and the secret, and embeds the view and the table.
    let mut e = Editor::open(&app, &ada_c, report, col).await;
    e.write(
        "See",
        &[
            bob_id,
            notes,
            secret,
            bob_id,
            Uuid::from_u128(0x0199_0000_0000_7000_8000_0000_0000_0001),
        ],
        &[view, table],
    )
    .await;
    e.close().await;
    assert_eq!(
        edges(&app, report).await,
        sorted(vec![
            ("embed".into(), view),
            ("embed".into(), table),
            ("mention".into(), bob_id),
            ("mention".into(), notes)
        ]),
        "exactly the readable targets; the secret and the unknown id are skipped"
    );
    // Bob is told he was mentioned; nobody else is.
    assert_eq!(
        told(&app, report).await,
        vec![(bob_id, "mention".to_string())]
    );

    // The pages show the links, under the reader's rights.
    let (_, page) = get_text(&app, &ada, &format!("/d/{notes}")).await;
    assert!(
        page.contains("Linked from")
            && page.contains("Mentioned in")
            && page.contains("Quarterly report"),
        "{page}"
    );
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}")).await;
    assert!(page.contains("Embedded in") && page.contains("Quarterly report"));
    let (_, page) = get_text(&app, &ada, &format!("/d/{report}")).await;
    assert!(
        !page.contains("data-linked"),
        "nothing links to the report itself"
    );
    // Bob's secret is not linked from anywhere, for him either.
    let (_, page) = get_text(&app, &bob, &format!("/d/{secret}")).await;
    assert!(!page.contains("Linked from"));
    // Someone who cannot read the report does not learn that it links to the notes.
    app.restrict(ada_id, report).await;
    let (_, page) = get_text(&app, &cy, &format!("/d/{notes}")).await;
    assert!(!page.contains("Linked from") && !page.contains("Quarterly report"));

    // Names and titles are resolved for the reader: Ada gets Bob and the notes, not the secret.
    let (s, refs) = api_get(
        &app,
        &ada,
        &format!("/ui/refs?ids={bob_id},{notes},{secret},nonsense"),
    )
    .await;
    assert_eq!(s, 200);
    let got: Vec<_> = refs
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["facet"].as_str().unwrap(), r["title"].as_str().unwrap()))
        .collect();
    assert_eq!(got, [("user", "bob"), ("document", "Meeting notes")]);
    assert_eq!(refs[1]["url"], format!("/d/{notes}"));
    let (_, refs) = api_get(&app, &bob, &format!("/ui/refs?ids={secret}")).await;
    assert_eq!(refs[0]["title"], "Bob's secret");

    // Ada edits: the notes and the table go, Cy comes.
    let mut e = Editor::open(&app, &ada_c, report, col).await;
    e.write("Now", &[bob_id, cy_id], &[view]).await;
    e.close().await;
    assert_eq!(
        edges(&app, report).await,
        sorted(vec![
            ("embed".into(), view),
            ("mention".into(), bob_id),
            ("mention".into(), cy_id)
        ]),
        "stale edges are gone"
    );
    // Bob is not told a second time, and Cy, who cannot read the report by now, not at all.
    assert_eq!(
        told(&app, report).await,
        vec![(bob_id, "mention".to_string())]
    );
    let (_, page) = get_text(&app, &ada, &format!("/d/{notes}")).await;
    assert!(!page.contains("Linked from"));
    // The table is still linked: through its view.
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}")).await;
    assert!(page.contains("Embedded in") && page.contains("Quarterly report"));

    // Everything removed: no edges remain.
    let mut e = Editor::open(&app, &ada_c, report, col).await;
    e.write("Plain", &[], &[]).await;
    e.close().await;
    assert_eq!(edges(&app, report).await, vec![]);
    app.stop().await;
}

#[tokio::test]
async fn an_embedded_view_is_described_only_to_those_who_can_read_its_source() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let table = create_node(&app, &ada, home, "datatable").await;
    rename(&app, &ada, table, "Orders").await;
    let space = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, space, "Support").await;
    let (_, v) = api_send(
        &app,
        &ada,
        Method::POST,
        "/ui/views",
        json!({"source": table, "name": "Count", "renderer": "chart"}),
    )
    .await;
    let view = v["id"].as_str().unwrap().to_string();

    // A saved view, and the built-in views of a table and of a space's tickets.
    let (s, e) = api_get(&app, &bob, &format!("/ui/embed/{view}")).await;
    assert_eq!(s, 200);
    assert_eq!(
        (
            e["name"].as_str(),
            e["renderer"].as_str(),
            e["source_title"].as_str(),
            e["saved"].as_bool()
        ),
        (Some("Count"), Some("chart"), Some("Orders"), Some(true))
    );
    assert_eq!(e["source"], table.to_string());
    assert_eq!(e["url"], format!("/t/{table}?view={view}"));
    let (_, e) = api_get(&app, &bob, &format!("/ui/embed/{table}")).await;
    assert_eq!(
        (
            e["renderer"].as_str(),
            e["saved"].as_bool(),
            e["tickets"].as_bool()
        ),
        (Some("grid"), Some(false), Some(false))
    );
    let (_, e) = api_get(&app, &bob, &format!("/ui/embed/{space}")).await;
    assert_eq!(
        (
            e["renderer"].as_str(),
            e["tickets"].as_bool(),
            e["source_title"].as_str()
        ),
        (Some("board"), Some(true), Some("Support"))
    );
    assert_eq!(
        api_get(
            &app,
            &bob,
            &format!(
                "/ui/embed/{}",
                Uuid::from_u128(0x0199_0000_0000_7000_8000_0000_0000_0001)
            )
        )
        .await
        .0,
        404
    );
    assert_eq!(
        api_get(&app, &bob, &format!("/ui/embed/{home}")).await.0,
        200,
        "the home space has tickets too"
    );

    // The picker: sources by title, then their views.
    let (_, list) = api_get(&app, &bob, "/ui/embed-sources?q=ord").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(
        (list[0]["id"].as_str(), list[0]["facet"].as_str()),
        (Some(table.to_string().as_str()), Some("datatable"))
    );
    let (_, list) = api_get(&app, &bob, "/ui/embed-sources?q=supp").await;
    assert_eq!(list[0]["facet"], "space");
    let (_, list) = api_get(&app, &bob, &format!("/ui/embed-views/{table}")).await;
    let names: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["All rows", "Count"]);
    assert_eq!(list[0]["id"], table.to_string());

    // A view's address leads to the page of its source.
    let none = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_store(true)
        .build()
        .unwrap();
    let r = none
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .form(&[
            ("username", "bob"),
            ("password", "bob-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    let r = none
        .get(app.url(&format!("/v/{view}")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], format!("/t/{table}?view={view}"));

    // Without rights on the source: nothing, for the view and for the table.
    app.restrict(ada_id, table).await;
    for path in [
        format!("/ui/embed/{view}"),
        format!("/ui/embed/{table}"),
        format!("/ui/embed-views/{table}"),
        format!("/v/{view}"),
    ] {
        assert_eq!(api_get(&app, &bob, &path).await.0, 404, "{path}");
    }
    let (_, list) = api_get(&app, &bob, "/ui/embed-sources?q=ord").await;
    assert_eq!(list, json!([]));
    let (_, refs) = api_get(&app, &bob, &format!("/ui/refs?ids={table},{view}")).await;
    assert_eq!(refs, json!([]));
    assert_eq!(
        api_get(&app, &ada, &format!("/ui/embed/{view}")).await.0,
        200
    );
    let _: Value = json!(null);
    app.stop().await;
}
