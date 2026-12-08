//! The quiet-period stall (implementation2.md section 1): replays what a browser session
//! does around real idle gaps and fails if any request takes longer than a second.
//!
//! One round: open a document, type, leave; open a table page and stay 20 s; create a table
//! and add a column at once; visit the admin pages and the trash; do nothing for 70 s; open
//! a document. Five rounds, about eight minutes.
//!
//! The stall was never inside the server: the browser ran out of connections. The client
//! here therefore behaves like Chrome in the two ways that matter:
//!
//! - It opens at most six connections to the host. A request that finds all six in use
//!   waits, and that wait counts as part of the request.
//! - A full-page navigation keeps the old page in the back/forward cache, and with it the
//!   page's event stream, for up to 60 s or until the server ends the stream. (The page
//!   script of part 1 did not close the stream when its page was hidden.)

mod common;

use common::*;
use futures::{SinkExt, StreamExt};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;
use yrs::sync::{Message, SyncMessage};
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::updates::encoder::Encode;
use yrs::{Doc, ReadTxn, Transact};

const LIMIT: Duration = Duration::from_secs(1);
const ROUNDS: usize = 5;
const STAY_ON_TABLE: Duration = Duration::from_secs(20);
const QUIET: Duration = Duration::from_secs(70);
/// Chrome's limit of HTTP/1.1 connections per host.
const CONNECTIONS_PER_HOST: usize = 6;
/// How long Chrome keeps a page with an open request in its back/forward cache.
const CACHED_PAGE_LIFETIME: Duration = Duration::from_secs(60);

/// An open event stream: holds one of the browser's connections until the server ends it or
/// the browser closes it.
struct Stream(JoinHandle<()>);

impl Stream {
    fn open(mut res: reqwest::Response, connection: OwnedSemaphorePermit) -> Stream {
        Stream(tokio::spawn(async move {
            let _connection = connection;
            while let Ok(Some(_)) = res.chunk().await {}
        }))
    }

    fn close(&self) {
        self.0.abort();
    }
}

/// What a browser tab does, with every request timed.
struct Browser {
    base: String,
    cookie: String,
    http: reqwest::Client,
    timings: Arc<Mutex<Vec<(String, Duration)>>>,
    connections: Arc<Semaphore>,
    /// The current page's event stream.
    events: Option<Stream>,
    /// Streams of pages in the back/forward cache.
    cached: Vec<Stream>,
}

impl Browser {
    async fn sign_in(app: &TestApp) -> Browser {
        app.set_master_password().await;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let r = http
            .post(app.url("/login"))
            .header("origin", &app.base)
            .form(&[
                ("username", "system"),
                ("password", MASTER_PW),
                ("next", "/"),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 303);
        let cookie = r.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        Browser {
            base: app.base.clone(),
            cookie,
            http,
            timings: Arc::default(),
            connections: Arc::new(Semaphore::new(CONNECTIONS_PER_HOST)),
            events: None,
            cached: Vec::new(),
        }
    }

    fn note(&self, what: &str, took: Duration) {
        if took > LIMIT {
            eprintln!("SLOW: {what} took {} ms", took.as_millis());
        }
        self.timings.lock().unwrap().push((what.to_string(), took));
    }

    /// One request, read to the end; returns status and body.
    async fn send(&self, req: reqwest::RequestBuilder, what: &str) -> (u16, String) {
        let start = Instant::now();
        let _connection = self.connections.clone().acquire_owned().await.unwrap();
        let res = req
            .header("cookie", &self.cookie)
            .header("origin", &self.base)
            .send()
            .await
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let status = res.status().as_u16();
        let body = res.text().await.unwrap_or_default();
        self.note(what, start.elapsed());
        assert!(status < 500, "{what} answered {status}: {body}");
        (status, body)
    }

    async fn get(&self, path: &str) -> (u16, String) {
        self.send(self.http.get(format!("{}{path}", self.base)), path)
            .await
    }

    async fn post_json(&self, path: &str, body: serde_json::Value) -> (u16, String) {
        self.send(
            self.http.post(format!("{}{path}", self.base)).json(&body),
            &format!("POST {path}"),
        )
        .await
    }

    /// Opens the page's event stream.
    async fn subscribe(&mut self, scopes: &[Uuid]) {
        let query: Vec<String> = scopes.iter().map(|s| format!("scope={s}")).collect();
        let path = format!("/events?{}", query.join("&"));
        let start = Instant::now();
        let connection = self.connections.clone().acquire_owned().await.unwrap();
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .header("cookie", &self.cookie)
            .send()
            .await
            .unwrap();
        self.note("/events", start.elapsed());
        assert_eq!(res.status(), 200);
        self.events = Some(Stream::open(res, connection));
    }

    /// A full-page navigation (address bar, reload, a link that is not boosted): the old page
    /// goes into the back/forward cache with its event stream still open.
    async fn open_page(&mut self, path: &str, scopes: &[Uuid]) {
        if let Some(stream) = self.events.take() {
            let evict = stream.0.abort_handle();
            tokio::spawn(async move {
                tokio::time::sleep(CACHED_PAGE_LIFETIME).await;
                evict.abort();
            });
            self.cached.push(stream);
        }
        self.cached.retain(|s| !s.0.is_finished());
        self.load_page(path, scopes).await;
    }

    /// A navigation inside the shell (htmx boost): the page script closes the old stream and
    /// opens one for the new page.
    async fn open_page_boosted(&mut self, path: &str, scopes: &[Uuid]) {
        if let Some(stream) = self.events.take() {
            stream.close();
        }
        self.load_page(path, scopes).await;
    }

    /// The page, the sidebar tree, the event stream, and a probe as in the review.
    async fn load_page(&mut self, path: &str, scopes: &[Uuid]) {
        let (status, _) = self.get(path).await;
        assert_eq!(status, 200, "{path}");
        self.get("/ui/tree/root").await;
        self.subscribe(scopes).await;
        self.get("/healthz").await;
    }

    /// Opens the document's editor connection, types a line and leaves.
    async fn edit_document(&self, doc_id: Uuid, column: i32, line: &str) {
        let url = format!("{}/ws/rt/{doc_id}/{column}", self.base).replace("http://", "ws://");
        let mut req = url.into_client_request().unwrap();
        req.headers_mut()
            .insert("cookie", self.cookie.parse().unwrap());
        req.headers_mut()
            .insert("origin", self.base.parse().unwrap());
        // WebSockets have their own, much higher limit in the browser.
        let start = Instant::now();
        let (mut ws, _) = connect_async(req).await.expect("websocket");
        self.note("/ws/rt", start.elapsed());

        let doc = Doc::new();
        let frag = facets::collab::doc::fragment(&doc);
        let sv = doc.transact().state_vector();
        ws.send(WsMessage::Binary(
            Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1().into(),
        ))
        .await
        .unwrap();
        // Take what the server sends for a moment, then type.
        let _ = tokio::time::timeout(Duration::from_millis(300), async {
            while ws.next().await.is_some() {}
        })
        .await;
        let before = doc.transact().state_vector();
        {
            let mut txn = doc.transact_mut();
            frag.push_back(
                &mut txn,
                XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(line).into()]),
            );
        }
        let update = doc.transact().encode_state_as_update_v1(&before);
        ws.send(WsMessage::Binary(
            Message::Sync(SyncMessage::Update(update))
                .encode_v1()
                .into(),
        ))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        // Leaving the page closes the socket.
        let _ = ws.close(None).await;
    }

    async fn round(&mut self, app: &TestApp, n: usize, home: Uuid, doc_id: Uuid, body: i32) {
        // A document: open, type, leave.
        self.open_page(&format!("/d/{doc_id}"), &[doc_id, home])
            .await;
        self.edit_document(doc_id, body, &format!("round {n}"))
            .await;

        // Home, then a new table (the shell navigates to it): schema, rows, its own event
        // stream; stay.
        self.open_page(&format!("/s/{home}"), &[home]).await;
        let table = self.create_table(app, home).await;
        self.open_table(table).await;
        tokio::time::sleep(STAY_ON_TABLE).await;

        // Home again, a new table and its first column at once.
        self.open_page(&format!("/s/{home}"), &[home]).await;
        let fresh = self.create_table(app, home).await;
        self.open_table(fresh).await;
        let (status, body_text) = self
            .post_json(
                &format!("/api/tables/{fresh}/columns"),
                serde_json::json!({ "name": "Amount", "kind": "integer" }),
            )
            .await;
        assert_eq!(status, 201, "add column: {body_text}");
        self.get(&format!("/api/tables/{fresh}/schema")).await;

        // The admin pages and the trash.
        for path in ["/admin/users", "/admin/groups", "/trash"] {
            self.open_page(path, &[home]).await;
        }

        // Nothing at all.
        tokio::time::sleep(QUIET).await;

        self.open_page(&format!("/d/{doc_id}"), &[doc_id, home])
            .await;
        self.get("/healthz").await;
    }

    async fn create_table(&self, app: &TestApp, home: Uuid) -> Uuid {
        let start = Instant::now();
        let _connection = self.connections.clone().acquire_owned().await.unwrap();
        let r = self
            .http
            .post(app.url("/ui/nodes"))
            .header("cookie", &self.cookie)
            .header("origin", &self.base)
            .form(&[
                ("container", home.to_string()),
                ("facet", "datatable".to_string()),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "create table");
        let v: serde_json::Value = r.json().await.unwrap();
        self.note("POST /ui/nodes", start.elapsed());
        v["id"].as_str().unwrap().parse().unwrap()
    }

    async fn open_table(&mut self, table: Uuid) {
        self.open_page_boosted(&format!("/t/{table}"), &[table])
            .await;
        self.get(&format!("/api/tables/{table}/schema")).await;
        self.get(&format!("/api/tables/{table}/rows?page=1&size=50"))
            .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_request_stalls_around_quiet_periods() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,sqlx=error")),
        )
        .with_writer(std::io::stderr)
        .try_init();

    let app = TestApp::start().await;
    let mut browser = Browser::sign_in(&app).await;
    let home = home(&app).await;
    let master = app.master().await;
    let doc_id = create_node(&app, &master, home, "document").await;
    let body: i32 = app
        .as_master(
            "select c.id from column_def c join facet_def f on f.id = c.facet_id
             where f.name = 'document' and c.kind = 'richtext'",
            &[],
        )
        .await;

    let rounds = std::env::var("QUIET_STALL_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(ROUNDS);
    for n in 1..=rounds {
        browser.round(&app, n, home, doc_id, body).await;
    }

    let timings = browser.timings.lock().unwrap().clone();
    let slow: Vec<String> = timings
        .iter()
        .filter(|(_, t)| *t > LIMIT)
        .map(|(what, t)| format!("{what}: {} ms", t.as_millis()))
        .collect();
    let worst = timings.iter().map(|(_, t)| *t).max().unwrap_or_default();
    eprintln!(
        "quiet_stall: {} requests in {rounds} rounds, slowest {} ms",
        timings.len(),
        worst.as_millis()
    );
    if let Some(stream) = &browser.events {
        stream.close();
    }
    for stream in &browser.cached {
        stream.close();
    }
    drop(browser);
    app.stop().await;
    assert!(
        slow.is_empty(),
        "requests over one second:\n{}",
        slow.join("\n")
    );
}
