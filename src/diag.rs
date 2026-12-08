//! Diagnostics for stalls: time spent waiting for a pooled connection, pool gauges, a
//! watchdog for a blocked runtime, and a snapshot of the database's activity when a request
//! is slow.

use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions, PgPool, Row};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A wait for a pooled connection longer than this is logged with the pool gauges.
pub const SLOW_ACQUIRE: Duration = Duration::from_millis(200);
/// A request running longer than this gets a database activity snapshot in the log.
pub const SLOW_REQUEST: Duration = Duration::from_secs(1);
const WATCHDOG_TICK: Duration = Duration::from_millis(100);
const WATCHDOG_LATE: Duration = Duration::from_millis(250);
const SNAPSHOT_EVERY: Duration = Duration::from_secs(5);

/// Callers currently waiting for a pooled connection.
static WAITING: AtomicUsize = AtomicUsize::new(0);

tokio::task_local! {
    /// Microseconds the current request has waited for pooled connections.
    static POOL_WAIT: AtomicU64;
}

/// Runs a request's future with a pool-wait counter; returns its output and the wait.
pub async fn with_request<F: Future>(f: F) -> (F::Output, Duration) {
    POOL_WAIT
        .scope(AtomicU64::new(0), async {
            let out = f.await;
            let waited = POOL_WAIT.with(|w| w.load(Ordering::Relaxed));
            (out, Duration::from_micros(waited))
        })
        .await
}

struct WaitGuard(Instant);

impl WaitGuard {
    fn start() -> Self {
        WAITING.fetch_add(1, Ordering::Relaxed);
        WaitGuard(Instant::now())
    }
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        // Also runs when the waiting future is cancelled.
        WAITING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Records one wait for a pooled connection: adds it to the request's counter and logs the
/// pool gauges when it was long.
fn record(pool: &PgPool, guard: WaitGuard, what: &'static str) {
    let waited = guard.0.elapsed();
    drop(guard);
    let _ = POOL_WAIT.try_with(|w| w.fetch_add(waited.as_micros() as u64, Ordering::Relaxed));
    if waited >= SLOW_ACQUIRE {
        tracing::warn!(
            what,
            wait_ms = waited.as_millis() as u64,
            size = pool.size(),
            idle = pool.num_idle(),
            waiting = WAITING.load(Ordering::Relaxed),
            "slow wait for a database connection"
        );
    }
}

/// `pool.begin()`, measured.
pub async fn begin(pool: &PgPool) -> Result<crate::db::Tx, sqlx::Error> {
    let guard = WaitGuard::start();
    let res = pool.begin().await;
    record(pool, guard, "begin");
    res
}

/// `pool.acquire()`, measured.
pub async fn acquire(
    pool: &PgPool,
) -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>, sqlx::Error> {
    let guard = WaitGuard::start();
    let res = pool.acquire().await;
    record(pool, guard, "acquire");
    res
}

/// Starts the watchdog: a task that sleeps 100 ms in a loop and logs when a wake-up is more
/// than 250 ms late, which means the runtime was blocked.
pub fn start_watchdog(shutdown: crate::shutdown::Shutdown) {
    tokio::spawn(async move {
        loop {
            let before = Instant::now();
            tokio::select! {
                _ = tokio::time::sleep(WATCHDOG_TICK) => {}
                _ = shutdown.wait() => return,
            }
            let late = before.elapsed().saturating_sub(WATCHDOG_TICK);
            if late > WATCHDOG_LATE {
                tracing::warn!(
                    late_ms = late.as_millis() as u64,
                    "watchdog: the runtime was blocked"
                );
            }
        }
    });
}

/// Takes database activity snapshots on its own connection, so it works while the pool is
/// exhausted. At most one snapshot every five seconds.
pub struct Snapshots {
    options: PgConnectOptions,
    last: Mutex<Option<Instant>>,
}

impl Snapshots {
    pub fn new(options: PgConnectOptions) -> Self {
        Snapshots {
            options,
            last: Mutex::new(None),
        }
    }

    /// Logs what every session of this database is doing. Called while a request is slow.
    pub fn take(self: &std::sync::Arc<Self>, pool: &PgPool, request: &str) {
        {
            let mut last = self.last.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < SNAPSHOT_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        tracing::warn!(
            request,
            size = pool.size(),
            idle = pool.num_idle(),
            waiting = WAITING.load(Ordering::Relaxed),
            "slow request: taking a database activity snapshot"
        );
        let this = self.clone();
        let request = request.to_string();
        tokio::spawn(async move {
            let work = async {
                let mut conn = this.options.connect().await?;
                let rows = sqlx::query(
                    "select pid, coalesce(state, '') as state,
                            coalesce(wait_event_type, '') as wait_event_type,
                            coalesce(wait_event, '') as wait_event,
                            coalesce(extract(epoch from now() - xact_start), 0)::float8 as xact_s,
                            pg_blocking_pids(pid)::text as blocked_by,
                            left(query, 120) as query
                     from pg_stat_activity
                     where datname = current_database() and pid <> pg_backend_pid()
                     order by xact_start nulls last",
                )
                .fetch_all(&mut conn)
                .await?;
                for r in rows {
                    tracing::warn!(
                        request = %request,
                        pid = r.get::<i32, _>("pid"),
                        state = %r.get::<String, _>("state"),
                        wait_event_type = %r.get::<String, _>("wait_event_type"),
                        wait_event = %r.get::<String, _>("wait_event"),
                        xact_s = r.get::<f64, _>("xact_s"),
                        blocked_by = %r.get::<String, _>("blocked_by"),
                        query = %r.get::<String, _>("query"),
                        "pg_stat_activity"
                    );
                }
                sqlx::Connection::close(conn).await
            };
            match tokio::time::timeout(Duration::from_secs(10), work).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "activity snapshot failed"),
                Err(_) => tracing::warn!("activity snapshot timed out"),
            }
        });
    }
}
