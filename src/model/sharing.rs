//! Sharing: where an object's permissions come from, who has which rights, and changes
//! through `acl_override`, `acl_set_inherits` and `acl_grant`.

use crate::db::{AppError, AppResult};
use sqlx::PgConnection;
use uuid::Uuid;

pub const VIEW: i32 = 1;
pub const COMMENT: i32 = 3;
pub const EDIT: i32 = 7;
pub const FULL: i32 = 15;

/// The level a rights mask is shown as.
pub fn level_of(rights: i32) -> i32 {
    if rights & 8 != 0 {
        FULL
    } else if rights & 4 != 0 {
        EDIT
    } else if rights & 2 != 0 {
        COMMENT
    } else {
        VIEW
    }
}

pub fn level_label(rights: i32) -> &'static str {
    match level_of(rights) {
        FULL => "Full access",
        EDIT => "Can edit",
        COMMENT => "Can comment",
        _ => "Can view",
    }
}

#[derive(Debug, Clone)]
pub struct Info {
    pub is_override: bool,
    pub inherits: bool,
    /// The override point the permissions are defined on (itself when overridden).
    pub source: Uuid,
    pub source_title: Option<String>,
    pub source_facet: Option<String>,
    /// Where an overridden object would inherit from: the container's source.
    pub parent_source: Option<(Uuid, String, String)>,
}

pub async fn info(conn: &mut PgConnection, id: Uuid) -> AppResult<Info> {
    let (is_override, inherits, source): (bool, bool, Uuid) =
        sqlx::query_as("select is_override, inherits, source_object from acl_info($1)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    let src: Option<(String, String)> = sqlx::query_as(
        "select facet, coalesce(title, '') from node where id = $1 and deleted_at is null",
    )
    .bind(source)
    .fetch_optional(&mut *conn)
    .await?;
    // For an override point that inherits: the place above it.
    let parent_source = if is_override {
        let container: Option<Uuid> =
            sqlx::query_scalar("select container_id from object where id = $1")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?
                .flatten();
        match container {
            Some(c) => {
                let above: Option<(Uuid,)> =
                    sqlx::query_as("select source_object from acl_info($1)")
                        .bind(c)
                        .fetch_optional(&mut *conn)
                        .await
                        .ok()
                        .flatten();
                match above {
                    Some((s,)) => sqlx::query_as(
                        "select id, facet, coalesce(title, '') from node where id = $1 and deleted_at is null",
                    )
                    .bind(s)
                    .fetch_optional(&mut *conn)
                    .await?,
                    None => None,
                }
            }
            None => None,
        }
    } else {
        None
    };
    Ok(Info {
        is_override,
        inherits,
        source,
        source_title: src.as_ref().map(|s| s.1.clone()),
        source_facet: src.map(|s| s.0),
        parent_source,
    })
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Entry {
    pub principal_id: Uuid,
    pub name: String,
    pub kind: String,
    pub rights: i32,
    pub direct: bool,
}

pub async fn entries(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Entry>> {
    Ok(sqlx::query_as(
        "select principal_id, name, kind, rights, direct from acl_list($1)
         where principal_id <> system_principal()",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// Users and groups that can be added (live principals, not the master).
pub async fn candidates(conn: &mut PgConnection) -> AppResult<Vec<(Uuid, String, String)>> {
    Ok(sqlx::query_as(
        "select p.object_id, p.name, p.kind from principal p join object o on o.id = p.object_id
         where o.deleted_at is null and p.kind in ('user', 'group')
           and p.object_id <> system_principal()
         order by p.kind desc, lower(p.name)",
    )
    .fetch_all(conn)
    .await?)
}

async fn ensure_override(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let is_override: bool = sqlx::query_scalar("select is_override from acl_info($1)")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    if !is_override {
        sqlx::query("select acl_override($1)")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// "Restrict access": an override point that stops inheriting.
pub async fn restrict(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    ensure_override(conn, id).await?;
    sqlx::query("select acl_set_inherits($1, false)")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn set_inherits(conn: &mut PgConnection, id: Uuid, inherits: bool) -> AppResult<()> {
    ensure_override(conn, id).await?;
    sqlx::query("select acl_set_inherits($1, $2)")
        .bind(id)
        .bind(inherits)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn grant(
    conn: &mut PgConnection,
    id: Uuid,
    principal: Uuid,
    rights: i32,
) -> AppResult<()> {
    if ![0, VIEW, COMMENT, EDIT, FULL].contains(&rights) {
        return Err(AppError::BadRequest("unknown access level".into()));
    }
    let exists: bool = sqlx::query_scalar(
        "select exists (select 1 from principal p join object o on o.id = p.object_id
                        where p.object_id = $1 and o.deleted_at is null and p.kind in ('user', 'group'))",
    )
    .bind(principal)
    .fetch_one(&mut *conn)
    .await?;
    if !exists {
        return Err(AppError::Rule("That user or group does not exist".into()));
    }
    ensure_override(conn, id).await?;
    sqlx::query("select acl_grant($1, $2, $3)")
        .bind(id)
        .bind(principal)
        .bind(rights)
        .execute(conn)
        .await?;
    Ok(())
}
