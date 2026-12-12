//! Messages: chat messages in channels, comments on objects and thread replies.
//! Read through RLS; written through `message_post`, `message_edit` and `message_delete`.

use super::content::{self, Content};
use super::refs;
use crate::db::{AppError, AppResult};
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// Messages per page: the newest first, then older ones on scroll.
pub const PAGE: i64 = 50;
/// The most messages a page that reaches back to one message loads at once.
pub const AT_MOST: i64 = 500;

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Message {
    pub id: Uuid,
    pub container_id: Uuid,
    pub author: Uuid,
    pub author_name: Option<String>,
    pub created_at: OffsetDateTime,
    pub edited_at: Option<OffsetDateTime>,
    pub content: Value,
    pub body: String,
    /// Thread replies (zero for replies and comments without replies).
    pub replies: i64,
    pub last_reply: Option<OffsetDateTime>,
    /// Attached files, filled in by [`with_files`].
    #[sqlx(skip)]
    pub files: Vec<crate::model::files::FileRow>,
    /// What was made from this message (tickets, documents), as far as the caller can
    /// read it.
    #[sqlx(skip)]
    pub made: Vec<crate::model::refs::Ref>,
    /// The tags the caller can read.
    #[sqlx(skip)]
    pub tags: Vec<crate::model::tags::Tag>,
}

/// Loads the attachments of a page of messages in one query.
async fn with_files(conn: &mut PgConnection, messages: &mut [Message]) -> AppResult<()> {
    let ids: Vec<Uuid> = messages.iter().map(|m| m.id).collect();
    let mut files = crate::model::files::attached_many(conn, &ids).await?;
    let made: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "select e.dst, e.src from edge e join object o on o.id = e.src
         where e.kind = 'derived' and e.dst = any($1) and o.deleted_at is null
         order by o.created_at",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let found = if made.is_empty() {
        Default::default()
    } else {
        let targets: Vec<Uuid> = made.iter().map(|m| m.1).collect();
        crate::model::refs::resolve(conn, &targets).await?
    };
    let mut tags = crate::model::tags::of_many(conn, &ids).await?;
    for m in messages {
        m.tags = tags.remove(&m.id).unwrap_or_default();
        m.files = files.remove(&m.id).unwrap_or_default();
        m.made = made
            .iter()
            .filter(|(src, _)| *src == m.id)
            .filter_map(|(_, made)| found.get(made).cloned())
            .collect();
    }
    Ok(())
}

const COLS: &str = "o.id, o.container_id, o.created_by as author, p.name as author_name,
    o.created_at, m.edited_at, m.content, m.body,
    (select count(*) from object r
      where r.container_id = o.id and r.facet_id = facet('message') and r.deleted_at is null) as replies,
    (select max(r.created_at) from object r
      where r.container_id = o.id and r.facet_id = facet('message') and r.deleted_at is null) as last_reply";

/// One page of the messages in `container`, oldest first: the newest [`PAGE`], or the ones
/// before the message `before`. Keyset paging on the time-ordered id, so the pages stay
/// stable while new messages arrive. The flag says whether older messages exist.
pub async fn page(
    conn: &mut PgConnection,
    container: Uuid,
    before: Option<Uuid>,
) -> AppResult<(Vec<Message>, bool)> {
    let sql = format!(
        "select {COLS}
         from object o
         join message m on m.object_id = o.id
         left join principal p on p.object_id = o.created_by
         where o.container_id = $1 and o.deleted_at is null
           and ($2::uuid is null or o.id < $2)
         order by o.id desc
         limit $3"
    );
    let mut rows: Vec<Message> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(container)
        .bind(before)
        .bind(PAGE + 1)
        .fetch_all(&mut *conn)
        .await?;
    let more = rows.len() as i64 > PAGE;
    rows.truncate(PAGE as usize);
    rows.reverse();
    with_files(conn, &mut rows).await?;
    Ok((rows, more))
}

/// The newest page, extended back to the message `at` when that one is older (at most
/// [`AT_MOST`] messages; beyond that the newest page is all there is).
pub async fn page_at(
    conn: &mut PgConnection,
    container: Uuid,
    at: Uuid,
) -> AppResult<(Vec<Message>, bool)> {
    let newer: i64 = sqlx::query_scalar(
        "select count(*) from object o
         where o.container_id = $1 and o.deleted_at is null and o.id >= $2
           and o.facet_id = facet('message')",
    )
    .bind(container)
    .bind(at)
    .fetch_one(&mut *conn)
    .await?;
    let want = (newer + PAGE / 2).clamp(PAGE, AT_MOST);
    let sql = format!(
        "select {COLS}
         from object o
         join message m on m.object_id = o.id
         left join principal p on p.object_id = o.created_by
         where o.container_id = $1 and o.deleted_at is null
         order by o.id desc
         limit $2"
    );
    let mut rows: Vec<Message> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(container)
        .bind(want + 1)
        .fetch_all(&mut *conn)
        .await?;
    let more = rows.len() as i64 > want;
    rows.truncate(want as usize);
    rows.reverse();
    with_files(conn, &mut rows).await?;
    Ok((rows, more))
}

/// The live, readable messages among `ids` that lie in `container`, oldest first.
pub async fn some(
    conn: &mut PgConnection,
    container: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<Message>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "select {COLS}
         from object o
         join message m on m.object_id = o.id
         left join principal p on p.object_id = o.created_by
         where o.id = any($2) and o.container_id = $1 and o.deleted_at is null
         order by o.id"
    );
    let mut found: Vec<Message> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(container)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await?;
    with_files(conn, &mut found).await?;
    Ok(found)
}

/// One live message, or None when it is deleted, unknown or unreadable.
pub async fn one(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Message>> {
    let sql = format!(
        "select {COLS}
         from object o
         join message m on m.object_id = o.id
         left join principal p on p.object_id = o.created_by
         where o.id = $1 and o.deleted_at is null"
    );
    let mut found: Vec<Message> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    with_files(conn, &mut found).await?;
    Ok(found.pop())
}

/// The ids mentioned in a page of messages, for one lookup of their names.
pub fn mentioned(messages: &[Message]) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for m in messages {
        if let Ok(c) = content::parse(&m.content) {
            for id in c.mentions() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

/// Validates what the browser sent and derives what is stored: the cleaned JSON, the
/// plain-text body and the mention ids.
async fn prepare(conn: &mut PgConnection, raw: &Value) -> AppResult<(Content, String, Vec<Uuid>)> {
    let parsed = content::parse(raw)?;
    let mentions = parsed.mentions();
    let names = refs::names(conn, &mentions).await?;
    let body = parsed.body(&names);
    Ok((parsed, body, mentions))
}

/// The caller's rights on a container; an unreadable one is "not found".
async fn readable(conn: &mut PgConnection, id: Uuid) -> AppResult<i32> {
    let (rights, deleted): (i32, Option<bool>) = sqlx::query_as(
        "select my_rights($1), (select deleted_at is not null from object where id = $1)",
    )
    .bind(id)
    .fetch_one(conn)
    .await?;
    if rights & 1 == 0 || deleted != Some(false) {
        return Err(AppError::NotFound);
    }
    Ok(rights)
}

/// Posts a message, a comment or a thread reply. `allow_blank` is for a message that
/// carries only attachments.
pub async fn post(
    conn: &mut PgConnection,
    container: Uuid,
    raw: &Value,
    allow_blank: bool,
) -> AppResult<Uuid> {
    readable(conn, container).await?;
    let (parsed, body, mentions) = prepare(conn, raw).await?;
    if parsed.is_blank() && !allow_blank {
        return Err(AppError::Rule("Write a message first".into()));
    }
    let id: Uuid = sqlx::query_scalar("select message_post($1, $2, $3, $4)")
        .bind(container)
        .bind(parsed.to_json())
        .bind(&body)
        .bind(&mentions)
        .fetch_one(&mut *conn)
        .await?;
    // A reply also changes what its thread's first message shows (the reply count):
    // whoever shows that message hears of it, at commit like every notification.
    sqlx::query(
        "select pg_notify('op', p.id::text || ' ' || coalesce(p.container_id::text, ''))
         from object p where p.id = $1 and p.facet_id = facet('message')",
    )
    .bind(container)
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

pub async fn edit(conn: &mut PgConnection, id: Uuid, raw: &Value) -> AppResult<()> {
    if one(conn, id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    let (parsed, body, mentions) = prepare(conn, raw).await?;
    if parsed.is_blank() {
        let has_files: bool = sqlx::query_scalar(
            "select exists (select 1 from object f where f.container_id = $1
                            and f.facet_id = facet('file') and f.deleted_at is null)",
        )
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
        if !has_files {
            return Err(AppError::Rule("A message cannot be empty".into()));
        }
    }
    sqlx::query("select message_edit($1, $2, $3, $4)")
        .bind(id)
        .bind(parsed.to_json())
        .bind(&body)
        .bind(&mentions)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn delete(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let Some(m) = one(conn, id).await? else {
        return Err(AppError::NotFound);
    };
    sqlx::query("select message_delete($1)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    // As in `post`: the thread's first message shows one reply less.
    sqlx::query(
        "select pg_notify('op', p.id::text || ' ' || coalesce(p.container_id::text, ''))
         from object p where p.id = $1 and p.facet_id = facet('message')",
    )
    .bind(m.container_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// The content of a message for the composer, with the names of its mentions.
pub async fn source(conn: &mut PgConnection, id: Uuid) -> AppResult<Value> {
    let m = one(conn, id).await?.ok_or(AppError::NotFound)?;
    let parsed = content::parse(&m.content)?;
    let labels = refs::names(conn, &parsed.mentions()).await?;
    Ok(parsed.to_editor_json(&labels))
}

/// What the caller may do in a container of messages.
#[derive(Debug, Clone, Copy)]
pub struct Rights(pub i32);

impl Rights {
    pub fn can_post(self) -> bool {
        self.0 & 2 != 0
    }
    /// Deleting other people's messages (the author's own are always theirs to delete).
    pub fn can_moderate(self) -> bool {
        self.0 & 8 != 0
    }
}

pub async fn rights(conn: &mut PgConnection, container: Uuid) -> AppResult<Rights> {
    Ok(Rights(readable(conn, container).await?))
}
