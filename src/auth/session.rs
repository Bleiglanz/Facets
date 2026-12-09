//! Sessions: the cookie `facets_sid` holds 32 random bytes (base64url); the table stores
//! only their SHA-256. Lifetime is sliding: `last_seen` and `expires_at` are refreshed at
//! most once a minute.

use super::rules;
use rand::Rng;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

pub use super::rules::{COOKIE, token_hash};

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    rules::token_from(bytes)
}

pub async fn create(
    conn: &mut PgConnection,
    principal: Uuid,
    ttl_days: i64,
) -> Result<String, sqlx::Error> {
    let token = new_token();
    sqlx::query("insert into session (token_hash, principal_id, expires_at) values ($1, $2, $3)")
        .bind(token_hash(&token))
        .bind(principal)
        .bind(rules::expires_at(OffsetDateTime::now_utc(), ttl_days))
        .execute(conn)
        .await?;
    Ok(token)
}

/// The principal of a valid session, if any. Needs no principal: `session` has no RLS.
pub async fn lookup(conn: &mut PgConnection, token: &str) -> Result<Option<Uuid>, sqlx::Error> {
    let found: Option<(Uuid, OffsetDateTime)> =
        sqlx::query_as("select principal_id, expires_at from session where token_hash = $1")
            .bind(token_hash(token))
            .fetch_optional(conn)
            .await?;
    let now = OffsetDateTime::now_utc();
    Ok(found
        .filter(|(_, expires_at)| !rules::is_expired(*expires_at, now))
        .map(|(principal, _)| principal))
}

/// Slides the expiry forward, at most once a minute. Returns true when it did.
pub async fn touch(
    conn: &mut PgConnection,
    token: &str,
    ttl_days: i64,
) -> Result<bool, sqlx::Error> {
    let now = OffsetDateTime::now_utc();
    let r = sqlx::query(
        "update session set last_seen = $2, expires_at = $3
         where token_hash = $1 and last_seen < $4",
    )
    .bind(token_hash(token))
    .bind(now)
    .bind(rules::expires_at(now, ttl_days))
    .bind(rules::refresh_before(now))
    .execute(conn)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn delete(conn: &mut PgConnection, token: &str) -> Result<(), sqlx::Error> {
    sqlx::query("delete from session where token_hash = $1")
        .bind(token_hash(token))
        .execute(conn)
        .await?;
    Ok(())
}

/// Ends every session of a principal except the one given (password change). Returns the
/// token hashes of the sessions ended, for closing their connections.
pub async fn delete_others(
    conn: &mut PgConnection,
    principal: Uuid,
    keep_token: Option<&str>,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar(
        "delete from session where principal_id = $1 and token_hash is distinct from $2
         returning token_hash",
    )
    .bind(principal)
    .bind(keep_token.map(token_hash))
    .fetch_all(conn)
    .await
}

/// Ends every session of a principal (deactivation). Returns their token hashes.
pub async fn delete_all(
    conn: &mut PgConnection,
    principal: Uuid,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    delete_others(conn, principal, None).await
}

/// Deletes the sessions that have expired. Returns their token hashes.
pub async fn purge_expired(pool: &PgPool) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("delete from session where expires_at <= $1 returning token_hash")
        .bind(OffsetDateTime::now_utc())
        .fetch_all(pool)
        .await
}
