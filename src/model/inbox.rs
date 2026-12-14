//! The inbox: the caller's notifications. Row level security shows each person their own
//! rows only; a notification whose object was deleted, or can no longer be read, is left out.

use super::refs;
use crate::db::AppResult;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    /// mention, assigned, reply, state
    pub kind: String,
    pub actor: Uuid,
    pub actor_name: String,
    pub created_at: OffsetDateTime,
    pub unread: bool,
    /// The facet of the object the notification is about.
    pub facet: String,
    /// The title of the page it is on: the object itself, or where the message was posted.
    pub title: String,
    pub url: String,
    pub excerpt: String,
    /// The object is a reply in a thread (not a comment on a page).
    pub in_thread: bool,
}

/// How many notifications are unread.
pub async fn unread(conn: &mut PgConnection) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "select count(*) from notification t join object o on o.id = t.object_id
         where o.deleted_at is null and t.read_at is null",
    )
    .fetch_one(conn)
    .await?)
}

fn shorten(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 160 {
        let cut: String = flat.chars().take(160).collect();
        format!("{}…", cut.trim_end())
    } else {
        flat
    }
}

/// The newest notifications, newest first.
pub async fn list(conn: &mut PgConnection, limit: i64) -> AppResult<Vec<Item>> {
    type Row = (
        i64,
        Uuid,
        String,
        Uuid,
        Option<String>,
        OffsetDateTime,
        bool,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "select t.id, t.object_id, t.kind, t.actor, p.name, t.created_at, t.read_at is null
         from notification t join object o on o.id = t.object_id
         left join principal p on p.object_id = t.actor
         where o.deleted_at is null
         order by t.created_at desc, t.id desc
         limit $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = rows.iter().map(|r| r.1).collect();
    // Messages are shown with the page they were posted on; a reply is on the page of the
    // message it answers.
    let messages: Vec<(Uuid, String, Uuid, bool)> = sqlx::query_as(
        "select m.object_id, left(m.body, 400),
                case when pf.name = 'message' then po.container_id else o.container_id end,
                pf.name = 'message'
         from message m
         join object o on o.id = m.object_id
         join object po on po.id = o.container_id
         join facet_def pf on pf.id = po.facet_id
         where m.object_id = any($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let texts: Vec<(Uuid, String)> = sqlx::query_as(
        "select object_id, left(coalesce(body, ''), 400) from document where object_id = any($1)
         union all
         select object_id, left(coalesce(description, ''), 400) from ticket
         where object_id = any($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut wanted = ids.clone();
    wanted.extend(messages.iter().map(|m| m.2));
    wanted.sort();
    wanted.dedup();
    let found = refs::resolve(conn, &wanted).await?;
    let mut out = Vec::new();
    for (id, object, kind, actor, actor_name, created_at, unread) in rows {
        let Some(own) = found.get(&object) else {
            continue;
        };
        let (title, excerpt, in_thread) = match messages.iter().find(|m| m.0 == object) {
            Some((_, body, place, in_thread)) => match found.get(place) {
                Some(p) => (p.title.clone(), shorten(body), *in_thread),
                None => continue,
            },
            None => (
                own.title.clone(),
                texts
                    .iter()
                    .find(|t| t.0 == object)
                    .map(|t| shorten(&t.1))
                    .unwrap_or_default(),
                false,
            ),
        };
        out.push(Item {
            id,
            kind,
            actor,
            actor_name: actor_name.unwrap_or_else(|| "Someone".into()),
            created_at,
            unread,
            facet: own.facet.clone(),
            title,
            url: own.url.clone().unwrap_or_else(|| "/".into()),
            excerpt,
            in_thread,
        });
    }
    Ok(out)
}

/// Marks one notification read and says where it leads; None when it is not the caller's
/// or its object is gone.
pub async fn target(conn: &mut PgConnection, id: i64) -> AppResult<Option<String>> {
    let object: Option<Uuid> = sqlx::query_scalar(
        "select t.object_id from notification t join object o on o.id = t.object_id
         where o.deleted_at is null and t.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(object) = object else {
        return Ok(None);
    };
    Ok(refs::resolve(conn, &[object])
        .await?
        .get(&object)
        .and_then(|r| r.url.clone()))
}

/// Marks one notification read, or all of them. False when the one named is not among
/// the caller's notifications (read ones count: marking twice is no error).
pub async fn mark(conn: &mut PgConnection, id: Option<i64>) -> AppResult<bool> {
    sqlx::query(
        "update notification set read_at = now()
         where read_at is null and ($1::bigint is null or id = $1)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    match id {
        None => Ok(true),
        Some(id) => Ok(sqlx::query_scalar(
            "select exists (select 1 from notification where id = $1)",
        )
        .bind(id)
        .fetch_one(conn)
        .await?),
    }
}
