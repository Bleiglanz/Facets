//! Connection pool, per-request transaction and error mapping.

use anyhow::{Context, Result, bail};
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::ops::{Deref, DerefMut};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard};
use uuid::Uuid;

pub type Tx = Transaction<'static, Postgres>;

/// How long a request waits for a pooled connection before it is answered 503.
pub const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool> {
    // No just-in-time compilation: the queries are short, but the navigation view joins
    // many row-level-secured tables, which the planner prices high enough to compile them,
    // and compiling takes far longer (most of a second) than running them.
    let opts = PgConnectOptions::from_str(url)
        .context("invalid database URL")?
        .options([("jit", "off")]);
    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        // A full pool answers 503 ("busy, retry") after this, instead of hanging.
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_with(opts)
        .await
        .context("cannot connect to the database")?;
    check_version(&pool).await?;
    Ok(pool)
}

/// PostgreSQL 18 is required: the schema uses the built-in `uuidv7()`.
pub async fn check_version(pool: &PgPool) -> Result<()> {
    let v: String = sqlx::query_scalar("select current_setting('server_version_num')")
        .fetch_one(pool)
        .await?;
    let n: i64 = v.parse().unwrap_or(0);
    if n < 180000 {
        bail!(
            "PostgreSQL 18 or newer is required (the server reports version number {n}); \
             the schema uses the built-in uuidv7()"
        );
    }
    Ok(())
}

/// Begins a transaction acting as `principal`. Used by long-lived handlers (SSE, WebSocket,
/// collaboration persistence) that open one short transaction per database action.
pub async fn begin_as(pool: &PgPool, principal: Uuid) -> Result<Tx, sqlx::Error> {
    let mut tx = crate::diag::begin(pool).await?;
    if let Err(e) = set_principal(&mut tx, principal).await {
        let _ = tx.rollback().await;
        return Err(e);
    }
    Ok(tx)
}

/// Ends a transaction explicitly: commit when `result` is `Ok`, roll back otherwise. Every
/// transaction ends through here or through an explicit `commit`/`rollback`, so that no
/// connection goes back to the pool with a transaction still open.
pub async fn finish<T, E: From<sqlx::Error>>(tx: Tx, result: Result<T, E>) -> Result<T, E> {
    match result {
        Ok(v) => {
            tx.commit().await?;
            Ok(v)
        }
        Err(e) => {
            if let Err(rb) = tx.rollback().await {
                tracing::warn!(error = %rb, "rollback failed");
            }
            Err(e)
        }
    }
}

pub async fn set_principal(conn: &mut PgConnection, principal: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("select set_config('app.principal', $1, true)")
        .bind(principal.to_string())
        .execute(conn)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The request transaction. The auth middleware begins it, sets the principal and puts it into
// the request extensions; it commits when the response is a success and rolls back otherwise.
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct TxSlot(pub Arc<Mutex<Option<Tx>>>);

impl TxSlot {
    pub fn new(tx: Tx) -> Self {
        TxSlot(Arc::new(Mutex::new(Some(tx))))
    }

    pub async fn take(&self) -> Option<Tx> {
        self.0.lock().await.take()
    }
}

/// Extractor handing out the request transaction.
#[derive(Clone)]
pub struct Db(TxSlot);

impl Db {
    /// Locks the transaction for a sequence of queries. The guard dereferences to the
    /// connection: `sqlx::query(..).fetch_all(&mut *db.conn().await?)`.
    pub async fn conn(&self) -> Result<DbGuard<'_>, AppError> {
        let guard = self.0.0.lock().await;
        if guard.is_none() {
            return Err(AppError::internal("request transaction already finished"));
        }
        Ok(DbGuard(guard))
    }

    /// Commits the request transaction now and gives its connection back, before work that
    /// is not database work (password hashing). Continue with [`Db::resume`].
    pub async fn pause(&self) -> Result<(), AppError> {
        let tx = self.0.0.lock().await.take();
        match tx {
            Some(tx) => Ok(tx.commit().await?),
            None => Err(AppError::internal("request transaction already finished")),
        }
    }

    /// Begins a new request transaction as `principal` after [`Db::pause`].
    pub async fn resume(&self, pool: &PgPool, principal: Uuid) -> Result<(), AppError> {
        let tx = begin_as(pool, principal).await?;
        let stale = self.0.0.lock().await.replace(tx);
        if let Some(stale) = stale {
            stale.rollback().await?;
        }
        Ok(())
    }

    /// Replaces the request transaction by a fresh one. Schema changes (`ALTER TABLE` on a
    /// user table, recreating its view) take an exclusive lock: they run in a short
    /// transaction of their own, on a connection that has read nothing else in it.
    pub async fn fresh(&self, pool: &PgPool, principal: Uuid) -> Result<(), AppError> {
        self.pause().await?;
        self.resume(pool, principal).await
    }
}

pub struct DbGuard<'a>(MutexGuard<'a, Option<Tx>>);

impl Deref for DbGuard<'_> {
    type Target = PgConnection;
    fn deref(&self) -> &PgConnection {
        self.0.as_ref().expect("transaction present")
    }
}

impl DerefMut for DbGuard<'_> {
    fn deref_mut(&mut self) -> &mut PgConnection {
        self.0.as_mut().expect("transaction present")
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Db {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        parts
            .extensions
            .get::<TxSlot>()
            .cloned()
            .map(Db)
            .ok_or(AppError::Unauthorized)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for Db {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Option<Self>, AppError> {
        Ok(parts.extensions.get::<TxSlot>().cloned().map(Db))
    }
}

// ---------------------------------------------------------------------------
// Errors, mapped in one place.
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not signed in")]
    Unauthorized,
    #[error("you don't have permission to do that")]
    Forbidden,
    #[error("not found")]
    NotFound,
    /// A rule was violated; the message is presentable to the user.
    #[error("{0}")]
    Rule(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("too many attempts, try again later")]
    TooManyRequests,
    /// An upload is larger than the limit; the message names the limit.
    #[error("{0}")]
    TooLarge(String),
    /// The pool is exhausted or a lock was not available in time; trying again helps.
    #[error("the server is busy, try again in a moment")]
    Busy,
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

impl AppError {
    pub fn internal(msg: &str) -> Self {
        AppError::Internal(anyhow::anyhow!(msg.to_string()))
    }

    pub fn status(&self) -> StatusCode {
        match self {
            AppError::Unauthorized => StatusCode::UNAUTHORIZED,
            AppError::Forbidden => StatusCode::FORBIDDEN,
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Rule(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            AppError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            AppError::Busy => StatusCode::SERVICE_UNAVAILABLE,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::RowNotFound => AppError::NotFound,
            sqlx::Error::PoolTimedOut => {
                tracing::warn!("no database connection within the acquire timeout");
                AppError::Busy
            }
            sqlx::Error::Database(db) => match db.code().as_deref() {
                Some("42501") => AppError::Forbidden,
                Some("P0001") => AppError::Rule(presentable(db.message())),
                Some("P0002") => AppError::NotFound,
                Some("23505") => AppError::Conflict(conflict_message(db.constraint())),
                // lock_not_available: `lock_timeout` ran out.
                Some("55P03") => {
                    tracing::warn!(message = db.message(), "lock not available");
                    AppError::Busy
                }
                // Invalid input (bad uuid, number out of range, bad date) is the caller's fault.
                Some(c) if c.starts_with("22") => AppError::BadRequest(db.message().to_string()),
                _ => AppError::Internal(e.into()),
            },
            _ => AppError::Internal(e.into()),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        AppError::Internal(e)
    }
}

/// Capitalises a database rule message for display.
pub fn presentable(msg: &str) -> String {
    let mut c = msg.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "That is not allowed".into(),
    }
}

fn conflict_message(constraint: Option<&str>) -> String {
    match constraint {
        Some("column_def_name") => "A column with this name already exists".into(),
        Some("principal_name_key") => "This name is already taken".into(),
        _ => "This already exists".into(),
    }
}

/// Marker put on error responses so the error-page layer can render a full page for
/// navigations, while fragments and the API keep the short body.
#[derive(Clone, Debug)]
pub struct ErrorMarker {
    pub status: StatusCode,
    pub message: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let message = match &self {
            AppError::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                "Something went wrong".to_string()
            }
            other => {
                let s = other.to_string();
                presentable(&s)
            }
        };
        let mut res = (status, message.clone()).into_response();
        res.extensions_mut().insert(ErrorMarker { status, message });
        res
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_messages_are_presentable() {
        assert_eq!(
            presentable("move would create a cycle"),
            "Move would create a cycle"
        );
    }
}
