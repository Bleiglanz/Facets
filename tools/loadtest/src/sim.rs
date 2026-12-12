//! A simulated user: signs in, holds one event stream and reacts to it as a page does,
//! and loops through the scenario with think times.

use crate::seed::{Data, WORDS};
use crate::stats::{Stats, StreamLog};
use futures::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;
use yrs::sync::{Message, MessageReader, SyncMessage};
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::updates::decoder::{Decode, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{ReadTxn, Transact, Update};

/// Think time between two actions of a user: uniform between these, ten seconds on
/// average.
pub const THINK_MIN_MS: u64 = 5_000;
pub const THINK_MAX_MS: u64 = 15_000;
/// One user in ten has the large table open and fetches a row when it changes.
pub const TABLE_WATCHERS: usize = 10;

pub struct Ctx {
    pub url: String,
    pub data: Data,
    pub stats: Stats,
    /// One log per user, by index.
    pub logs: Vec<StreamLog>,
}

/// A small generator of its own, so that a run is repeatable and needs no dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// The time the server waited for a database connection, from its `Server-Timing` header.
fn pool_ms(res: &reqwest::Response) -> Option<f64> {
    let v = res.headers().get("server-timing")?.to_str().ok()?;
    let at = v.find("pool;dur=")? + 9;
    v[at..].split([',', ';', ' ']).next()?.parse().ok()
}

struct User {
    idx: usize,
    id: Uuid,
    http: reqwest::Client,
    cookie: String,
    ctx: Arc<Ctx>,
    rng: Rng,
}

impl User {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.ctx.url)
    }

    /// Sends a request and records it; the answer's text when it succeeded.
    async fn send(&self, class: &'static str, req: reqwest::RequestBuilder) -> Option<String> {
        timed(&self.ctx.stats, class, req).await
    }

    async fn get(&self, class: &'static str, path: &str) -> Option<String> {
        self.send(class, self.http.get(self.url(path))).await
    }

    /// The channel this user belongs to.
    fn channel(&self) -> Uuid {
        self.ctx.data.channels[self.idx % self.ctx.data.channels.len()]
    }

    fn watches_table(&self) -> bool {
        self.idx.is_multiple_of(TABLE_WATCHERS)
    }

    async fn open_page(&mut self) {
        let d = &self.ctx.data;
        match self.rng.below(10) {
            0..=5 => {
                let id = *self.rng.pick(&d.docs);
                self.get("page", &format!("/d/{id}")).await;
            }
            6..=7 => {
                let id = *self.rng.pick(&d.spaces);
                self.get("page", &format!("/s/{id}")).await;
            }
            8 => {
                let id = *self.rng.pick(&d.tickets);
                self.get("page", &format!("/k/{id}")).await;
            }
            _ => {
                // The table page, then what its grid asks for.
                let t = d.table;
                self.get("page", &format!("/t/{t}")).await;
                self.get("table data", &format!("/api/tables/{t}/schema"))
                    .await;
                let page = 1 + self.rng.below(20);
                self.get(
                    "table data",
                    &format!("/api/tables/{t}/rows?page={page}&size=50"),
                )
                .await;
            }
        }
    }

    async fn channel_visit(&mut self) {
        let c = self.channel();
        self.get("channel", &format!("/c/{c}")).await;
        if self.rng.below(10) < 3 {
            let text = format!("{} {}", self.rng.pick(&WORDS), self.rng.pick(&WORDS));
            post_message(&self.ctx, &self.http, c, &text, false).await;
        }
    }

    async fn edit_cell(&mut self) {
        let d = &self.ctx.data;
        let row = *self.rng.pick(&d.rows);
        let value = format!("{} {}", self.rng.pick(&WORDS), self.rng.below(1000));
        let at = Instant::now();
        self.ctx.stats.sent(row, at);
        self.send(
            "cell edit",
            self.http
                .patch(self.url(&format!("/api/tables/{}/rows/{row}", d.table)))
                .json(&json!({ d.edit_column.to_string(): value })),
        )
        .await;
    }

    /// The dashboard document and, as its page does, each embedded chart: what it is,
    /// then its numbers. A browser fetches them side by side.
    async fn dashboard(&mut self) {
        let me: &User = self;
        let d = &me.ctx.data;
        let at = Instant::now();
        let page = me.get("page", &format!("/d/{}", d.dashboard)).await;
        let charts = d.charts.iter().map(|v| async move {
            let a = me.get("chart", &format!("/ui/embed/{v}")).await;
            let b = me.get("chart", &format!("/api/views/{v}/data")).await;
            a.is_some() && b.is_some()
        });
        let all = futures::future::join_all(charts).await;
        let ok = page.is_some() && all.iter().all(|ok| *ok);
        self.ctx.stats.request("dashboard", at.elapsed(), ok, None);
    }

    async fn search(&mut self) {
        let word = *self.rng.pick(&WORDS);
        // While typing, the whole word, or two words.
        let q = match self.rng.below(3) {
            0 => word.chars().take(4).collect::<String>(),
            1 => word.to_string(),
            _ => format!("{word} {}", self.rng.pick(&WORDS)),
        };
        self.send(
            "search",
            self.http
                .get(self.url("/ui/palette"))
                .query(&[("q", q.as_str())]),
        )
        .await;
    }

    /// Opens a shared document's editor connection, synchronises, types a line in three
    /// strokes and leaves. Recorded: the time until the document is there.
    async fn type_in_document(&mut self) {
        let d = &self.ctx.data;
        let doc_id = *self.rng.pick(&d.shared_docs);
        let url = self
            .url(&format!("/ws/rt/{doc_id}/{}", d.body_column))
            .replacen("http", "ws", 1);
        let at = Instant::now();
        let fail = |stats: &Stats| stats.request("editor open", at.elapsed(), false, None);
        let Ok(mut req) = url.into_client_request() else {
            return fail(&self.ctx.stats);
        };
        let (Ok(cookie), Ok(origin)) = (
            HeaderValue::from_str(&self.cookie),
            HeaderValue::from_str(&self.ctx.url),
        ) else {
            return fail(&self.ctx.stats);
        };
        req.headers_mut().insert("cookie", cookie);
        req.headers_mut().insert("origin", origin);
        let Ok(Ok((mut ws, _))) = tokio::time::timeout(
            Duration::from_secs(30),
            tokio_tungstenite::connect_async(req),
        )
        .await
        else {
            return fail(&self.ctx.stats);
        };
        let doc = yrs::Doc::new();
        let frag = facets::collab::doc::fragment(&doc);
        let sv = doc.transact().state_vector();
        let hello = Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1();
        if ws.send(WsMessage::Binary(hello.into())).await.is_err() {
            return fail(&self.ctx.stats);
        }
        // Until the server's state has arrived (its answer to our step 1).
        let mut synced = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !synced {
            let Ok(Some(Ok(msg))) = tokio::time::timeout_at(deadline, ws.next()).await else {
                break;
            };
            let WsMessage::Binary(data) = msg else {
                if matches!(msg, WsMessage::Close(_)) {
                    break;
                }
                continue;
            };
            let mut dec = DecoderV1::from(data.as_ref());
            let mut replies = Vec::new();
            for m in MessageReader::new(&mut dec).flatten() {
                match m {
                    Message::Sync(SyncMessage::SyncStep1(sv)) => {
                        let u = doc.transact().encode_state_as_update_v1(&sv);
                        replies.push(Message::Sync(SyncMessage::SyncStep2(u)));
                    }
                    Message::Sync(SyncMessage::SyncStep2(u)) => {
                        if let Ok(u) = Update::decode_v1(&u) {
                            let _ = doc.transact_mut().apply_update(u);
                        }
                        synced = true;
                    }
                    Message::Sync(SyncMessage::Update(u)) => {
                        if let Ok(u) = Update::decode_v1(&u) {
                            let _ = doc.transact_mut().apply_update(u);
                        }
                    }
                    _ => {}
                }
            }
            for r in replies {
                let _ = ws.send(WsMessage::Binary(r.encode_v1().into())).await;
            }
        }
        if !synced {
            return fail(&self.ctx.stats);
        }
        self.ctx
            .stats
            .request("editor open", at.elapsed(), true, None);
        for stroke in 0..3 {
            let before = doc.transact().state_vector();
            {
                let mut txn = doc.transact_mut();
                let line = format!("{} {} {stroke}", self.rng.pick(&WORDS), self.idx);
                frag.push_back(
                    &mut txn,
                    XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(line).into()]),
                );
            }
            let update = doc.transact().encode_state_as_update_v1(&before);
            let m = Message::Sync(SyncMessage::Update(update)).encode_v1();
            if ws.send(WsMessage::Binary(m.into())).await.is_err() {
                self.ctx
                    .stats
                    .request("editor typing", Duration::ZERO, false, None);
                return;
            }
            // Between strokes: read what the others typed.
            let until = tokio::time::Instant::now() + Duration::from_millis(700);
            while let Ok(Some(Ok(msg))) = tokio::time::timeout_at(until, ws.next()).await {
                if let WsMessage::Binary(data) = msg {
                    let mut dec = DecoderV1::from(data.as_ref());
                    for m in MessageReader::new(&mut dec).flatten() {
                        if let Message::Sync(SyncMessage::Update(u)) = m
                            && let Ok(u) = Update::decode_v1(&u)
                        {
                            let _ = doc.transact_mut().apply_update(u);
                        }
                    }
                }
            }
        }
        let _ = ws.close(None).await;
    }
}

/// Sends a request and records its time under `class`. An answer that is not a success
/// counts as an error.
async fn timed(stats: &Stats, class: &'static str, req: reqwest::RequestBuilder) -> Option<String> {
    let at = Instant::now();
    match req.send().await {
        Ok(res) => {
            let ok = res.status().is_success();
            let pool = pool_ms(&res);
            let text = res.text().await;
            stats.request(class, at.elapsed(), ok && text.is_ok(), pool);
            if ok { text.ok() } else { None }
        }
        Err(_) => {
            stats.request(class, at.elapsed(), false, None);
            None
        }
    }
}

/// Posts a message; its event is then awaited on the streams of the channel's readers.
pub async fn post_message(
    ctx: &Ctx,
    http: &reqwest::Client,
    channel: Uuid,
    text: &str,
    large: bool,
) {
    let content = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}]});
    let at = Instant::now();
    let html = timed(
        &ctx.stats,
        if large {
            "post (large channel)"
        } else {
            "post"
        },
        http.post(format!("{}/ui/messages/{channel}", ctx.url))
            .json(&json!({ "content": content })),
    )
    .await;
    // The id of the new message is in the markup that answers the post.
    let id = html.and_then(|h| {
        let i = h.find("data-id=\"")? + 9;
        h.get(i..i + 36)?.parse::<Uuid>().ok()
    });
    if let Some(id) = id {
        ctx.stats.sent(id, at);
        if large {
            ctx.stats.posted(id);
        }
    }
}

/// Signs in; the session cookie, or nothing when the server refused.
async fn login(ctx: &Ctx, name: &str) -> Option<String> {
    let bare = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let at = Instant::now();
    let res = bare
        .post(format!("{}/login", ctx.url))
        .header("origin", &ctx.url)
        .form(&[
            ("username", name),
            ("password", ctx.data.password.as_str()),
            ("next", "/"),
        ])
        .send()
        .await
        .ok()?;
    let ok = res.status().as_u16() == 303;
    ctx.stats
        .request("sign in", at.elapsed(), ok, pool_ms(&res));
    if !ok {
        return None;
    }
    let set = res.headers().get("set-cookie")?.to_str().ok()?;
    Some(set.split(';').next()?.to_string())
}

/// A fetch the page tries again when the server did not answer it: after one, two and
/// four seconds, as the browser does.
async fn with_retries(
    stats: &Stats,
    class: &'static str,
    req: impl Fn() -> reqwest::RequestBuilder,
) -> Option<String> {
    for attempt in 0..=3u32 {
        if let Some(body) = timed(stats, class, req()).await {
            return Some(body);
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
        }
    }
    None
}

/// The ids of the messages in a page of message HTML.
fn message_ids(html: &str) -> Vec<Uuid> {
    html.split("data-id=\"")
        .skip(1)
        .filter_map(|rest| rest.get(..36)?.parse().ok())
        .collect()
}

/// The user's event stream: reopened whenever it ends, until the run stops. On an event
/// it does what the page does: fetch the message, or the row.
async fn stream(
    ctx: Arc<Ctx>,
    idx: usize,
    id: Uuid,
    http: reqwest::Client,
    channel: Uuid,
    watches_table: bool,
    mut stop: watch::Receiver<bool>,
) {
    let d = &ctx.data;
    let mut scopes = vec![id, d.large_channel, channel];
    if watches_table {
        scopes.push(d.table);
    }
    let query: Vec<(&str, String)> = scopes.iter().map(|s| ("scope", s.to_string())).collect();
    let log = &ctx.logs[idx];
    // What the page does since part 4: it says which event it saw last when it comes
    // back, collects the messages its events name for a moment (longer by chance, here by
    // the user's number) and fetches them in one request, and fetches the newest page
    // when the server says it cannot know what was missed.
    let mut last_id = String::new();
    let wait = Duration::from_millis(150 + (idx as u64 * 37) % 200);
    let pending: Arc<std::sync::Mutex<HashMap<Uuid, Vec<Uuid>>>> = Default::default();
    while !*stop.borrow() {
        let mut req = http.get(format!("{}/events", ctx.url)).query(&query);
        if !last_id.is_empty() {
            req = req.header("Last-Event-ID", last_id.as_str());
        }
        let res = tokio::select! {
            r = req.send() => r,
            _ = stop.changed() => return,
        };
        let res = match res {
            Ok(r) if r.status().is_success() => r,
            _ => {
                ctx.stats.stream_errors.fetch_add(1, Ordering::Relaxed);
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                    _ = stop.changed() => return,
                }
            }
        };
        ctx.stats.streams_open.fetch_add(1, Ordering::Relaxed);
        log.opened();
        let mut body = res.bytes_stream();
        let mut buf = String::new();
        loop {
            let chunk = tokio::select! {
                c = body.next() => c,
                _ = stop.changed() => None,
            };
            let Some(Ok(chunk)) = chunk else { break };
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(end) = buf.find("\n\n") {
                let event: String = buf.drain(..end + 2).collect();
                if let Some(id) = event.lines().find_map(|l| l.strip_prefix("id:")) {
                    last_id = id.trim().to_string();
                }
                let name = event.lines().find_map(|l| l.strip_prefix("event:"));
                if name.map(str::trim) == Some("resync") {
                    ctx.stats.resyncs.fetch_add(1, Ordering::Relaxed);
                    for container in [d.large_channel, channel] {
                        let (ctx, http) = (ctx.clone(), http.clone());
                        tokio::spawn(async move {
                            let url = format!("{}/ui/messages/{container}", ctx.url);
                            let got = with_retries(&ctx.stats, "message page after resync", || {
                                http.get(&url)
                            })
                            .await;
                            // Only what the page did not have yet arrives by this.
                            for id in got.as_deref().map(message_ids).unwrap_or_default() {
                                if container == ctx.data.large_channel && ctx.logs[idx].received(id)
                                {
                                    ctx.stats.arrived(id);
                                    ctx.stats.visible(id);
                                }
                            }
                        });
                    }
                    continue;
                }
                let Some(data) = event.lines().find_map(|l| l.strip_prefix("data:")) else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                let object = v["object"].as_str().and_then(|s| s.parse::<Uuid>().ok());
                let container = v["container"].as_str().and_then(|s| s.parse::<Uuid>().ok());
                let (Some(object), Some(container)) = (object, container) else {
                    continue;
                };
                ctx.stats.arrived(object);
                if container == d.large_channel || container == channel {
                    if container == d.large_channel {
                        let _ = log.received(object);
                    }
                    let first = {
                        let mut p = pending.lock().unwrap();
                        let list = p.entry(container).or_default();
                        if !list.contains(&object) {
                            list.push(object);
                        }
                        list.len() == 1
                    };
                    if !first {
                        continue;
                    }
                    let (ctx, http, pending) = (ctx.clone(), http.clone(), pending.clone());
                    tokio::spawn(async move {
                        tokio::time::sleep(wait).await;
                        let ids = pending
                            .lock()
                            .unwrap()
                            .remove(&container)
                            .unwrap_or_default();
                        let list: Vec<String> = ids.iter().map(Uuid::to_string).collect();
                        let url = format!(
                            "{}/ui/messages/{container}/changed?ids={}",
                            ctx.url,
                            list.join(",")
                        );
                        let got =
                            with_retries(&ctx.stats, "message refetch", || http.get(&url)).await;
                        if got.is_some() {
                            for id in ids {
                                ctx.stats.visible(id);
                            }
                        }
                    });
                } else if watches_table && container == d.table {
                    let (ctx, http) = (ctx.clone(), http.clone());
                    tokio::spawn(async move {
                        let path =
                            format!("{}/api/tables/{}/rows/{object}", ctx.url, ctx.data.table);
                        timed(&ctx.stats, "row refetch", http.get(path)).await;
                    });
                }
            }
        }
        log.closed();
        ctx.stats.streams_open.fetch_sub(1, Ordering::Relaxed);
        if !*stop.borrow() {
            ctx.stats.stream_ends.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// One user, from signing in to the end of the run.
pub async fn run_user(ctx: Arc<Ctx>, idx: usize, mut stop: watch::Receiver<bool>) {
    let (name, id) = ctx.data.users[idx].clone();
    let cookie = loop {
        if let Some(c) = login(&ctx, &name).await {
            break c;
        }
        ctx.stats.login_errors.fetch_add(1, Ordering::Relaxed);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            _ = stop.changed() => return,
        }
    };
    let mut headers = HeaderMap::new();
    let (Ok(c), Ok(o)) = (
        HeaderValue::from_str(&cookie),
        HeaderValue::from_str(&ctx.url),
    ) else {
        return;
    };
    headers.insert("cookie", c);
    headers.insert("origin", o);
    let Ok(http) = reqwest::Client::builder()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
    else {
        return;
    };
    // The stream has no overall timeout: it lives as long as the server lets it.
    let mut stream_headers = HeaderMap::new();
    if let (Ok(c), Ok(o)) = (
        HeaderValue::from_str(&cookie),
        HeaderValue::from_str(&ctx.url),
    ) {
        stream_headers.insert("cookie", c);
        stream_headers.insert("origin", o);
    }
    let Ok(stream_http) = reqwest::Client::builder()
        .default_headers(stream_headers)
        .build()
    else {
        return;
    };
    let mut user = User {
        idx,
        id,
        http: http.clone(),
        cookie,
        ctx: ctx.clone(),
        rng: Rng::new(idx as u64 + 1),
    };
    let events = tokio::spawn(stream(
        ctx.clone(),
        idx,
        user.id,
        // Fetches after an event go through the ordinary client, with its timeout.
        stream_http,
        user.channel(),
        user.watches_table(),
        stop.clone(),
    ));
    loop {
        let think = THINK_MIN_MS + user.rng.next() % (THINK_MAX_MS - THINK_MIN_MS);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(think)) => {}
            _ = stop.changed() => break,
        }
        if *stop.borrow() {
            break;
        }
        // Open pages 40 %, channels 25 %, table cells 15 %, the dashboard 5 %, typing in a
        // shared document 10 %, search 5 %.
        match user.rng.below(100) {
            0..=39 => user.open_page().await,
            40..=64 => user.channel_visit().await,
            65..=79 => user.edit_cell().await,
            80..=84 => user.dashboard().await,
            85..=94 => user.type_in_document().await,
            _ => user.search().await,
        }
    }
    let _ = events.await;
}

/// Posts into the large channel once a second, as its one writer.
pub async fn large_channel_poster(ctx: Arc<Ctx>, mut stop: watch::Receiver<bool>) {
    let name = ctx.data.users[0].0.clone();
    let Some(cookie) = login(&ctx, &name).await else {
        eprintln!("the poster could not sign in");
        return;
    };
    let mut headers = HeaderMap::new();
    let (Ok(c), Ok(o)) = (
        HeaderValue::from_str(&cookie),
        HeaderValue::from_str(&ctx.url),
    ) else {
        return;
    };
    headers.insert("cookie", c);
    headers.insert("origin", o);
    let Ok(http) = reqwest::Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(60))
        .build()
    else {
        return;
    };
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut n = 0u64;
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stop.changed() => return,
        }
        if *stop.borrow() {
            return;
        }
        n += 1;
        let (ctx, http) = (ctx.clone(), http.clone());
        // Not awaited: a slow answer must not slow the rate down.
        tokio::spawn(async move {
            let text = format!("Announcement {n}");
            post_message(&ctx, &http, ctx.data.large_channel, &text, true).await;
        });
    }
}
