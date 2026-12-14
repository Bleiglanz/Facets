//! Tags: the tag line and its picker, the tag page, renaming and recolouring.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, tags};
use crate::views::tags as v;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::Markup;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

/// The tag line of an object as the caller sees it. Not found when the object is.
async fn line_of(c: &mut PgConnection, obj: Uuid) -> AppResult<Markup> {
    let place = tags::place(c, obj).await?.ok_or(AppError::NotFound)?;
    let list = tags::of(c, obj).await?;
    Ok(if place.message {
        v::message_line(obj, &list)
    } else {
        v::line(obj, &list, place.editable)
    })
}

/// `GET /ui/tags/line/{obj}`
pub async fn line(db: Db, Path(obj): Path<Uuid>) -> AppResult<Markup> {
    line_of(&mut *db.conn().await?, obj).await
}

#[derive(Deserialize)]
pub struct OptionsQuery {
    /// The object whose tags are being chosen; without it, the tags to filter by.
    #[serde(default, rename = "for")]
    obj: Option<Uuid>,
    #[serde(default)]
    q: String,
}

/// `GET /ui/tags/options?for=&q=`: the object's tags, the tags that can be chosen, and
/// whether one can be created (write on the object's space).
pub async fn options(db: Db, Query(q): Query<OptionsQuery>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let Some(obj) = q.obj else {
        let found = tags::options(&mut c, &q.q, None, 50).await?;
        return Ok(Json(
            json!({ "current": [], "tags": found, "space": null, "can_create": false }),
        )
        .into_response());
    };
    let place = tags::place(&mut c, obj).await?.ok_or(AppError::NotFound)?;
    if !place.editable {
        return Err(AppError::Forbidden);
    }
    let current = tags::of(&mut c, obj).await?;
    let found = tags::options(&mut c, &q.q, place.space, 50).await?;
    let space = match place.space {
        Some(s) => nodes::get_live(&mut c, s, "space").await?,
        None => None,
    };
    Ok(Json(json!({
        "current": current,
        "tags": found,
        "space": space.as_ref().map(|s| json!({ "id": s.id, "title": s.title })),
        "can_create": space.as_ref().is_some_and(|s| s.can_write()),
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct CreateBody {
    space: Uuid,
    name: String,
    #[serde(default)]
    color: Option<String>,
}

/// `POST /ui/tags`: a new tag in a space, or the one of that name that is there.
pub async fn create(db: Db, Json(b): Json<CreateBody>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    nodes::must_read(&mut c, b.space).await?;
    let tag = tags::create(&mut c, b.space, &b.name, b.color.as_deref()).await?;
    Ok(Json(tag).into_response())
}

#[derive(Deserialize)]
pub struct SetBody {
    tags: Vec<Uuid>,
}

/// `POST /ui/tags/of/{obj}`: replaces the object's tags; answers with its tag line.
pub async fn set(db: Db, Path(obj): Path<Uuid>, Json(b): Json<SetBody>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    // Unknown and unreadable objects are not found; the function decides about the right.
    tags::place(&mut c, obj).await?.ok_or(AppError::NotFound)?;
    tags::set(&mut c, obj, &b.tags).await?;
    line_of(&mut c, obj).await
}

/// `GET /g/{id}`: everything the caller can read that carries the tag.
pub async fn page(db: Db, user: CurrentUser, hx: Hx, Path(id): Path<Uuid>) -> AppResult<Response> {
    let (tag, crumbs, items) = {
        let mut c = db.conn().await?;
        let tag = tags::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
        let crumbs = nodes::path(&mut c, id).await?;
        let items = tags::tagged(&mut c, id).await?;
        (tag, crumbs, items)
    };
    let full = items.len() as i64 >= tags::PAGE_LIMIT;
    let groups = tags::grouped(items);
    let path: Vec<Uuid> = crumbs.iter().map(|c| c.id).collect();
    let f = frame(&db, &user, hx, Some(tag.space), &path).await?;
    Ok(v::tag_page(f, &tag, &crumbs, &groups, full).into_response())
}

/// `GET /ui/tags/{id}/edit`
pub async fn edit_dialog(db: Db, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let tag = tags::get(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    if tag.rights & 4 == 0 {
        return Err(AppError::Forbidden);
    }
    Ok(v::edit_dialog(&tag))
}

#[derive(Deserialize)]
pub struct EditForm {
    name: String,
    #[serde(default)]
    color: Option<String>,
}

/// `POST /ui/tags/{id}`: renames and recolours, then shows the tag page again.
pub async fn update(db: Db, Path(id): Path<Uuid>, Form(f): Form<EditForm>) -> AppResult<Response> {
    tags::update(&mut *db.conn().await?, id, &f.name, f.color.as_deref()).await?;
    let mut h = HeaderMap::new();
    h.insert(
        "hx-redirect",
        HeaderValue::from_str(&format!("/g/{id}")).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((StatusCode::OK, h).into_response())
}
