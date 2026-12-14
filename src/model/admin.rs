//! User and group management (the master only; the database enforces it).

use crate::db::{AppError, AppResult};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct User {
    pub id: Uuid,
    pub name: String,
    pub created_at: OffsetDateTime,
    pub active: bool,
    pub sessions: i64,
    pub last_seen: Option<OffsetDateTime>,
    pub groups: Vec<String>,
}

pub async fn users(conn: &mut PgConnection) -> AppResult<Vec<User>> {
    Ok(sqlx::query_as(
        "select p.object_id as id, p.name, o.created_at, o.deleted_at is null as active,
                (select count(*) from session s where s.principal_id = p.object_id
                   and s.expires_at > now()) as sessions,
                (select max(last_seen) from session s where s.principal_id = p.object_id) as last_seen,
                coalesce(array(select g.name from membership m join principal g on g.object_id = m.group_id
                               join object go on go.id = g.object_id
                               where m.member_id = p.object_id and g.object_id <> everyone_principal()
                                 and go.deleted_at is null
                               order by lower(g.name)), '{}') as groups
         from principal p join object o on o.id = p.object_id
         where p.kind = 'user' and p.object_id <> system_principal()
         order by o.deleted_at is not null, lower(p.name)",
    )
    .fetch_all(conn)
    .await?)
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub members: Vec<String>,
    pub member_ids: Vec<Uuid>,
    pub automatic: bool,
}

pub async fn groups(conn: &mut PgConnection) -> AppResult<Vec<Group>> {
    Ok(sqlx::query_as(
        "select g.object_id as id, g.name,
                coalesce(array(select u.name from membership m join principal u on u.object_id = m.member_id
                               join object uo on uo.id = u.object_id
                               where m.group_id = g.object_id and uo.deleted_at is null
                                 and u.object_id <> system_principal()
                               order by lower(u.name)), '{}') as members,
                coalesce(array(select u.object_id from membership m join principal u on u.object_id = m.member_id
                               join object uo on uo.id = u.object_id
                               where m.group_id = g.object_id and uo.deleted_at is null
                                 and u.object_id <> system_principal()
                               order by lower(u.name)), '{}') as member_ids,
                g.object_id = everyone_principal() as automatic
         from principal g join object o on o.id = g.object_id
         where g.kind = 'group' and o.deleted_at is null
         order by g.object_id <> everyone_principal(), lower(g.name)",
    )
    .fetch_all(conn)
    .await?)
}

/// A valid user or group name.
pub fn clean_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(AppError::Rule("Enter a name".into()));
    }
    if n.chars().count() > 64 {
        return Err(AppError::Rule("Names can be at most 64 characters".into()));
    }
    if n.chars().any(|c| c.is_control()) {
        return Err(AppError::Rule(
            "Names cannot contain control characters".into(),
        ));
    }
    Ok(n.to_string())
}

pub async fn create_principal(conn: &mut PgConnection, kind: &str, name: &str) -> AppResult<Uuid> {
    let name = clean_name(name)?;
    let taken: bool =
        sqlx::query_scalar("select exists (select 1 from principal where lower(name) = lower($1))")
            .bind(&name)
            .fetch_one(&mut *conn)
            .await?;
    if taken {
        // 409: the browser shows it at the name field.
        return Err(AppError::Conflict(format!(
            "The name “{name}” is already taken"
        )));
    }
    Ok(sqlx::query_scalar("select principal_create($1, $2)")
        .bind(kind)
        .bind(&name)
        .fetch_one(conn)
        .await?)
}

pub async fn set_password(conn: &mut PgConnection, user: Uuid, hash: &str) -> AppResult<()> {
    sqlx::query("select auth_set_password($1, $2)")
        .bind(user)
        .bind(hash)
        .execute(conn)
        .await?;
    Ok(())
}

/// Sets a user's password as the master and ends the user's sessions: whoever signed in
/// with the old password is signed out. `keep` is the session that stays (the master's
/// own, when they reset their own password). Returns the token hashes of the sessions
/// ended, for closing their connections.
pub async fn reset_password(
    conn: &mut PgConnection,
    user: Uuid,
    hash: &str,
    keep: Option<&str>,
) -> AppResult<Vec<Vec<u8>>> {
    set_password(conn, user, hash).await?;
    Ok(crate::auth::session::delete_others(conn, user, keep).await?)
}

/// Deactivates a user: deletes the principal object and ends every session. Returns the
/// token hashes of the sessions ended, for closing their connections.
pub async fn deactivate(conn: &mut PgConnection, user: Uuid) -> AppResult<Vec<Vec<u8>>> {
    let kind: Option<String> = sqlx::query_scalar(
        "select p.kind from principal p join object o on o.id = p.object_id
         where p.object_id = $1 and o.deleted_at is null",
    )
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    if kind.as_deref() != Some("user") || user == crate::auth::SYSTEM {
        return Err(AppError::NotFound);
    }
    sqlx::query("select object_delete($1)")
        .bind(user)
        .execute(&mut *conn)
        .await?;
    Ok(crate::auth::session::delete_all(conn, user).await?)
}

pub async fn set_member(
    conn: &mut PgConnection,
    group: Uuid,
    member: Uuid,
    is_member: bool,
) -> AppResult<()> {
    sqlx::query("select group_set_member($1, $2, $3)")
        .bind(group)
        .bind(member)
        .bind(is_member)
        .execute(conn)
        .await?;
    Ok(())
}
