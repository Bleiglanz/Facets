//! Files: uploads attached to objects. The content lives in the files directory under its
//! SHA-256 (identical content is stored once); the `file` facet holds name, type and size.
//! Rights are those of the container, enforced by RLS and by `file_create`.

use crate::db::{AppError, AppResult};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

pub use crate::model::filemeta::*;

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct FileRow {
    pub id: Uuid,
    pub container_id: Option<Uuid>,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub sha256: Vec<u8>,
    pub created_at: OffsetDateTime,
    pub created_by: Uuid,
    pub creator: Option<String>,
}

impl FileRow {
    /// Whether the stored type is one of the image types shown inline. The download
    /// handler looks at the content again before it believes this.
    pub fn is_image(&self) -> bool {
        INLINE_TYPES.contains(&self.media_type.as_str())
    }
}

const COLS: &str = "f.object_id as id, o.container_id, f.name, f.media_type, f.size, f.sha256,
    o.created_at, o.created_by, p.name as creator";

/// A live file the caller can read.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<FileRow>> {
    let sql = format!(
        "select {COLS} from file f
         join object o on o.id = f.object_id
         left join principal p on p.object_id = o.created_by
         where f.object_id = $1 and o.deleted_at is null"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

/// The files attached to an object (contained in it), oldest first.
pub async fn attached(conn: &mut PgConnection, container: Uuid) -> AppResult<Vec<FileRow>> {
    Ok(attached_many(conn, &[container])
        .await?
        .remove(&container)
        .unwrap_or_default())
}

/// The files attached to each of several objects.
pub async fn attached_many(
    conn: &mut PgConnection,
    containers: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<FileRow>>> {
    let mut out: HashMap<Uuid, Vec<FileRow>> = HashMap::new();
    if containers.is_empty() {
        return Ok(out);
    }
    let sql = format!(
        "select {COLS} from file f
         join object o on o.id = f.object_id
         left join principal p on p.object_id = o.created_by
         where o.container_id = any($1) and o.deleted_at is null
         order by o.id"
    );
    let rows: Vec<FileRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(containers)
        .fetch_all(conn)
        .await?;
    for r in rows {
        if let Some(c) = r.container_id {
            out.entry(c).or_default().push(r);
        }
    }
    Ok(out)
}

/// Whether the caller may attach a file to `container`: 404 when it cannot be read,
/// otherwise the rule of `file_create` (write, or comment on the caller's own message).
/// Asked before an upload is accepted; `file_create` decides in the end.
pub async fn check_attach(conn: &mut PgConnection, container: Uuid) -> AppResult<()> {
    let row: Option<(i32, bool, bool)> = sqlx::query_as(
        "select my_rights(o.id), o.facet_id = facet('message'), o.created_by = app_principal()
         from object o where o.id = $1 and o.deleted_at is null",
    )
    .bind(container)
    .fetch_optional(conn)
    .await?;
    match row {
        Some((rights, _, _)) if rights & 1 == 0 => Err(AppError::NotFound),
        Some((rights, is_message, own)) => {
            if rights & 4 != 0 || (is_message && own && rights & 2 != 0) {
                Ok(())
            } else {
                Err(AppError::Forbidden)
            }
        }
        None => Err(AppError::NotFound),
    }
}

pub async fn create(
    conn: &mut PgConnection,
    container: Uuid,
    name: &str,
    media_type: &str,
    size: i64,
    sha256: &[u8],
) -> AppResult<Uuid> {
    Ok(sqlx::query_scalar("select file_create($1, $2, $3, $4, $5)")
        .bind(container)
        .bind(name)
        .bind(media_type)
        .bind(size)
        .bind(sha256)
        .fetch_one(conn)
        .await?)
}
