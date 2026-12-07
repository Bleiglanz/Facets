//! Sessions: the cookie `facets_sid` holds 32 random bytes (base64url); the table stores
//! only their SHA-256. Lifetime is sliding: `last_seen` and `expires_at` are refreshed at
//! most once a minute.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub const COOKIE: &str = "facets_sid";

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub async fn create(
    conn: &mut PgConnection,
    principal: Uuid,
    ttl_days: i64,
) -> Result<String, sqlx::Error> {
    let token = new_token();
    sqlx::query(
        "insert into session (token_hash, principal_id, expires_at)
         values ($1, $2, now() + make_interval(days => $3))",
    )
    .bind(token_hash(&token))
    .bind(principal)
    .bind(ttl_days as i32)
    .execute(conn)
    .await?;
    Ok(token)
}

/// The principal of a valid session, if any. Needs no principal: `session` has no RLS.
pub async fn lookup(conn: &mut PgConnection, token: &str) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "select principal_id from session where token_hash = $1 and expires_at > now()",
    )
    .bind(token_hash(token))
    .fetch_optional(conn)
    .await
}

/// Slides the expiry forward, at most once a minute. Returns true when it did.
pub async fn touch(
    conn: &mut PgConnection,
    token: &str,
    ttl_days: i64,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "update session set last_seen = now(), expires_at = now() + make_interval(days => $2)
         where token_hash = $1 and last_seen < now() - interval '1 minute'",
    )
    .bind(token_hash(token))
    .bind(ttl_days as i32)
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

/// Ends every session of a principal except the one given (password change).
pub async fn delete_others(
    conn: &mut PgConnection,
    principal: Uuid,
    keep_token: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("delete from session where principal_id = $1 and token_hash is distinct from $2")
        .bind(principal)
        .bind(keep_token.map(token_hash))
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn purge_expired(pool: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("delete from session where expires_at < now()")
        .execute(pool)
        .await?
        .rows_affected())
}
