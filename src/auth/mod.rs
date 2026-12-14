//! Authentication: password hashing, sessions, login, middleware.

pub mod middleware;
pub mod password;
pub mod ratelimit;
pub mod rules;
pub mod session;

pub use middleware::CurrentUser;

use anyhow::{Result, bail};
use sqlx::PgPool;
use uuid::Uuid;

/// The system principal (the master account).
pub const SYSTEM: Uuid = Uuid::from_u128(0x00000000_0000_7000_8000_000000000001);
/// The "everyone" group.
pub const EVERYONE: Uuid = Uuid::from_u128(0x00000000_0000_7000_8000_000000000002);

/// Sets a password acting as the master (`facets set-password`) and ends the user's
/// sessions. A running server closes their open connections at its next session sweep.
pub async fn set_password_as_master(pool: &PgPool, username: &str, hash: &str) -> Result<()> {
    let mut tx = crate::db::begin_as(pool, SYSTEM).await?;
    let work = async {
        let id: Option<Uuid> = sqlx::query_scalar(
            "select p.object_id from principal p join object o on o.id = p.object_id
             where p.name = $1 and p.kind <> 'group' and o.deleted_at is null",
        )
        .bind(username)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(id) = id else {
            bail!("no such user: {username}")
        };
        sqlx::query("select auth_set_password($1, $2)")
            .bind(id)
            .bind(hash)
            .execute(&mut *tx)
            .await?;
        session::delete_all(&mut tx, id).await?;
        Ok(())
    }
    .await;
    crate::db::finish(tx, work).await
}
