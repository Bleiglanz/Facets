//! Load test for Facets (implementation4.md, item 2).
//!
//!   loadtest seed --db <url of facets_app> --users 2000 --out data.json
//!   loadtest run  --url http://127.0.0.1:8092 --data data.json --admin-db <superuser url>
//!                 --db-name <database> --pid <server pid> --out <directory>
//!                 [--steps 100,250,500,1000,2000] [--secs 300] [--warmup 30]
//!                 [--fault-users 250] [--fault-every 30]
//!
//! `scripts/loadtest.sh` does both against a fresh database and a release build. The tool
//! reports; it never fails a build.

mod seed;
mod sim;
mod stats;

use anyhow::{Context, Result, bail};
use sim::Ctx;
use sqlx::postgres::PgPoolOptions;
use stats::{Class, Snapshot, Stats, StreamLog, percentile};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Users signed in per second while a step is being reached.
const RAMP_PER_SECOND: u64 = 20;
/// An event not seen this long after its post is lost.
const GRACE: Duration = Duration::from_secs(10);

fn args() -> (String, HashMap<String, String>) {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_default();
    let mut map = HashMap::new();
    while let Some(k) = it.next() {
        if let Some(name) = k.strip_prefix("--") {
            map.insert(name.to_string(), it.next().unwrap_or_default());
        }
    }
    (cmd, map)
}

fn need<'a>(a: &'a HashMap<String, String>, k: &str) -> Result<&'a str> {
    a.get(k)
        .map(String::as_str)
        .with_context(|| format!("--{k} is missing"))
}

fn number<T: std::str::FromStr>(a: &HashMap<String, String>, k: &str, default: T) -> Result<T> {
    match a.get(k) {
        Some(v) => v
            .parse()
            .ok()
            .with_context(|| format!("--{k}: {v:?} is not a number")),
        None => Ok(default),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let (cmd, a) = args();
    match cmd.as_str() {
        "seed" => {
            let users = number(&a, "users", 2000usize)?;
            let data = seed::seed(need(&a, "db")?, users).await?;
            std::fs::write(need(&a, "out")?, serde_json::to_vec(&data)?)?;
            Ok(())
        }
        "run" => run(&a).await,
        _ => bail!("usage: loadtest seed|run … (see tools/loadtest/src/main.rs)"),
    }
}

/// What the sampler saw during a window.
#[derive(Default, Clone)]
struct Samples {
    pg_active: Vec<f64>,
    pg_waiting: Vec<f64>,
    pg_sessions: Vec<f64>,
    server_cpu: Vec<f64>,
    server_rss_mb: Vec<f64>,
    postgres_cpu: Vec<f64>,
    tool_cpu: Vec<f64>,
}

/// CPU time of a process in clock ticks (100 a second on Linux), and its resident memory
/// in megabytes.
fn process(pid: u32) -> Option<(u64, f64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command may contain spaces; the fields after its closing bracket are fixed.
    let rest: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let ticks = rest.get(11)?.parse::<u64>().ok()? + rest.get(12)?.parse::<u64>().ok()?;
    let rss_pages: f64 = rest.get(21)?.parse().ok()?;
    Some((ticks, rss_pages * 4096.0 / 1_048_576.0))
}

/// The CPU ticks of every process with this command name.
fn ticks_of(command: &str) -> u64 {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let mut sum = 0;
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        if comm.trim() == command {
            sum += process(pid).map(|p| p.0).unwrap_or(0);
        }
    }
    sum
}

/// Samples PostgreSQL's sessions and the processes every two seconds until told to stop.
async fn sampler(
    admin: sqlx::PgPool,
    db_name: String,
    pid: u32,
    mut stop: watch::Receiver<bool>,
) -> Samples {
    let mut s = Samples::default();
    let me = std::process::id();
    let mut last = (
        Instant::now(),
        process(pid).map(|p| p.0),
        ticks_of("postgres"),
        process(me).map(|p| p.0),
    );
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = stop.changed() => return s,
        }
        let row: Result<(i64, i64, i64), _> = sqlx::query_as(
            "select count(*) filter (where state = 'active'),
                    count(*) filter (where wait_event_type = 'Lock'),
                    count(*)
             from pg_stat_activity
             where datname = $1 and pid <> pg_backend_pid() and backend_type = 'client backend'",
        )
        .bind(&db_name)
        .fetch_one(&admin)
        .await;
        if let Ok((active, waiting, all)) = row {
            s.pg_active.push(active as f64);
            s.pg_waiting.push(waiting as f64);
            s.pg_sessions.push(all as f64);
        }
        let now = (
            Instant::now(),
            process(pid).map(|p| p.0),
            ticks_of("postgres"),
            process(me).map(|p| p.0),
        );
        let secs = now.0.duration_since(last.0).as_secs_f64();
        let pct = |a: u64, b: u64| (b.saturating_sub(a)) as f64 / secs;
        if let (Some(a), Some(b)) = (last.1, now.1) {
            s.server_cpu.push(pct(a, b));
        }
        s.postgres_cpu.push(pct(last.2, now.2));
        if let (Some(a), Some(b)) = (last.3, now.3) {
            s.tool_cpu.push(pct(a, b));
        }
        if let Some((_, rss)) = process(pid) {
            s.server_rss_mb.push(rss);
        }
        last = now;
    }
}

fn avg(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

/// The result of one measured window.
struct Step {
    label: String,
    users: usize,
    secs: f64,
    snap: Snapshot,
    samples: Samples,
    streams_open: usize,
    login_errors: u64,
    /// Large-channel events: expected on connected streams, and not received.
    expected: u64,
    lost: u64,
    /// Times the listening connection was terminated (fault run).
    terminated: u64,
}

struct Phase {
    ctx: Arc<Ctx>,
    stop: watch::Sender<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    started: usize,
}

impl Phase {
    fn new(url: &str, data: &seed::Data) -> Phase {
        let ctx = Arc::new(Ctx {
            url: url.to_string(),
            data: data.clone(),
            stats: Stats::default(),
            logs: (0..data.users.len())
                .map(|_| StreamLog::default())
                .collect(),
        });
        let (stop, rx) = watch::channel(false);
        let tasks = vec![tokio::spawn(sim::large_channel_poster(ctx.clone(), rx))];
        Phase {
            ctx,
            stop,
            tasks,
            started: 0,
        }
    }

    /// Brings the number of users up to `users`.
    async fn ramp(&mut self, users: usize) {
        while self.started < users {
            self.tasks.push(tokio::spawn(sim::run_user(
                self.ctx.clone(),
                self.started,
                self.stop.subscribe(),
            )));
            self.started += 1;
            tokio::time::sleep(Duration::from_millis(1000 / RAMP_PER_SECOND)).await;
        }
    }

    async fn end(self) {
        let _ = self.stop.send(true);
        for t in self.tasks {
            let _ = tokio::time::timeout(Duration::from_secs(20), t).await;
        }
    }
}

struct Measure<'a> {
    admin: &'a sqlx::PgPool,
    db_name: &'a str,
    pid: u32,
    warmup: u64,
    secs: u64,
}

impl Measure<'_> {
    /// Warms up, measures for the window, and gathers what was seen. `fault_every`:
    /// terminate the server's listening connection at this interval.
    async fn window(&self, phase: &Phase, label: &str, fault_every: Option<u64>) -> Step {
        let ctx = &phase.ctx;
        eprintln!(
            "{label}: {} users, warming up {} s",
            phase.started, self.warmup
        );
        tokio::time::sleep(Duration::from_secs(self.warmup)).await;
        ctx.stats.start();
        let at = Instant::now();
        let (stop_tx, stop_rx) = watch::channel(false);
        let sampling = tokio::spawn(sampler(
            self.admin.clone(),
            self.db_name.to_string(),
            self.pid,
            stop_rx.clone(),
        ));
        let killer = fault_every.map(|every| {
            let (admin, db, mut stop) = (self.admin.clone(), self.db_name.to_string(), stop_rx);
            tokio::spawn(async move {
                let mut n = 0u64;
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(every)) => {}
                        _ = stop.changed() => return n,
                    }
                    let done: Result<Vec<(bool,)>, _> = sqlx::query_as(
                        "select pg_terminate_backend(pid) from pg_stat_activity
                         where datname = $1 and query ilike 'listen %'",
                    )
                    .bind(&db)
                    .fetch_all(&admin)
                    .await;
                    n += done.map(|d| d.len() as u64).unwrap_or(0);
                }
            })
        });
        eprintln!("{label}: measuring {} s", self.secs);
        tokio::time::sleep(Duration::from_secs(self.secs)).await;
        // Events of the last posts are still on their way.
        tokio::time::sleep(GRACE).await;
        ctx.stats.stop();
        let secs = at.elapsed().as_secs_f64();
        let _ = stop_tx.send(true);
        let samples = sampling.await.unwrap_or_default();
        let terminated = match killer {
            Some(k) => k.await.unwrap_or(0),
            None => 0,
        };
        let snap = ctx.stats.snapshot();
        let now = Instant::now();
        let (mut expected, mut lost) = (0, 0);
        for log in &ctx.logs[..phase.started] {
            let (e, l) = log.lost(&snap.posts, GRACE, now);
            expected += e;
            lost += l;
        }
        Step {
            label: label.to_string(),
            users: phase.started,
            secs,
            snap,
            samples,
            streams_open: ctx.stats.streams_open.load(Ordering::Relaxed),
            login_errors: ctx.stats.login_errors.load(Ordering::Relaxed),
            expected,
            lost,
            terminated,
        }
    }
}

async fn run(a: &HashMap<String, String>) -> Result<()> {
    let url = need(a, "url")?.trim_end_matches('/').to_string();
    let data: seed::Data = serde_json::from_slice(&std::fs::read(need(a, "data")?)?)?;
    let out = std::path::PathBuf::from(need(a, "out")?);
    std::fs::create_dir_all(&out)?;
    let steps: Vec<usize> = a
        .get("steps")
        .map(String::as_str)
        .unwrap_or("100,250,500,1000,2000")
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .filter(|n| *n <= data.users.len())
        .collect();
    let admin = PgPoolOptions::new()
        .max_connections(2)
        .connect(need(a, "admin-db")?)
        .await
        .context("connecting as the administrator")?;
    let version: String = sqlx::query_scalar("select version()")
        .fetch_one(&admin)
        .await?;
    let measure = Measure {
        admin: &admin,
        db_name: need(a, "db-name")?,
        pid: number(a, "pid", 0u32)?,
        warmup: number(a, "warmup", 30u64)?,
        secs: number(a, "secs", 300u64)?,
    };
    let fault_users = number(a, "fault-users", 250usize)?.min(data.users.len());
    let fault_every = number(a, "fault-every", 30u64)?;

    let mut results = Vec::new();
    let mut phase = Phase::new(&url, &data);
    for users in &steps {
        phase.ramp(*users).await;
        let step = measure
            .window(&phase, &format!("{users} users"), None)
            .await;
        eprintln!("{}", headline_row(&step));
        results.push(step);
        write_report(&out, &version, &measure, &results, None)?;
    }
    phase.end().await;

    // The fault run: the listening connection is terminated on the server side.
    let mut fault = None;
    if fault_users > 0 {
        let mut phase = Phase::new(&url, &data);
        phase.ramp(fault_users).await;
        let step = measure
            .window(
                &phase,
                &format!("fault run, {fault_users} users"),
                Some(fault_every),
            )
            .await;
        eprintln!(
            "fault run: {} terminations, {} of {} events lost",
            step.terminated, step.lost, step.expected
        );
        phase.end().await;
        fault = Some(step);
    }
    write_report(&out, &version, &measure, &results, fault.as_ref())?;
    eprintln!("results in {}", out.display());
    Ok(())
}

fn class(s: &Step, name: &str) -> Class {
    s.snap.classes.get(name).cloned().unwrap_or_default()
}

fn error_rate(s: &Step) -> f64 {
    let (mut n, mut e) = (0u64, 0u64);
    for c in s.snap.classes.values() {
        n += c.ms.len() as u64;
        e += c.errors;
    }
    if n == 0 {
        0.0
    } else {
        e as f64 * 100.0 / n as f64
    }
}

fn requests(s: &Step) -> usize {
    s.snap
        .classes
        .iter()
        .filter(|(k, _)| **k != "dashboard")
        .map(|(_, c)| c.ms.len())
        .sum()
}

const HEADLINE: &str = "| Users | Requests/s | Errors | Page p95 | Cell edit p95 | Search p95 | Event arrival p95 | Message visible p95 | Pool wait p95 | PG active avg / max | PG waiting max | Server CPU avg | Server memory max |\n|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|";

fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} s", v / 1000.0)
    } else if v >= 10.0 {
        format!("{v:.0} ms")
    } else {
        format!("{v:.1} ms")
    }
}

fn headline_row(s: &Step) -> String {
    let p95 = |name: &str| ms(percentile(&mut class(s, name).ms, 0.95));
    format!(
        "| {} | {:.0} | {:.2} % | {} | {} | {} | {} | {} | {} | {:.1} / {:.0} | {:.0} | {:.0} % | {:.0} MB |",
        s.users,
        requests(s) as f64 / s.secs,
        error_rate(s),
        p95("page"),
        p95("cell edit"),
        p95("search"),
        ms(percentile(&mut s.snap.event_ms.clone(), 0.95)),
        ms(percentile(&mut s.snap.visible_ms.clone(), 0.95)),
        ms(percentile(&mut s.snap.pool_ms.clone(), 0.95)),
        avg(&s.samples.pg_active),
        max(&s.samples.pg_active),
        max(&s.samples.pg_waiting),
        avg(&s.samples.server_cpu),
        max(&s.samples.server_rss_mb),
    )
}

fn detail(s: &Step, md: &mut String) {
    let _ = writeln!(md, "\n### {}\n", s.label);
    let _ = writeln!(
        md,
        "Measured for {:.0} s. Streams open at the end: {} of {}; streams that ended and were reopened: {}; \
         stream requests refused or failed: {}; times a stream was told to fetch again: {}; \
         sign-ins refused so far: {}.\n",
        s.secs,
        s.streams_open,
        s.users,
        s.snap.stream_ends,
        s.snap.stream_errors,
        s.snap.resyncs,
        s.login_errors
    );
    let _ = writeln!(
        md,
        "| Request class | Count | Errors | p50 | p95 | p99 |\n|---|---:|---:|---:|---:|---:|"
    );
    for (name, c) in &s.snap.classes {
        let mut v = c.ms.clone();
        let _ = writeln!(
            md,
            "| {name} | {} | {} | {} | {} | {} |",
            v.len(),
            c.errors,
            ms(percentile(&mut v, 0.50)),
            ms(percentile(&mut v, 0.95)),
            ms(percentile(&mut v, 0.99)),
        );
    }
    let mut ev = s.snap.event_ms.clone();
    let mut vis = s.snap.visible_ms.clone();
    let mut pool = s.snap.pool_ms.clone();
    let _ = writeln!(
        md,
        "\n| Measure | Value |\n|---|---:|\n\
         | Write to arrival on other streams, p50 / p95 / p99 ({} arrivals) | {} / {} / {} |\n\
         | Post to visible after refetch, p50 / p95 / p99 ({} fetches) | {} / {} / {} |\n\
         | Pool wait, p50 / p95 / p99 / max | {} / {} / {} / {} |\n\
         | PostgreSQL sessions of the application: active avg / max, waiting on a lock max, open max | {:.1} / {:.0}, {:.0}, {:.0} |\n\
         | Server process: CPU avg / max (100 % is one core), memory max | {:.0} % / {:.0} %, {:.0} MB |\n\
         | PostgreSQL processes: CPU avg / max | {:.0} % / {:.0} % |\n\
         | Load generator: CPU avg / max | {:.0} % / {:.0} % |\n\
         | Large-channel events: expected on connected streams, lost | {}, {} |",
        ev.len(),
        ms(percentile(&mut ev, 0.50)),
        ms(percentile(&mut ev, 0.95)),
        ms(percentile(&mut ev, 0.99)),
        vis.len(),
        ms(percentile(&mut vis, 0.50)),
        ms(percentile(&mut vis, 0.95)),
        ms(percentile(&mut vis, 0.99)),
        ms(percentile(&mut pool, 0.50)),
        ms(percentile(&mut pool, 0.95)),
        ms(percentile(&mut pool, 0.99)),
        ms(max(&pool)),
        avg(&s.samples.pg_active),
        max(&s.samples.pg_active),
        max(&s.samples.pg_waiting),
        max(&s.samples.pg_sessions),
        avg(&s.samples.server_cpu),
        max(&s.samples.server_cpu),
        max(&s.samples.server_rss_mb),
        avg(&s.samples.postgres_cpu),
        max(&s.samples.postgres_cpu),
        avg(&s.samples.tool_cpu),
        max(&s.samples.tool_cpu),
        s.expected,
        s.lost,
    );
}

fn machine() -> String {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let model = cpuinfo
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split(':').nth(1))
        .map(str::trim)
        .unwrap_or("unknown CPU")
        .to_string();
    let threads = cpuinfo
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    let mem_kb: f64 = read("/proc/meminfo")
        .lines()
        .find(|l| l.starts_with("MemTotal"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let kernel = read("/proc/sys/kernel/osrelease");
    format!(
        "{model}, {threads} hardware threads, {:.0} GB memory, Linux {}",
        mem_kb / 1_048_576.0,
        kernel.trim()
    )
}

/// Writes `results.md` (the tables of docs/loadtest.md) into the output directory. Called
/// after every step, so a run that is cut short leaves what it measured.
fn write_report(
    out: &std::path::Path,
    version: &str,
    m: &Measure<'_>,
    steps: &[Step],
    fault: Option<&Step>,
) -> Result<()> {
    let mut md = String::new();
    let _ = writeln!(md, "## Machine\n");
    let _ = writeln!(md, "- {}", machine());
    let _ = writeln!(md, "- {}", version.split(" on ").next().unwrap_or(version));
    let _ = writeln!(
        md,
        "- Server, PostgreSQL and the load generator ran on this one machine.\n"
    );
    let _ = writeln!(
        md,
        "## Numbers per step\n\nEach step: {} s of warm-up after the last user signed in, then {} s measured \
         (plus {} s in which the last events are awaited).\n",
        m.warmup,
        m.secs,
        GRACE.as_secs()
    );
    let _ = writeln!(md, "{HEADLINE}");
    for s in steps {
        let _ = writeln!(md, "{}", headline_row(s));
    }
    for s in steps {
        detail(s, &mut md);
    }
    if let Some(f) = fault {
        let _ = writeln!(md, "\n## Fault run\n");
        let _ = writeln!(
            md,
            "{} users; the server's listening connection to PostgreSQL was terminated {} times. \
             Large-channel events expected on streams that were connected: {}. **Never arrived: {}.**",
            f.users, f.terminated, f.expected, f.lost
        );
        let _ = writeln!(md, "\n{HEADLINE}\n{}", headline_row(f));
        detail(f, &mut md);
    }
    std::fs::write(out.join("results.md"), md)?;
    Ok(())
}
