//! Share dialog and activity panel fragments.

use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{activity, nodes, sharing, tables};
use crate::views::share as v;
use axum::Form;
use axum::extract::Path;
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;
use sqlx::PgConnection;
use uuid::Uuid;

/// Facet and title of a live object the caller can read; 404 otherwise.
async fn label(c: &mut PgConnection, id: Uuid) -> AppResult<(String, String, i32)> {
    let rights: i32 = sqlx::query_scalar("select my_rights($1)")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    let deleted: Option<bool> =
        sqlx::query_scalar("select deleted_at is not null from object where id = $1")
            .bind(id)
            .fetch_optional(&mut *c)
            .await?;
    if rights & 1 == 0 || deleted != Some(false) {
        return Err(AppError::NotFound);
    }
    if let Some(n) = nodes::get(c, id).await? {
        if n.facet == "principal" {
            return Err(AppError::NotFound);
        }
        return Ok((n.facet, n.title, rights));
    }
    match tables::title_of_row(c, id).await? {
        Some(t) => Ok(("row".into(), t, rights)),
        None => Err(AppError::NotFound),
    }
}

async fn body(
    c: &mut PgConnection,
    user: &CurrentUser,
    id: Uuid,
    error: Option<&str>,
) -> AppResult<(Markup, String)> {
    let viewer = v::Viewer {
        id: user.id,
        name: &user.name,
        is_master: user.is_master,
    };
    let (_, title, rights) = label(c, id).await?;
    let info = sharing::info(c, id).await?;
    let (entries, candidates) = if rights & 8 != 0 {
        (
            sharing::entries(c, id).await?,
            sharing::candidates(c).await?,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    Ok((
        v::share_body(
            id,
            &title,
            rights,
            &info,
            &entries,
            &candidates,
            error,
            &viewer,
        ),
        title,
    ))
}

pub async fn dialog(db: Db, user: CurrentUser, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let (b, title) = body(&mut c, &user, id, None).await?;
    Ok(v::share_dialog(b, &title))
}

pub async fn restrict(db: Db, user: CurrentUser, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    label(&mut c, id).await?;
    sharing::restrict(&mut c, id).await?;
    Ok(body(&mut c, &user, id, None).await?.0)
}

#[derive(Deserialize)]
pub struct InheritForm {
    inherits: Option<String>,
}

pub async fn inherit(
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(f): Form<InheritForm>,
) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    label(&mut c, id).await?;
    sharing::set_inherits(&mut c, id, f.inherits.is_some()).await?;
    Ok(body(&mut c, &user, id, None).await?.0)
}

#[derive(Deserialize)]
pub struct GrantForm {
    #[serde(default)]
    principal: String,
    rights: i32,
}

pub async fn grant(
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(f): Form<GrantForm>,
) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    label(&mut c, id).await?;
    let Ok(principal) = Uuid::parse_str(f.principal.trim()) else {
        return Ok(body(
            &mut c,
            &user,
            id,
            Some("Choose a user or group from the list."),
        )
        .await?
        .0);
    };
    sharing::grant(&mut c, id, principal, f.rights).await?;
    Ok(body(&mut c, &user, id, None).await?.0)
}

pub async fn activity(db: Db, Path(id): Path<Uuid>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let (facet, title, _) = label(&mut c, id).await?;
    let entries = activity::list(&mut c, id).await?;
    Ok(v::activity_panel(id, &facet, &title, &entries).into_response())
}
