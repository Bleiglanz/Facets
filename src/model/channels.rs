//! Channels and direct conversations: what the channel page shows, unread counts and
//! read markers. Everything is read through RLS; a direct channel exists for exactly its
//! two participants.

use crate::db::{AppError, AppResult};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Channel {
    pub id: Uuid,
    pub name: String,
    pub topic: String,
    pub is_direct: bool,
}

/// A live channel the caller can read.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Channel>> {
    Ok(sqlx::query_as(
        "select c.object_id as id, c.name, c.topic, c.is_direct
         from channel c join object o on o.id = c.object_id
         where c.object_id = $1 and o.deleted_at is null",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// How many people can read the channel.
pub async fn members(conn: &mut PgConnection, id: Uuid) -> AppResult<i32> {
    Ok(sqlx::query_scalar("select reader_count($1)")
        .bind(id)
        .fetch_one(conn)
        .await?)
}

pub async fn set_topic(conn: &mut PgConnection, id: Uuid, topic: &str) -> AppResult<()> {
    let topic = topic.split_whitespace().collect::<Vec<_>>().join(" ");
    if topic.chars().count() > 250 {
        return Err(AppError::Rule(
            "A topic can be up to 250 characters long".into(),
        ));
    }
    if get(conn, id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    let n = sqlx::query("update channel set topic = $2 where object_id = $1 and not is_direct")
        .bind(id)
        .bind(&topic)
        .execute(conn)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Unread messages per channel, for every live channel the caller can read: messages by
/// others since the caller's read marker (all of them when there is none). Replies in
/// threads do not count; their authors are notified instead.
pub async fn unread(conn: &mut PgConnection) -> AppResult<Vec<(Uuid, i64)>> {
    Ok(sqlx::query_as(
        "select c.object_id, count(*)
         from channel c
         join object co on co.id = c.object_id and co.deleted_at is null
         left join read_marker r
                on r.container_id = c.object_id and r.principal_id = app_principal()
         join object m on m.container_id = c.object_id
                      and m.facet_id = facet('message') and m.deleted_at is null
                      and m.created_by <> app_principal()
                      and (r.last_read_at is null or m.created_at > r.last_read_at)
         group by c.object_id",
    )
    .fetch_all(conn)
    .await?)
}

/// The channels the caller can read, newest first: the sidebar listens to them for unread
/// counts, also while their space is collapsed.
pub async fn readable(conn: &mut PgConnection, limit: i64) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "select c.object_id from channel c join object o on o.id = c.object_id
         where o.deleted_at is null
         order by c.object_id desc
         limit $1",
    )
    .bind(limit)
    .fetch_all(conn)
    .await?)
}

/// When the caller last read a container, if ever.
pub async fn last_read(
    conn: &mut PgConnection,
    container: Uuid,
) -> AppResult<Option<OffsetDateTime>> {
    Ok(sqlx::query_scalar(
        "select last_read_at from read_marker
         where container_id = $1 and principal_id = app_principal()",
    )
    .bind(container)
    .fetch_optional(conn)
    .await?)
}

/// Marks everything in a container as read by the caller, and tells the caller's other
/// pages (they listen on their own principal id).
pub async fn mark_read(conn: &mut PgConnection, me: Uuid, container: Uuid) -> AppResult<()> {
    let readable: bool = sqlx::query_scalar(
        "select my_rights($1) & 1 <> 0
            and exists (select 1 from object where id = $1 and deleted_at is null)",
    )
    .bind(container)
    .fetch_one(&mut *conn)
    .await?;
    if !readable {
        return Err(AppError::NotFound);
    }
    sqlx::query(
        "insert into read_marker (principal_id, container_id, last_read_at)
         values (app_principal(), $1, clock_timestamp())
         on conflict (principal_id, container_id)
         do update set last_read_at = excluded.last_read_at",
    )
    .bind(container)
    .execute(&mut *conn)
    .await?;
    sqlx::query("select pg_notify('op', $1::text || ' ')")
        .bind(me)
        .execute(conn)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Direct {
    pub channel_id: Uuid,
    pub other_id: Uuid,
    pub other_name: String,
}

/// The caller's direct conversations, the most recently used first.
pub async fn directs(conn: &mut PgConnection) -> AppResult<Vec<Direct>> {
    Ok(sqlx::query_as(
        "select d.channel_id, d.other_id, d.other_name
         from dm_list() d
         order by (select max(m.created_at) from object m
                   where m.container_id = d.channel_id and m.deleted_at is null) desc nulls last,
                  lower(d.other_name)",
    )
    .fetch_all(conn)
    .await?)
}

/// The other side of a direct channel of the caller's.
pub async fn direct(conn: &mut PgConnection, channel: Uuid) -> AppResult<Option<Direct>> {
    Ok(sqlx::query_as(
        "select channel_id, other_id, other_name from dm_list() where channel_id = $1",
    )
    .bind(channel)
    .fetch_optional(conn)
    .await?)
}

/// Opens (or finds) the direct conversation with another user.
pub async fn open_direct(conn: &mut PgConnection, other: Uuid) -> AppResult<Uuid> {
    let known: bool = sqlx::query_scalar(
        "select exists (select 1 from principal p join object o on o.id = p.object_id
                        where p.object_id = $1 and p.kind = 'user' and o.deleted_at is null)",
    )
    .bind(other)
    .fetch_one(&mut *conn)
    .await?;
    if !known {
        return Err(AppError::NotFound);
    }
    Ok(sqlx::query_scalar("select dm_open($1)")
        .bind(other)
        .fetch_one(conn)
        .await?)
}

/// The people a direct conversation can be started with.
pub async fn people(conn: &mut PgConnection) -> AppResult<Vec<(Uuid, String)>> {
    Ok(sqlx::query_as(
        "select p.object_id, p.name from principal p join object o on o.id = p.object_id
         where o.deleted_at is null and p.kind = 'user'
           and p.object_id <> system_principal() and p.object_id <> app_principal()
         order by lower(p.name)",
    )
    .fetch_all(conn)
    .await?)
}
