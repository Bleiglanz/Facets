//! Documents: the body column and its plain-text projection.

use crate::db::AppResult;
use sqlx::PgConnection;
use uuid::Uuid;

/// The column id of `document.body` (the rich-text body of every document).
pub async fn body_column(conn: &mut PgConnection) -> AppResult<i32> {
    Ok(sqlx::query_scalar(
        "select c.id from column_def c join facet_def f on f.id = c.facet_id
         where f.name = 'document' and c.pg_name = 'body'",
    )
    .fetch_one(conn)
    .await?)
}

pub async fn body_text(conn: &mut PgConnection, id: Uuid) -> AppResult<String> {
    Ok(
        sqlx::query_scalar("select body from document where object_id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?
            .unwrap_or_default(),
    )
}
