//! The event stream catches up (implementation4.md, item 5): every event has an id; a
//! stream that reconnects with the last id it saw gets exactly what it missed; when the
//! server cannot know what was missed it says `resync`.

mod common;

use common::*;
use futures::StreamExt;
use std::time::Duration;
use uuid::Uuid;

/// One event of a stream: its name ("message" when it has none), its id and its data.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ev {
    event: String,
    id: String,
    data: String,
}

struct Sse {
    stream: std::pin::Pin<Box<dyn futures::Stream<Item = reqwest::Result<Vec<u8>>> + Send>>,
    buf: String,
}

impl Sse {
    /// Opens a stream for the scopes, with the last id seen in the header, the query, or
    /// not at all.
    async fn open(
        app: &TestApp,
        c: &reqwest::Client,
        scopes: &[Uuid],
        header: Option<&str>,
        query: Option<&str>,
    ) -> Sse {
        let mut url = format!(
            "/events?{}",
            scopes
                .iter()
                .map(|s| format!("scope={s}"))
                .collect::<Vec<_>>()
                .join("&")
        );
        if let Some(last) = query {
            url.push_str(&format!("&last={last}"));
        }
        let mut req = c.get(app.url(&url));
        if let Some(last) = header {
            req = req.header("Last-Event-ID", last);
        }
        let res = req.send().await.unwrap();
        assert_eq!(res.status(), 200);
        Sse {
            stream: Box::pin(res.bytes_stream().map(|r| r.map(|b| b.to_vec()))),
            buf: String::new(),
        }
    }

    /// The next event, or None when none comes within `max`. Comments (keep-alives) are
    /// skipped.
    async fn next(&mut self, max: Duration) -> Option<Ev> {
        let deadline = tokio::time::Instant::now() + max;
        loop {
            while let Some(end) = self.buf.find("\n\n") {
                let block: String = self.buf.drain(..end + 2).collect();
                let mut ev = Ev {
                    event: "message".into(),
                    id: String::new(),
                    data: String::new(),
                };
                let mut any = false;
                for line in block.lines() {
                    if let Some(v) = line.strip_prefix("event:") {
                        ev.event = v.trim().into();
                        any = true;
                    } else if let Some(v) = line.strip_prefix("id:") {
                        ev.id = v.trim().into();
                        any = true;
                    } else if let Some(v) = line.strip_prefix("data:") {
                        ev.data = v.trim().into();
                        any = true;
                    }
                }
                if any {
                    return Some(ev);
                }
            }
            let left = deadline.checked_duration_since(tokio::time::Instant::now())?;
            match tokio::time::timeout(left, self.stream.next()).await {
                Ok(Some(Ok(chunk))) => self.buf.push_str(&String::from_utf8_lossy(&chunk)),
                _ => return None,
            }
        }
    }

    /// The `hello` a stream starts with (after anything it is sent to catch up).
    async fn hello(&mut self) -> String {
        let ev = self.next(Duration::from_secs(5)).await.expect("no hello");
        assert_eq!(ev.event, "hello", "{ev:?}");
        assert_eq!(ev.id, ev.data);
        ev.id
    }

    /// Everything up to and without the next `hello`.
    async fn until_hello(&mut self) -> Vec<Ev> {
        let mut out = Vec::new();
        loop {
            let ev = self.next(Duration::from_secs(5)).await.expect("no hello");
            if ev.event == "hello" {
                return out;
            }
            out.push(ev);
        }
    }
}

async fn rename(app: &TestApp, c: &reqwest::Client, id: Uuid, title: &str) {
    let r = c
        .post(app.url(&format!("/ui/nodes/{id}/rename")))
        .form(&[("title", title)])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

async fn new_doc(app: &TestApp, c: &reqwest::Client, container: Uuid) -> Uuid {
    let r = c
        .post(app.url("/ui/nodes"))
        .form(&[
            ("container", container.to_string()),
            ("facet", "document".to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    r.json::<serde_json::Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn object_of(ev: &Ev) -> Uuid {
    serde_json::from_str::<serde_json::Value>(&ev.data).unwrap()["object"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn a_stream_that_was_down_gets_exactly_what_it_missed() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let doc = new_doc(&app, &c, home).await;
    let other = new_doc(&app, &c, home).await;

    // A stream on the document: it starts by saying where the hub stands.
    let mut s = Sse::open(&app, &c, &[doc], None, None).await;
    let start = s.hello().await;
    assert!(start.contains('-'), "{start}");
    // A change arrives with an id of its own, after the one the stream started at.
    rename(&app, &c, doc, "One").await;
    let first = s.next(Duration::from_secs(5)).await.expect("no event");
    assert_eq!((first.event.as_str(), object_of(&first)), ("message", doc));
    assert_ne!(first.id, start);
    assert_eq!(
        first.id.split('-').next(),
        start.split('-').next(),
        "one start-up token"
    );

    // The stream goes down. Three changes to the document, and two to something else.
    drop(s);
    rename(&app, &c, doc, "Two").await;
    rename(&app, &c, other, "Elsewhere").await;
    rename(&app, &c, doc, "Three").await;
    rename(&app, &c, other, "Elsewhere again").await;
    rename(&app, &c, doc, "Four").await;
    // The notifications have reached the server.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The browser reconnects by itself and says what it saw last: exactly the three.
    let mut s = Sse::open(&app, &c, &[doc], Some(&first.id), None).await;
    let missed = s.until_hello().await;
    assert_eq!(missed.len(), 3, "{missed:?}");
    assert!(
        missed
            .iter()
            .all(|e| e.event == "message" && object_of(e) == doc)
    );
    let mut ids: Vec<u64> = missed
        .iter()
        .map(|e| e.id.split('-').nth(1).unwrap().parse().unwrap())
        .collect();
    assert!(
        ids.is_sorted() && ids.windows(2).all(|w| w[0] < w[1]),
        "{ids:?}"
    );
    ids.dedup();
    assert_eq!(ids.len(), 3);
    // And then it is live again.
    rename(&app, &c, doc, "Five").await;
    let live = s.next(Duration::from_secs(5)).await.expect("no event");
    assert_eq!(object_of(&live), doc);
    assert!(
        s.next(Duration::from_millis(400)).await.is_none(),
        "nothing twice"
    );

    // A page that opens a stream anew puts the id in the query; the scopes are the new
    // ones: with the other document in them it gets that one's changes too.
    let mut both = Sse::open(&app, &c, &[doc, other], None, Some(&first.id)).await;
    let missed = both.until_hello().await;
    assert_eq!(missed.len(), 6, "{missed:?}");
    assert_eq!(missed.iter().filter(|e| object_of(e) == other).count(), 2);
    // Having seen everything, it gets nothing again.
    let mut s = Sse::open(&app, &c, &[doc], Some(&live.id), None).await;
    assert!(s.until_hello().await.is_empty());
    // Without an id, nothing is sent again either.
    let mut s = Sse::open(&app, &c, &[doc], None, None).await;
    assert!(s.until_hello().await.is_empty());

    // What the stream may not watch is not sent again either: bob does not read the page.
    app.create_user("bob", "bob-password-1").await;
    let ada_id: Uuid = app
        .as_master("select object_id from principal where name = 'ada'", &[])
        .await;
    app.restrict(ada_id, doc).await;
    let b = app.login("bob", "bob-password-1").await;
    let mut s = Sse::open(&app, &b, &[doc], Some(&start), None).await;
    assert!(
        s.until_hello().await.is_empty(),
        "nothing of a page he cannot read"
    );

    // An id of another start of the server, or one that is none: refetch.
    for foreign in ["1-1", "nonsense"] {
        let mut s = Sse::open(&app, &c, &[doc], Some(foreign), None).await;
        let got = s.until_hello().await;
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].event, "resync");
    }
}

#[tokio::test]
async fn an_interrupted_listening_connection_tells_every_stream_to_refetch() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let doc = new_doc(&app, &c, home).await;

    let mut s = Sse::open(&app, &c, &[doc], None, None).await;
    let start = s.hello().await;
    // Also a stream that watches something nothing happens in.
    let mut idle = Sse::open(&app, &c, &[home], None, None).await;
    idle.hello().await;

    // The server's listening connection is ended from outside.
    let ended: i64 = sqlx::query_scalar(
        "select count(*) from (
           select pg_terminate_backend(pid) from pg_stat_activity
           where datname = current_database() and pid <> pg_backend_pid()
             and query ilike 'listen %') t",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(ended, 1, "the listening connection was not found");

    // Nobody knows what was missed meanwhile: every stream is told to refetch.
    for stream in [&mut s, &mut idle] {
        let ev = stream
            .next(Duration::from_secs(15))
            .await
            .expect("no resync");
        assert_eq!(ev.event, "resync", "{ev:?}");
        assert!(!ev.id.is_empty());
    }
    // The server listens again: a change arrives.
    rename(&app, &c, doc, "After").await;
    let ev = s
        .next(Duration::from_secs(5))
        .await
        .expect("no event after the interruption");
    assert_eq!((ev.event.as_str(), object_of(&ev)), ("message", doc));

    // A stream that comes back from before the interruption is told to refetch as well;
    // one from after it catches up as usual.
    let mut old = Sse::open(&app, &c, &[doc], Some(&start), None).await;
    let got = old.until_hello().await;
    assert_eq!(
        got.iter().map(|e| e.event.as_str()).collect::<Vec<_>>(),
        ["resync"]
    );
    rename(&app, &c, doc, "Later").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut new = Sse::open(&app, &c, &[doc], Some(&ev.id), None).await;
    let got = new.until_hello().await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        (got[0].event.as_str(), object_of(&got[0])),
        ("message", doc)
    );
}

/// The changes (not the ticks) a stream receives within `wait`.
async fn changes(s: &mut Sse, wait: Duration) -> Vec<Ev> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut out = Vec::new();
    while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
        match s.next(left).await {
            Some(ev) if ev.event == "message" => out.push(ev),
            Some(_) => {}
            None => break,
        }
    }
    out
}

/// Security review, finding F15 and decision D6: what a stream sends is decided by what
/// its reader may read when the event is sent. A space's stream does not name the pages
/// in it that the reader cannot see, live or when catching up, and a space that is taken
/// away stops sending.
#[tokio::test]
async fn a_stream_sends_only_what_its_reader_may_read_now() {
    let app = TestApp::start().await;
    let olga_id = app.create_user("olga", "olga-password-1").await;
    app.create_user("rita", "rita-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let rita = app.login("rita", "rita-password-1").await;
    let home = home(&app).await;
    let open = new_doc(&app, &olga, home).await;
    let hidden = new_doc(&app, &olga, home).await;
    app.restrict(olga_id, hidden).await;
    // Longer than a stream remembers what it read about an object.
    let forget = facets::routes::events::SIGHT_TTL + Duration::from_millis(300);
    tokio::time::sleep(forget).await;

    let mut s = Sse::open(&app, &rita, &[home], None, None).await;
    let start = s.hello().await;
    rename(&app, &olga, hidden, "Secret plans").await;
    rename(&app, &olga, open, "For everyone").await;
    let got = changes(&mut s, Duration::from_millis(1500)).await;
    // The hidden page's change says only that something in the space changed.
    assert_eq!(
        got.iter().map(object_of).collect::<Vec<_>>(),
        [home, open],
        "the stream of a space names a page its reader cannot see"
    );
    assert!(got.iter().all(|e| !e.data.contains(&hidden.to_string())));

    // Catching up is no way around it.
    drop(s);
    rename(&app, &olga, hidden, "Secret plans, revised").await;
    rename(&app, &olga, open, "For everyone, revised").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut s = Sse::open(&app, &rita, &[home], Some(&start), None).await;
    let missed = s.until_hello().await;
    assert!(!missed.is_empty());
    assert!(
        missed.iter().all(|e| !e.data.contains(&hidden.to_string()))
            && missed.iter().any(|e| object_of(e) == open),
        "the replay names a page its reader cannot see: {missed:?}"
    );

    // A page that is taken away from a reader who watches it: one last event that names
    // it, so that the reader's page asks and learns it is gone, and then nothing.
    let mut on_page = Sse::open(&app, &rita, &[open], None, None).await;
    on_page.hello().await;
    tokio::time::sleep(forget).await;
    app.restrict(olga_id, open).await;
    rename(&app, &olga, open, "Not for everyone").await;
    rename(&app, &olga, open, "Not for everyone at all").await;
    let got = changes(&mut on_page, Duration::from_millis(1500)).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(object_of(&got[0]), open);
    assert!(got[0].data.contains("\"container\":null"), "{got:?}");
    // The space's stream goes on, without that page.
    rename(&app, &olga, open, "Still not").await;
    let other = new_doc(&app, &olga, home).await;
    let got = changes(&mut s, Duration::from_millis(1500)).await;
    assert!(got.iter().any(|e| object_of(e) == other), "{got:?}");
    assert!(got.iter().all(|e| object_of(e) != open), "{got:?}");
    tokio::time::sleep(forget).await;
    rename(&app, &olga, open, "Long gone").await;
    let got = changes(&mut s, Duration::from_millis(1500)).await;
    assert_eq!(
        got.iter().map(object_of).collect::<Vec<_>>(),
        [home],
        "{got:?}"
    );
    app.stop().await;
}
