//! What a step measures: request times by class, event and message latencies, pool waits,
//! and which large-channel posts each stream received.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Default, Clone)]
pub struct Class {
    pub ms: Vec<f64>,
    pub errors: u64,
}

/// The value at percentile `p` (0..1) of `v`; 0 when empty. Sorts `v`.
pub fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let i = ((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1;
    v[i]
}

/// A write whose event is awaited on other users' streams.
struct Sent {
    at: Instant,
}

#[derive(Default)]
struct Inner {
    classes: BTreeMap<&'static str, Class>,
    event_ms: Vec<f64>,
    visible_ms: Vec<f64>,
    pool_ms: Vec<f64>,
    sent: HashMap<Uuid, Sent>,
    /// Events that arrived before the writer knew the id of what it wrote.
    early: HashMap<Uuid, Vec<Instant>>,
    early_visible: HashMap<Uuid, Vec<Instant>>,
    /// Posts into the large channel, with the time the answer to the post came.
    posts: Vec<(Uuid, Instant)>,
}

#[derive(Default)]
pub struct Stats {
    inner: Mutex<Inner>,
    measuring: AtomicBool,
    pub streams_open: AtomicUsize,
    pub stream_ends: AtomicU64,
    pub stream_errors: AtomicU64,
    /// Times a stream was told to fetch everything again.
    pub resyncs: AtomicU64,
    pub login_errors: AtomicU64,
}

impl Stats {
    pub fn measuring(&self) -> bool {
        self.measuring.load(Ordering::Relaxed)
    }

    /// Starts a measurement window: everything recorded before is dropped.
    pub fn start(&self) {
        let mut i = self.inner.lock().unwrap();
        *i = Inner::default();
        self.stream_ends.store(0, Ordering::Relaxed);
        self.stream_errors.store(0, Ordering::Relaxed);
        self.resyncs.store(0, Ordering::Relaxed);
        self.measuring.store(true, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.measuring.store(false, Ordering::Relaxed);
    }

    pub fn request(&self, class: &'static str, took: Duration, ok: bool, pool_ms: Option<f64>) {
        if !self.measuring() {
            return;
        }
        let mut i = self.inner.lock().unwrap();
        let c = i.classes.entry(class).or_default();
        c.ms.push(took.as_secs_f64() * 1000.0);
        if !ok {
            c.errors += 1;
        }
        if let Some(p) = pool_ms {
            i.pool_ms.push(p);
        }
    }

    /// A write was sent at `at`; its event is awaited under `id`.
    pub fn sent(&self, id: Uuid, at: Instant) {
        if !self.measuring() {
            return;
        }
        let mut i = self.inner.lock().unwrap();
        for a in i.early.remove(&id).unwrap_or_default() {
            i.event_ms
                .push(a.saturating_duration_since(at).as_secs_f64() * 1000.0);
        }
        for a in i.early_visible.remove(&id).unwrap_or_default() {
            i.visible_ms
                .push(a.saturating_duration_since(at).as_secs_f64() * 1000.0);
        }
        i.sent.insert(id, Sent { at });
    }

    /// The event for `id` arrived on someone's stream.
    pub fn arrived(&self, id: Uuid) {
        if !self.measuring() {
            return;
        }
        let now = Instant::now();
        let mut i = self.inner.lock().unwrap();
        match i.sent.get(&id).map(|s| s.at) {
            Some(at) => i
                .event_ms
                .push(now.saturating_duration_since(at).as_secs_f64() * 1000.0),
            None => i.early.entry(id).or_default().push(now),
        }
    }

    /// A subscriber has fetched message `id` after its event and has it on screen.
    pub fn visible(&self, id: Uuid) {
        if !self.measuring() {
            return;
        }
        let now = Instant::now();
        let mut i = self.inner.lock().unwrap();
        match i.sent.get(&id).map(|s| s.at) {
            Some(at) => i
                .visible_ms
                .push(now.saturating_duration_since(at).as_secs_f64() * 1000.0),
            None => i.early_visible.entry(id).or_default().push(now),
        }
    }

    /// A post into the large channel was answered.
    pub fn posted(&self, id: Uuid) {
        if self.measuring() {
            self.inner.lock().unwrap().posts.push((id, Instant::now()));
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let i = self.inner.lock().unwrap();
        Snapshot {
            classes: i.classes.clone(),
            event_ms: i.event_ms.clone(),
            visible_ms: i.visible_ms.clone(),
            pool_ms: i.pool_ms.clone(),
            posts: i.posts.clone(),
            stream_ends: self.stream_ends.load(Ordering::Relaxed),
            stream_errors: self.stream_errors.load(Ordering::Relaxed),
            resyncs: self.resyncs.load(Ordering::Relaxed),
        }
    }
}

pub struct Snapshot {
    pub classes: BTreeMap<&'static str, Class>,
    pub event_ms: Vec<f64>,
    pub visible_ms: Vec<f64>,
    pub pool_ms: Vec<f64>,
    pub posts: Vec<(Uuid, Instant)>,
    pub stream_ends: u64,
    pub stream_errors: u64,
    pub resyncs: u64,
}

/// What one user's stream saw of the large channel: when it was connected, and which
/// posts it received. A post made while the stream was connected (with a margin at both
/// ends) and never received is a lost event.
#[derive(Default)]
pub struct StreamLog {
    inner: Mutex<StreamLogInner>,
}

#[derive(Default)]
struct StreamLogInner {
    connected: Vec<(Instant, Option<Instant>)>,
    received: HashSet<Uuid>,
}

impl StreamLog {
    pub fn opened(&self) {
        self.inner
            .lock()
            .unwrap()
            .connected
            .push((Instant::now(), None));
    }

    pub fn closed(&self) {
        if let Some(last) = self.inner.lock().unwrap().connected.last_mut() {
            last.1.get_or_insert(Instant::now());
        }
    }

    /// Notes that the stream's page has the message; true when it did not have it yet.
    pub fn received(&self, id: Uuid) -> bool {
        self.inner.lock().unwrap().received.insert(id)
    }

    /// Of `posts`, how many this stream should have received (it was connected from a
    /// second before to `grace` after the post) and how many of those it did not.
    pub fn lost(&self, posts: &[(Uuid, Instant)], grace: Duration, now: Instant) -> (u64, u64) {
        let i = self.inner.lock().unwrap();
        let margin = Duration::from_secs(1);
        let (mut expected, mut lost) = (0, 0);
        for (id, at) in posts {
            if *at + grace > now {
                continue;
            }
            let covered = i.connected.iter().any(|(open, close)| {
                *open + margin <= *at && close.is_none_or(|c| c >= *at + grace)
            });
            if covered {
                expected += 1;
                if !i.received.contains(id) {
                    lost += 1;
                }
            }
        }
        (expected, lost)
    }
}
